//! Characterization tests for the `proxy-authentication` capability (#39):
//! which routes the admin key gates, how the key may be carried, what a
//! refused request gets, and which routes are open. Part of the recovered
//! baseline `recover-proxy-authentication`.

mod wp2_support;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use codex_proxy_rs::server::router;
use http_body_util::BodyExt;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};
use tower::ServiceExt;
use wp2_support::{
    ADMIN_KEY, MockPod, Reply, StaticCredentials, backend_state, bearer, post, router_state,
};

/// Every route behind the gate in a backend, and in a router.
const GATED_BACKEND: [(&str, &str); 4] = [
    ("POST", "/v1/chat/completions"),
    ("POST", "/v1/responses"),
    ("POST", "/admin/credentials"),
    ("GET", "/admin/credentials/status"),
];
const GATED_ROUTER: [(&str, &str); 2] =
    [("POST", "/v1/chat/completions"), ("POST", "/v1/responses")];

const CHAT: &str =
    r#"{"model":"gpt-5.4","stream":true,"messages":[{"role":"user","content":"hi"}]}"#;
const RESPONSES: &str = r#"{"model":"gpt-5.4","input":[],"stream":true}"#;
const SSE: &str = "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"r1\"}}\n\n";

/// The body of the three refusals a gated route gives.
fn unauthorized() -> Value {
    json!({"error": "Unauthorized"})
}
fn not_configured() -> Value {
    json!({"error": "Admin API not configured"})
}
fn bad_format() -> Value {
    json!({"error": "Invalid Authorization header format"})
}
fn not_found() -> Value {
    json!({"error": "not found"})
}
fn not_json() -> Value {
    json!({"error": "Failed to parse request body"})
}

fn plain(method: &str, uri: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .body(Body::empty())
        .unwrap()
}

async fn status_json(app: axum::Router, req: Request<Body>) -> (StatusCode, Value) {
    let resp = app.oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// A backend app over a pod, keyed with [`ADMIN_KEY`].
async fn backend_app(script: Vec<Reply>) -> (axum::Router, MockPod) {
    let pod = MockPod::start(script).await;
    let app = router(backend_state(
        &pod.url,
        StaticCredentials::new("wp2-upstream-token", "acct-wp2"),
        Some(ADMIN_KEY),
    ));
    (app, pod)
}

/// A router app over one pod, keyed with [`ADMIN_KEY`].
async fn router_app(script: Vec<Reply>) -> (axum::Router, MockPod) {
    let pod = MockPod::start(script).await;
    let spec = format!("a={}", pod.url);
    let app = router(router_state(&spec, None, Some(ADMIN_KEY)));
    (app, pod)
}

// ---- the gate, in both modes ---------------------------------------------------

#[tokio::test]
async fn every_gated_route_refuses_a_request_without_a_credential() {
    let (app, pod) = backend_app(vec![]).await;
    for (method, path) in GATED_BACKEND {
        let (status, body) = status_json(app.clone(), plain(method, path)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
        assert_eq!(body, unauthorized(), "{method} {path}");
    }
    assert_eq!(pod.hit_count(), 0, "nothing reaches the upstream");

    let (app, pod) = router_app(vec![]).await;
    for (method, path) in GATED_ROUTER {
        let (status, body) = status_json(app.clone(), plain(method, path)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "router {method} {path}");
        assert_eq!(body, unauthorized(), "router {method} {path}");
    }
    assert_eq!(pod.hit_count(), 0, "nothing reaches a backend");
}

#[tokio::test]
async fn a_wrong_key_is_refused_in_either_header() {
    let (app, pod) = backend_app(vec![]).await;
    for (name, value) in [
        ("authorization", "Bearer wp2-wrong-key"),
        ("x-api-key", "wp2-wrong-key"),
    ] {
        let req = wp2_support::with_header(post("/v1/chat/completions", CHAT), name, value);
        let (status, body) = status_json(app.clone(), req).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{name}");
        assert_eq!(body, unauthorized(), "{name}");
    }
    assert_eq!(pod.hit_count(), 0);

    let (app, pod) = router_app(vec![]).await;
    for (name, value) in [
        ("authorization", "Bearer wp2-wrong-key"),
        ("x-api-key", "wp2-wrong-key"),
    ] {
        let req = wp2_support::with_header(post("/v1/chat/completions", CHAT), name, value);
        let (status, body) = status_json(app.clone(), req).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "router {name}");
        assert_eq!(body, unauthorized(), "router {name}");
    }
    assert_eq!(pod.hit_count(), 0);
}

#[tokio::test]
async fn x_api_key_authenticates_the_data_plane() {
    // Backend: both data-plane endpoints, keyed through X-API-Key alone.
    let (app, pod) = backend_app(vec![Reply::Sse(SSE.into()), Reply::Sse(SSE.into())]).await;
    for path_body in [("/v1/chat/completions", CHAT), ("/v1/responses", RESPONSES)] {
        let req = wp2_support::with_header(post(path_body.0, path_body.1), "x-api-key", ADMIN_KEY);
        let status = app.clone().oneshot(req).await.unwrap().status();
        assert_eq!(status, StatusCode::OK, "{}", path_body.0);
    }
    assert_eq!(pod.hit_count(), 2);

    // Router: the same, through X-API-Key alone.
    let (app, pod) = router_app(vec![Reply::Sse(SSE.into())]).await;
    let req = wp2_support::with_header(post("/v1/chat/completions", CHAT), "x-api-key", ADMIN_KEY);
    let status = app.oneshot(req).await.unwrap().status();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(pod.hit_count(), 1);
}

#[tokio::test]
async fn the_bearer_scheme_word_is_matched_case_insensitively() {
    let (app, _) = backend_app(vec![]).await;
    for scheme in ["bearer", "BEARER", "BeArEr"] {
        let req = wp2_support::with_header(
            plain("GET", "/admin/credentials/status"),
            "authorization",
            format!("{scheme} {ADMIN_KEY}"),
        );
        let status = app.clone().oneshot(req).await.unwrap().status();
        assert_eq!(status, StatusCode::OK, "scheme {scheme}");
    }
}

#[tokio::test]
async fn a_malformed_authorization_header_is_refused_with_its_own_message() {
    let (app, pod) = backend_app(vec![]).await;
    for value in [
        "wp2-opaque-key-without-a-scheme".to_string(),
        "Basic wp2-key-under-another-scheme".to_string(),
        format!("Bearer {ADMIN_KEY} trailing-part"),
        format!("Bearer  {ADMIN_KEY}"),
    ] {
        let req = wp2_support::with_header(
            plain("GET", "/admin/credentials/status"),
            "authorization",
            value.as_str(),
        );
        let (status, body) = status_json(app.clone(), req).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{value:?}");
        assert_eq!(body, bad_format(), "{value:?}");
    }
    assert_eq!(pod.hit_count(), 0);
}

// ---- behavior recorded for the decision register, not a requirement ----------
//
// The code reads the Authorization header first. When that header is present
// and not empty, X-API-Key is not looked at: a valid X-API-Key does not
// rescue a malformed or wrong Authorization header. An empty Authorization
// header is treated as absent. No document decides this; see the register in
// openspec/changes/recover-proxy-authentication/design.md. Cited by no
// scenario.

#[tokio::test]
async fn observation_an_authorization_header_shadows_a_valid_x_api_key() {
    let (app, _) = backend_app(vec![]).await;
    let base = || plain("GET", "/admin/credentials/status");

    // A malformed Authorization header wins over a valid X-API-Key.
    let req = wp2_support::with_header(base(), "authorization", "wp2-no-scheme");
    let req = wp2_support::with_header(req, "x-api-key", ADMIN_KEY);
    let (status, body) = status_json(app.clone(), req).await;
    assert_eq!(
        (status, body.clone()),
        (StatusCode::UNAUTHORIZED, bad_format())
    );

    // A wrong Bearer key wins over a valid X-API-Key.
    let req = wp2_support::with_header(base(), "authorization", "Bearer wp2-wrong-key");
    let req = wp2_support::with_header(req, "x-api-key", ADMIN_KEY);
    let (status, body) = status_json(app.clone(), req).await;
    assert_eq!((status, body), (StatusCode::UNAUTHORIZED, unauthorized()));

    // An empty Authorization header is ignored, so X-API-Key is used.
    let req = wp2_support::with_header(base(), "authorization", "");
    let req = wp2_support::with_header(req, "x-api-key", ADMIN_KEY);
    let status = app.clone().oneshot(req).await.unwrap().status();
    assert_eq!(status, StatusCode::OK);
}

// ---- no key configured ---------------------------------------------------------

#[tokio::test]
async fn an_unconfigured_key_is_a_500_on_every_gated_route() {
    let pod = MockPod::start(vec![]).await;
    let app = router(backend_state(
        &pod.url,
        StaticCredentials::new("wp2-upstream-token", "acct-wp2"),
        None,
    ));
    for (method, path) in GATED_BACKEND {
        let (status, body) = status_json(app.clone(), plain(method, path)).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{method} {path}");
        assert_eq!(body, not_configured(), "{method} {path}");
    }

    let pod = MockPod::start(vec![]).await;
    let app = router(router_state(&format!("a={}", pod.url), None, None));
    for (method, path) in GATED_ROUTER {
        let (status, body) = status_json(app.clone(), plain(method, path)).await;
        assert_eq!(
            status,
            StatusCode::INTERNAL_SERVER_ERROR,
            "router {method} {path}"
        );
        assert_eq!(body, not_configured(), "router {method} {path}");
    }
}

#[tokio::test]
async fn an_empty_configured_key_is_treated_as_unconfigured() {
    // `ADMIN_API_KEY=` set to an empty string. Even a client that sends the
    // matching (empty) credential gets the 500, in both modes.
    let pod = MockPod::start(vec![]).await;
    let app = router(backend_state(
        &pod.url,
        StaticCredentials::new("wp2-upstream-token", "acct-wp2"),
        Some(""),
    ));
    for (method, path) in GATED_BACKEND {
        let req = wp2_support::with_header(plain(method, path), "authorization", "Bearer ");
        let (status, body) = status_json(app.clone(), req).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{method} {path}");
        assert_eq!(body, not_configured(), "{method} {path}");
    }

    let pod = MockPod::start(vec![]).await;
    let app = router(router_state(&format!("a={}", pod.url), None, Some("")));
    for (method, path) in GATED_ROUTER {
        let (status, body) = status_json(app.clone(), plain(method, path)).await;
        assert_eq!(
            status,
            StatusCode::INTERNAL_SERVER_ERROR,
            "router {method} {path}"
        );
        assert_eq!(body, not_configured(), "router {method} {path}");
    }
}

// ---- what is not gated ---------------------------------------------------------

#[tokio::test]
async fn open_routes_answer_without_a_credential() {
    let pod = MockPod::start(vec![]).await;
    let app = router(backend_state(
        &pod.url,
        StaticCredentials::new("wp2-upstream-token", "acct-wp2"),
        Some(ADMIN_KEY),
    ));
    // `/metrics` carries no series until a quota has been observed (the
    // observability capability owns its content), so only its being answered
    // is asserted here.
    for (path, content_type) in [
        ("/v1/models", "application/json"),
        ("/health", "application/json"),
        ("/metrics", "text/plain; version=0.0.4"),
    ] {
        let resp = app.clone().oneshot(plain("GET", path)).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{path}");
        assert_eq!(
            resp.headers().get(header::CONTENT_TYPE).unwrap(),
            content_type,
            "{path}"
        );
        http_body_util::BodyExt::collect(resp.into_body())
            .await
            .expect("the body is readable");
    }
}

#[tokio::test]
async fn a_wrong_key_does_not_lock_the_open_routes() {
    let pod = MockPod::start(vec![]).await;
    let app = router(backend_state(
        &pod.url,
        StaticCredentials::new("wp2-upstream-token", "acct-wp2"),
        Some(ADMIN_KEY),
    ));
    for path in ["/v1/models", "/health", "/metrics"] {
        let req = wp2_support::with_header(plain("GET", path), "authorization", "Bearer wp2-wrong");
        let status = app.clone().oneshot(req).await.unwrap().status();
        assert_eq!(status, StatusCode::OK, "{path}");
    }
}

#[tokio::test]
async fn an_unknown_route_is_a_404_json_body_without_the_gate() {
    let pod = MockPod::start(vec![]).await;
    let app = router(backend_state(
        &pod.url,
        StaticCredentials::new("wp2-upstream-token", "acct-wp2"),
        Some(ADMIN_KEY),
    ));
    let (status, body) = status_json(app.clone(), plain("GET", "/wp2/nope")).await;
    assert_eq!((status, body), (StatusCode::NOT_FOUND, not_found()));
}

#[tokio::test]
async fn a_router_does_not_expose_the_credential_administration_routes() {
    // ADR 007 §6: the router has no credential store, so the two /admin
    // routes are absent. They are a 404, not a gated route.
    let pod = MockPod::start(vec![]).await;
    let app = router(router_state(
        &format!("a={}", pod.url),
        None,
        Some(ADMIN_KEY),
    ));
    for (method, path) in [
        ("GET", "/admin/credentials/status"),
        ("POST", "/admin/credentials"),
    ] {
        let req = wp2_support::with_header(
            plain(method, path),
            "authorization",
            format!("Bearer {ADMIN_KEY}"),
        );
        let (status, body) = status_json(app.clone(), req).await;
        assert_eq!(
            (status, body),
            (StatusCode::NOT_FOUND, not_found()),
            "{method} {path}"
        );
    }
    assert_eq!(pod.hit_count(), 0);
}

#[tokio::test]
async fn the_gate_applies_to_every_method_on_a_gated_path() {
    // The credential is checked before the method, so no method on a gated
    // path gets past the gate without it, and a credentialed request with the
    // wrong method is refused for its method only.
    let (app, pod) = backend_app(vec![]).await;
    for (method, path) in [
        ("GET", "/v1/chat/completions"),
        ("DELETE", "/v1/chat/completions"),
        ("PUT", "/v1/responses"),
        ("GET", "/admin/credentials"),
        ("POST", "/admin/credentials/status"),
    ] {
        let (status, body) = status_json(app.clone(), plain(method, path)).await;
        assert_eq!(
            (status, body.clone()),
            (StatusCode::UNAUTHORIZED, unauthorized()),
            "{method} {path}"
        );

        let req = wp2_support::with_header(
            plain(method, path),
            "authorization",
            format!("Bearer {ADMIN_KEY}"),
        );
        let status = app.clone().oneshot(req).await.unwrap().status();
        assert_eq!(
            status,
            StatusCode::METHOD_NOT_ALLOWED,
            "credentialed {method} {path}"
        );
    }
    assert_eq!(pod.hit_count(), 0);
}

// ---- a body that is not JSON ---------------------------------------------------

#[tokio::test]
async fn a_body_that_is_not_json_is_refused_before_anything_is_sent_on() {
    let (app, pod) = backend_app(vec![]).await;
    for path in ["/v1/chat/completions", "/v1/responses"] {
        let req = bearer(post(path, "{wp2 not json"));
        let (status, body) = status_json(app.clone(), req).await;
        assert_eq!(
            (status, body),
            (StatusCode::BAD_REQUEST, not_json()),
            "{path}"
        );
    }
    assert_eq!(pod.hit_count(), 0, "nothing reaches the upstream");

    let (app, pod) = router_app(vec![]).await;
    let req = bearer(post("/v1/chat/completions", "{wp2 not json"));
    let (status, body) = status_json(app.clone(), req).await;
    assert_eq!((status, body), (StatusCode::BAD_REQUEST, not_json()));
    assert_eq!(pod.hit_count(), 0, "nothing reaches a backend");
}

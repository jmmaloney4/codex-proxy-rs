//! Characterization tests for the `account-routing` capability (#39): what a
//! router sends a backend, what it returns a client, how it chooses an
//! account, and what it does when the chosen account fails. Part of the
//! recovered baseline `recover-account-routing`.

mod wp2_support;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use codex_proxy_rs::router::AccountPool;
use codex_proxy_rs::server::router;
use pretty_assertions::assert_eq;
use serde_json::json;
use tower::ServiceExt;
use wp2_support::{
    ADMIN_KEY, MockPod, Reply, UNREACHABLE, bearer, body_string, chat_body, post, router_state,
    with_header,
};

const FROM_A: &str = "data: from-a\n\n";
const FROM_B: &str = "data: from-b\n\n";
const RATE_LIMITED: &str = r#"{"error":"rate"}"#;

/// A chat-completions request for the conversation whose head is `head`.
fn turn(model: &str, head: &str) -> Request<Body> {
    bearer(post("/v1/chat/completions", chat_body(model, head)))
}

async fn go(app: axum::Router, req: Request<Body>) -> (StatusCode, String) {
    let resp = app.oneshot(req).await.unwrap();
    let status = resp.status();
    (status, body_string(resp.into_body()).await)
}

fn tier_gate_body(model: &str) -> String {
    json!({
        "detail": format!(
            "The '{model}' model is not supported when using Codex with a ChatGPT account"
        ),
    })
    .to_string()
}

/// Two pods, "a" and "b", with these scripts.
async fn two_pods(a: Vec<Reply>, b: Vec<Reply>) -> (String, MockPod, MockPod) {
    let pod_a = MockPod::start(a).await;
    let pod_b = MockPod::start(b).await;
    (format!("a={},b={}", pod_a.url, pod_b.url), pod_a, pod_b)
}

// ---- choosing an account -------------------------------------------------------

#[tokio::test]
async fn new_conversations_are_spread_round_robin() {
    let (spec, pod_a, pod_b) = two_pods(
        vec![Reply::Sse(FROM_A.into()); 4],
        vec![Reply::Sse(FROM_B.into()); 4],
    )
    .await;
    let app = router(router_state(&spec, None, Some(ADMIN_KEY)));

    let mut order = Vec::new();
    for n in 0..4 {
        let (status, body) = go(app.clone(), turn("gpt-5.4", &format!("conversation {n}"))).await;
        assert_eq!(status, StatusCode::OK);
        order.push(body);
    }
    assert_eq!(
        order,
        [FROM_A, FROM_B, FROM_A, FROM_B],
        "each new conversation takes the next account"
    );
    assert_eq!((pod_a.hit_count(), pod_b.hit_count()), (2, 2));
}

#[tokio::test]
async fn a_cooling_account_is_skipped_for_new_conversations() {
    let (spec, pod_a, pod_b) = two_pods(
        vec![Reply::Status(429, "{}".into()), Reply::Sse(FROM_A.into())],
        vec![Reply::Sse(FROM_B.into()); 2],
    )
    .await;
    let app = router(router_state(&spec, None, Some(ADMIN_KEY)));

    // The first conversation is answered by "b" after "a" rate-limits it.
    let (status, body) = go(app.clone(), turn("gpt-5.4", "one")).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, FROM_B));

    // A new conversation goes straight to "b": "a" is in cooldown.
    let (status, body) = go(app, turn("gpt-5.4", "two")).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, FROM_B));
    assert_eq!(
        (pod_a.hit_count(), pod_b.hit_count()),
        (1, 2),
        "the rate-limited account is left alone"
    );
}

// ---- when the chosen account fails ---------------------------------------------

#[tokio::test]
async fn a_rate_limited_account_hands_the_request_to_another() {
    let (spec, pod_a, pod_b) = two_pods(
        vec![Reply::Status(429, RATE_LIMITED.into())],
        vec![Reply::Sse(FROM_B.into())],
    )
    .await;
    let app = router(router_state(&spec, None, Some(ADMIN_KEY)));

    let (status, body) = go(app, turn("gpt-5.4", "one")).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, FROM_B));
    assert_eq!((pod_a.hit_count(), pod_b.hit_count()), (1, 1));
}

#[tokio::test]
async fn a_server_error_from_the_chosen_account_hands_the_request_to_another() {
    let (spec, pod_a, pod_b) = two_pods(
        vec![Reply::Status(503, r#"{"error":"overloaded"}"#.into())],
        vec![Reply::Sse(FROM_B.into())],
    )
    .await;
    let app = router(router_state(&spec, None, Some(ADMIN_KEY)));

    let (status, body) = go(app, turn("gpt-5.4", "one")).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, FROM_B));
    assert_eq!((pod_a.hit_count(), pod_b.hit_count()), (1, 1));
}

#[tokio::test]
async fn an_unreachable_account_hands_the_request_to_another() {
    let pod_b = MockPod::start(vec![Reply::Sse(FROM_B.into())]).await;
    let spec = format!("a={UNREACHABLE},b={}", pod_b.url);
    let app = router(router_state(&spec, None, Some(ADMIN_KEY)));

    let (status, body) = go(app, turn("gpt-5.4", "one")).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, FROM_B));
    assert_eq!(pod_b.hit_count(), 1);
}

#[tokio::test]
async fn a_model_tier_gate_hands_the_request_to_another_account_for_that_model_only() {
    // "a" does not have "gpt-5.4" on its plan; it answers any other model.
    let (spec, pod_a, pod_b) = two_pods(
        vec![
            Reply::Status(400, tier_gate_body("gpt-5.4")),
            Reply::Sse(FROM_A.into()),
        ],
        vec![Reply::Sse(FROM_B.into()); 2],
    )
    .await;
    let app = router(router_state(&spec, None, Some(ADMIN_KEY)));

    let (status, body) = go(app.clone(), turn("gpt-5.4", "one")).await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::OK, FROM_B),
        "the gated model goes to \"b\""
    );

    // A different model on a new conversation still goes to "a".
    let (status, body) = go(app, turn("gpt-5.6-luna", "two")).await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::OK, FROM_A),
        "other models are still routed to \"a\""
    );
    assert_eq!((pod_a.hit_count(), pod_b.hit_count()), (2, 1));
}

#[tokio::test]
async fn a_client_error_is_returned_as_received_without_trying_another_account() {
    for (code, body) in [
        (
            400,
            json!({"detail": "Invalid request: missing required field 'messages'"}).to_string(),
        ),
        (403, r#"{"error":"forbidden"}"#.to_string()),
        (404, r#"{"error":"no such model"}"#.to_string()),
    ] {
        let (spec, pod_a, pod_b) = two_pods(
            vec![Reply::Status(code, body.clone())],
            vec![Reply::Sse(FROM_B.into())],
        )
        .await;
        let app = router(router_state(&spec, None, Some(ADMIN_KEY)));

        let (status, got) = go(app, turn("gpt-5.4", "one")).await;
        assert_eq!(
            (status, got.as_str()),
            (StatusCode::from_u16(code).unwrap(), body.as_str()),
            "{code}"
        );
        assert_eq!(
            (pod_a.hit_count(), pod_b.hit_count()),
            (1, 0),
            "{code}: no second account is tried"
        );
    }
}

#[tokio::test]
async fn no_more_than_one_alternate_account_is_tried() {
    let pod_c = MockPod::start(vec![Reply::Status(429, "{}".into())]).await;
    let (spec, pod_a, pod_b) = two_pods(
        vec![Reply::Status(429, "{}".into())],
        vec![Reply::Status(429, "{}".into())],
    )
    .await;
    let spec = format!("{spec},c={}", pod_c.url);
    let app = router(router_state(&spec, None, Some(ADMIN_KEY)));

    let (status, _) = go(app, turn("gpt-5.4", "one")).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        pod_a.hit_count() + pod_b.hit_count() + pod_c.hit_count(),
        2,
        "two accounts were tried, not three"
    );
}

// ---- what the client gets when nobody answered ---------------------------------

#[tokio::test]
async fn a_single_accounts_failure_is_returned_as_is() {
    let pod = MockPod::start(vec![Reply::Status(429, r#"{"error":"limited"}"#.into())]).await;
    let app = router(router_state(
        &format!("a={}", pod.url),
        None,
        Some(ADMIN_KEY),
    ));

    let (status, body) = go(app, turn("gpt-5.4", "one")).await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::TOO_MANY_REQUESTS, r#"{"error":"limited"}"#)
    );
    assert_eq!(pod.hit_count(), 1);
}

#[tokio::test]
async fn when_no_backend_can_be_reached_the_router_answers_500() {
    let single = format!("a={UNREACHABLE}");
    let app = router(router_state(&single, None, Some(ADMIN_KEY)));
    let (status, body) = go(app, turn("gpt-5.4", "one")).await;
    assert_eq!(
        (status, body.as_str()),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            r#"{"error":"router: codex account unreachable"}"#
        )
    );

    // Two accounts, neither reachable. Distinct origins: the account list
    // refuses one URL under two slugs.
    let both = format!("a={UNREACHABLE},b=http://127.0.0.1:10");
    let app = router(router_state(&both, None, Some(ADMIN_KEY)));
    let (status, body) = go(app, turn("gpt-5.4", "one")).await;
    assert_eq!(
        (status, body.as_str()),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            r#"{"error":"router: all codex accounts unreachable"}"#
        )
    );
}

#[tokio::test]
async fn when_both_accounts_fail_the_client_gets_an_answer_already_in_hand() {
    // First account rate-limits, alternate cannot be reached: the first
    // account's answer.
    let pod_a = MockPod::start(vec![Reply::Status(429, r#"{"error":"from-a"}"#.into())]).await;
    let spec = format!("a={},b={UNREACHABLE}", pod_a.url);
    let app = router(router_state(&spec, None, Some(ADMIN_KEY)));
    let (status, body) = go(app, turn("gpt-5.4", "one")).await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::TOO_MANY_REQUESTS, r#"{"error":"from-a"}"#)
    );

    // First account cannot be reached, alternate rate-limits: the
    // alternate's answer.
    let pod_b = MockPod::start(vec![Reply::Status(429, r#"{"error":"from-b"}"#.into())]).await;
    let spec = format!("a={UNREACHABLE},b={}", pod_b.url);
    let app = router(router_state(&spec, None, Some(ADMIN_KEY)));
    let (status, body) = go(app, turn("gpt-5.4", "one")).await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::TOO_MANY_REQUESTS, r#"{"error":"from-b"}"#)
    );
}

// ---- forwarding ----------------------------------------------------------------

#[tokio::test]
async fn the_request_path_query_and_body_bytes_reach_the_backend_unchanged() {
    let pod = MockPod::start(vec![Reply::Sse("data: ok\n\n".into())]).await;
    let app = router(router_state(
        &format!("a={}", pod.url),
        None,
        Some(ADMIN_KEY),
    ));

    // Deliberately not canonical JSON: spacing and key order must survive.
    let body = "{\n  \"model\": \"gpt-5.4\",\n  \"messages\": [ {\"role\":\"user\",\"content\":\"hi\"} ]\n}";
    let (status, _) = go(
        app,
        bearer(post("/v1/chat/completions?api-version=2&x=%20", body)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let seen = pod.requests().await;
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, Method::POST);
    assert_eq!(seen[0].target, "/v1/chat/completions?api-version=2&x=%20");
    assert_eq!(seen[0].body.as_ref(), body.as_bytes());
}

#[tokio::test]
async fn only_the_routers_own_headers_and_the_trace_context_reach_the_backend() {
    let pod = MockPod::start(vec![Reply::Sse("data: ok\n\n".into())]).await;
    let app = router(router_state(
        &format!("a={}", pod.url),
        None,
        Some(ADMIN_KEY),
    ));

    // Authenticated through X-API-Key, so the credential the client sent is
    // visibly not the one the backend receives.
    let req = post("/v1/chat/completions", chat_body("gpt-5.4", "one"));
    let req = with_header(req, "x-api-key", ADMIN_KEY);
    let req = with_header(req, "x-conversation-id", "wp2-conversation-17");
    let req = with_header(req, "user-agent", "wp2-agent/1");
    let req = with_header(req, "x-wp2-custom", "wp2-custom-value");
    let req = with_header(
        req,
        "traceparent",
        "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01",
    );
    let req = with_header(req, "tracestate", "wp2=state");

    let (status, _) = go(app, req).await;
    assert_eq!(status, StatusCode::OK);

    let seen = pod.requests().await;
    assert_eq!(seen.len(), 1);
    let h = &seen[0].headers;
    assert_eq!(
        h.get("authorization").unwrap(),
        format!("Bearer {ADMIN_KEY}").as_str(),
        "the backend gets the router's own credential"
    );
    assert_eq!(h.get("content-type").unwrap(), "application/json");
    assert_eq!(
        h.get("traceparent").unwrap(),
        "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01"
    );
    assert_eq!(h.get("tracestate").unwrap(), "wp2=state");
    for not_forwarded in [
        "x-api-key",
        "x-conversation-id",
        "user-agent",
        "x-wp2-custom",
    ] {
        assert!(
            h.get(not_forwarded).is_none(),
            "{not_forwarded} must not reach the backend: {h:?}"
        );
    }
}

#[tokio::test]
async fn a_backend_answer_is_returned_with_its_status_body_and_headers_minus_the_stripped_ones() {
    let payload = r#"{"id":"resp_wp2","object":"response","output":[]}"#;
    let pod = MockPod::start(vec![Reply::StatusWithHeaders(
        200,
        payload.to_string(),
        vec![
            ("x-request-id", "req-wp2-7".to_string()),
            (
                "set-cookie",
                "session=wp2-backend-secret; HttpOnly".to_string(),
            ),
            ("x-rate-limit-remaining", "42".to_string()),
        ],
    )])
    .await;
    let app = router(router_state(
        &format!("a={}", pod.url),
        None,
        Some(ADMIN_KEY),
    ));

    let resp = app
        .oneshot(bearer(post(
            "/v1/responses",
            r#"{"model":"gpt-5.4","input":[]}"#,
        )))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let headers = resp.headers().clone();
    assert_eq!(headers.get("x-request-id").unwrap(), "req-wp2-7");
    assert_eq!(headers.get("x-rate-limit-remaining").unwrap(), "42");
    assert_eq!(headers.get("content-type").unwrap(), "application/json");
    assert!(
        headers.get("set-cookie").is_none(),
        "a backend's cookie must not reach the client: {headers:?}"
    );
    assert_eq!(body_string(resp.into_body()).await, payload);
}

// ---- behavior recorded for the decision register, not a requirement -------------
//
// The per-model cooldown is keyed by the request's `model` string byte for
// byte, not by the model it names: another spelling of the same model is not
// cooled. No document decides this; see the register in
// openspec/changes/recover-account-routing/design.md. Cited by no scenario.

#[tokio::test]
async fn observation_the_model_cooldown_is_keyed_by_the_raw_model_string() {
    let (spec, pod_a, pod_b) = two_pods(
        vec![
            Reply::Status(400, tier_gate_body("gpt-5.4")),
            Reply::Sse(FROM_A.into()),
        ],
        vec![Reply::Sse(FROM_B.into())],
    )
    .await;
    let app = router(router_state(&spec, None, Some(ADMIN_KEY)));

    let (_, body) = go(app.clone(), turn("gpt-5.4", "one")).await;
    assert_eq!(body, FROM_B);

    // The same model in another spelling, on a new conversation.
    let (status, body) = go(app, turn("GPT-5.4", "two")).await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::OK, FROM_A),
        "the account is not cooled for this spelling"
    );
    assert_eq!((pod_a.hit_count(), pod_b.hit_count()), (2, 1));
}

// ---- the account list an operator writes ---------------------------------------

#[test]
fn an_account_list_is_accepted_only_when_every_entry_is_a_distinct_bare_origin() {
    let ok = AccountPool::parse(" main=http://a:9879 , codex2=https://b.example/ ").unwrap();
    assert_eq!(ok.len(), 2);
    assert_eq!(ok.pinned("codex2", "").unwrap().url, "https://b.example");

    for bad in [
        "",
        ",",
        "noequals",
        "=http://x",
        "slug=",
        "slug=ftp://x",
        "slug=host:9879",
        "slug=http://pod/v1",
        "slug=http://pod?x=1",
        "main=http://a,main=http://b",
        "main=http://a,codex2=http://a",
    ] {
        assert!(AccountPool::parse(bad).is_err(), "{bad:?} must be refused");
    }
}

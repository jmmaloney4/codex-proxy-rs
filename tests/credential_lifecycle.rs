//! Characterization tests for the `credential-lifecycle` capability (#39):
//! the two credential stores, the admin contract over a real filesystem, the
//! refresh policy and what a client or an operator sees when credentials
//! cannot be had. Part of the recovered baseline `recover-credential-lifecycle`.
//!
//! Every credential here is an inert string in a temporary directory.

mod wp2_support;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use codex_proxy_rs::credentials::oauth::now_ms;
use codex_proxy_rs::credentials::{
    CredentialsError, CredentialsFetcher, EnvCredentials, FsAuthFile, OAuthCredentials,
    OAuthFetcher,
};
use codex_proxy_rs::server::router;
use http_body_util::BodyExt;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};
use tower::ServiceExt;
use wp2_support::{ADMIN_KEY, MockPod, MockTokenEndpoint, Reply, backend_state, bearer, post};

/// Inert stand-ins for token material. If one of these ever appears in a
/// response body or a log line, a test below fails.
const ACCESS: &str = "wp2-access-stand-in";
const REFRESH: &str = "wp2-refresh-stand-in";
const ACCOUNT: &str = "acct-wp2";

const HOUR_MS: i64 = 60 * 60 * 1000;

const CHAT: &str =
    r#"{"model":"gpt-5.4","stream":true,"messages":[{"role":"user","content":"hi"}]}"#;
const RESPONSES: &str = r#"{"model":"gpt-5.4","input":[],"stream":true}"#;

fn creds(access: &str, refresh: &str, expires_at_ms: i64, user: &str) -> OAuthCredentials {
    OAuthCredentials {
        access_token: access.to_string(),
        refresh_token: refresh.to_string(),
        expires_at_ms,
        user_id: user.to_string(),
    }
}

fn seed(path: &Path, access: &str, refresh: &str, expires_at_ms: i64) {
    std::fs::write(
        path,
        json!({"tokens": {
            "access_token": access,
            "refresh_token": refresh,
            "account_id": ACCOUNT,
            "expiresAt": expires_at_ms,
        }})
        .to_string(),
    )
    .unwrap();
}

/// A fetcher over a credential file that holds [`ACCESS`] and [`REFRESH`],
/// expiring at `expires_at_ms`, refreshing against `token_url`.
fn fetcher_over(
    path: &Path,
    access: &str,
    refresh: &str,
    expires_at_ms: i64,
    token_url: &str,
) -> OAuthFetcher {
    seed(path, access, refresh, expires_at_ms);
    OAuthFetcher::with_token_url(FsAuthFile::new(path), reqwest::Client::new(), token_url)
}

fn admin_post(body: Value) -> Request<Body> {
    bearer(post("/admin/credentials", body.to_string()))
}

fn admin_status() -> Request<Body> {
    bearer(
        Request::get("/admin/credentials/status")
            .body(Body::empty())
            .unwrap(),
    )
}

async fn send(app: axum::Router, req: Request<Body>) -> (StatusCode, Value) {
    let resp = app.oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn chat(app: axum::Router, path: &str) -> (StatusCode, Value) {
    send(
        app,
        bearer(post(
            path,
            if path.contains("responses") {
                RESPONSES
            } else {
                CHAT
            },
        )),
    )
    .await
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

// ---- the environment store is static ------------------------------------------

#[tokio::test]
async fn the_environment_store_retries_a_401_once_with_the_same_token() {
    // The env store cannot refresh (ADR 004 §4: refresh is a no-op), so the
    // one retry a 401 earns carries the very same token.
    let pod = MockPod::start(vec![
        Reply::Status(401, r#"{"error":"unauthorized"}"#.to_string()),
        Reply::Status(401, r#"{"error":"unauthorized"}"#.to_string()),
    ])
    .await;
    let creds = Arc::new(EnvCredentials::new(
        "wp2-env-token".to_string(),
        "acct-env".to_string(),
    ));
    let app = router(backend_state(&pod.url, creds, Some(ADMIN_KEY)));

    let (status, body) = chat(app, "/v1/chat/completions").await;
    assert_eq!(
        (status, body),
        (StatusCode::UNAUTHORIZED, json!({"error": "unauthorized"}))
    );
    assert_eq!(pod.hit_count(), 2, "one retry");

    let seen = pod.requests().await;
    for req in &seen {
        assert_eq!(
            req.headers.get("authorization").unwrap(),
            "Bearer wp2-env-token"
        );
        assert_eq!(req.headers.get("chatgpt-account-id").unwrap(), "acct-env");
    }
}

// ---- bootstrapping the file store through the admin endpoint ------------------

#[tokio::test]
async fn a_complete_bootstrap_creates_the_file_and_status_reports_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fresh").join("auth.json");
    let endpoint = MockTokenEndpoint::start(vec![]).await;
    let fetcher = Arc::new(OAuthFetcher::with_token_url(
        FsAuthFile::new(&path),
        reqwest::Client::new(),
        &endpoint.url,
    ));
    let pod = MockPod::start(vec![]).await;
    let app = router(backend_state(&pod.url, fetcher.clone(), Some(ADMIN_KEY)));

    let expires_at = now_ms() + 8 * HOUR_MS;
    let (status, body) = send(
        app.clone(),
        admin_post(json!({
            "accessToken": ACCESS, "refreshToken": REFRESH,
            "expiresAt": expires_at, "userID": "acct-pushed",
        })),
    )
    .await;
    assert_eq!(
        (status, body),
        (
            StatusCode::OK,
            json!({"status": "success", "message": "Credentials updated successfully"})
        )
    );

    // The file exists, is private, and status describes it.
    assert!(path.is_file(), "the bootstrap created the file");
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(path.parent().unwrap()), 0o700);

    let (status, body) = send(app, admin_status()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["type"], "oauth");
    assert_eq!(body["hasCredentials"], true);
    assert_eq!(body["userID"], "acct-pushed");
    assert_eq!(body["expiresAt"], expires_at);
    assert_eq!(body["isExpired"], false);
    assert_eq!(body["needsRefreshSoon"], false);
    let minutes = body["minutesUntilExpiry"].as_i64().unwrap();
    assert!(
        (470..=480).contains(&minutes),
        "minutes until expiry: {minutes}"
    );
}

#[tokio::test]
async fn an_incomplete_bootstrap_is_refused_and_creates_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let endpoint = MockTokenEndpoint::start(vec![]).await;
    let fetcher = Arc::new(OAuthFetcher::with_token_url(
        FsAuthFile::new(&path),
        reqwest::Client::new(),
        &endpoint.url,
    ));
    let pod = MockPod::start(vec![]).await;
    let app = router(backend_state(&pod.url, fetcher, Some(ADMIN_KEY)));

    let soon = now_ms() + 8 * HOUR_MS;
    for body in [
        json!({"refreshToken": REFRESH, "expiresAt": soon, "userID": ACCOUNT}),
        json!({"accessToken": ACCESS, "expiresAt": soon, "userID": ACCOUNT}),
        json!({"accessToken": ACCESS, "refreshToken": "", "expiresAt": soon, "userID": ACCOUNT}),
        json!({"accessToken": ACCESS, "refreshToken": REFRESH, "expiresAt": 0, "userID": ACCOUNT}),
        json!({}),
    ] {
        let (status, got) = send(app.clone(), admin_post(body.clone())).await;
        assert_eq!(
            (status, got.clone()),
            (
                StatusCode::BAD_REQUEST,
                json!({"error": "Missing required fields: accessToken, refreshToken, expiresAt"})
            ),
            "{body}"
        );
    }
    assert!(!path.exists(), "no file may be created by a refused push");
}

#[tokio::test]
async fn a_bootstrap_without_an_account_is_refused_and_creates_no_file() {
    // A file without an account id would be rejected by every later read, so
    // the push fails instead (as a storage failure: 500).
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let endpoint = MockTokenEndpoint::start(vec![]).await;
    let fetcher = Arc::new(OAuthFetcher::with_token_url(
        FsAuthFile::new(&path),
        reqwest::Client::new(),
        &endpoint.url,
    ));
    let pod = MockPod::start(vec![]).await;
    let app = router(backend_state(&pod.url, fetcher, Some(ADMIN_KEY)));

    let soon = now_ms() + 8 * HOUR_MS;
    for body in [
        json!({"accessToken": ACCESS, "refreshToken": REFRESH, "expiresAt": soon}),
        json!({"accessToken": ACCESS, "refreshToken": REFRESH, "expiresAt": soon, "userID": ""}),
    ] {
        let (status, got) = send(app.clone(), admin_post(body.clone())).await;
        assert_eq!(
            (status, got),
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({"error": "Failed to update credentials"})
            ),
            "{body}"
        );
    }
    assert!(!path.exists());
}

// ---- behavior recorded for the decision register, not a requirement ----------
//
// What the admin endpoint does with a body it cannot read as its request type.
// No document decides it; see the register in
// openspec/changes/recover-credential-lifecycle/design.md. Cited by no scenario.

#[tokio::test]
async fn observation_a_malformed_admin_body_is_refused_before_the_store() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let endpoint = MockTokenEndpoint::start(vec![]).await;
    let fetcher = Arc::new(OAuthFetcher::with_token_url(
        FsAuthFile::new(&path),
        reqwest::Client::new(),
        &endpoint.url,
    ));
    let pod = MockPod::start(vec![]).await;
    let app = router(backend_state(&pod.url, fetcher, Some(ADMIN_KEY)));

    // Not JSON.
    let (status, body) = send(
        app.clone(),
        bearer(post("/admin/credentials", "{wp2 not json")),
    )
    .await;
    eprintln!("wp2-observation: not-json admin body -> {status} {body}");
    assert!(status.is_client_error(), "{status}");

    // A field of the wrong type.
    let (status, body) = send(
        app.clone(),
        admin_post(json!({"accessToken": ACCESS, "refreshToken": REFRESH, "expiresAt": "soon", "userID": ACCOUNT})),
    )
    .await;
    eprintln!("wp2-observation: wrong-type admin body -> {status} {body}");
    assert!(status.is_client_error(), "{status}");

    // The right JSON with no content type.
    let (status, body) = send(
        app.clone(),
        bearer(
            Request::post("/admin/credentials")
                .body(Body::from(
                    json!({"accessToken": ACCESS, "refreshToken": REFRESH, "expiresAt": 1})
                        .to_string(),
                ))
                .unwrap(),
        ),
    )
    .await;
    eprintln!("wp2-observation: no-content-type admin body -> {status} {body}");
    assert!(status.is_client_error(), "{status}");

    assert!(
        !path.exists(),
        "no file may be created by an unreadable push"
    );
}

// ---- failed writes -------------------------------------------------------------

#[tokio::test]
async fn a_write_that_fails_leaves_no_temporary_file_behind() {
    // The target path is a directory, so the final rename fails after the
    // temporary file was written.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    std::fs::create_dir(&path).unwrap();

    let err = FsAuthFile::new(&path)
        .init(&creds(ACCESS, REFRESH, 1, ACCOUNT))
        .await
        .expect_err("the rename onto a directory fails");
    assert!(matches!(err, CredentialsError::Storage(_)), "{err:?}");

    let mut names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["auth.json"],
        "no token-bearing temporary file is left"
    );
}

#[tokio::test]
async fn an_update_over_an_unwritable_volume_is_a_500_and_keeps_the_stored_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let endpoint = MockTokenEndpoint::start(vec![]).await;
    let fetcher = Arc::new(fetcher_over(
        &path,
        ACCESS,
        REFRESH,
        now_ms() + 8 * HOUR_MS,
        &endpoint.url,
    ));
    let pod = MockPod::start(vec![]).await;
    let app = router(backend_state(&pod.url, fetcher, Some(ADMIN_KEY)));

    // Make the volume unwritable. If this process can write anyway (root),
    // the test cannot show anything and says so.
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
    let probe = dir.path().join("wp2-probe");
    if std::fs::write(&probe, b"").is_ok() {
        std::fs::remove_file(&probe).unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        eprintln!("wp2: skipping: the volume stays writable for this user");
        return;
    }

    let (status, body) = send(
        app.clone(),
        admin_post(json!({"accessToken": "wp2-new-access", "refreshToken": "wp2-new-refresh", "expiresAt": 1})),
    )
    .await;
    assert_eq!(
        (status, body),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"error": "Failed to update credentials"})
        )
    );

    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        raw["tokens"]["access_token"], ACCESS,
        "the stored token is untouched"
    );
    assert_eq!(raw["tokens"]["refresh_token"], REFRESH);
    let residue = std::fs::read_dir(dir.path())
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".tmp")
        })
        .count();
    assert_eq!(residue, 0);
}

// ---- status --------------------------------------------------------------------

#[tokio::test]
async fn status_flags_follow_the_stored_expiry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let endpoint = MockTokenEndpoint::start(vec![]).await;
    // Inside the 60-minute refresh buffer, not yet expired.
    let fetcher = Arc::new(fetcher_over(
        &path,
        ACCESS,
        REFRESH,
        now_ms() + 30 * 60 * 1000,
        &endpoint.url,
    ));
    let pod = MockPod::start(vec![]).await;
    let app = router(backend_state(&pod.url, fetcher, Some(ADMIN_KEY)));
    let (status, body) = send(app, admin_status()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["needsRefreshSoon"], true);
    assert_eq!(body["isExpired"], false);

    // Long past.
    let fetcher = Arc::new(fetcher_over(
        &path,
        ACCESS,
        REFRESH,
        now_ms() - HOUR_MS,
        &endpoint.url,
    ));
    let app = router(backend_state(&pod.url, fetcher, Some(ADMIN_KEY)));
    let (status, body) = send(app, admin_status()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["needsRefreshSoon"], true);
    assert_eq!(body["isExpired"], true);
    assert_eq!(
        endpoint.hits.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "status never refreshes"
    );
}

#[tokio::test]
async fn status_of_a_missing_or_unreadable_file_reports_no_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let endpoint = MockTokenEndpoint::start(vec![]).await;
    let pod = MockPod::start(vec![]).await;

    // No file at all.
    let missing = dir.path().join("none").join("auth.json");
    let fetcher = Arc::new(OAuthFetcher::with_token_url(
        FsAuthFile::new(&missing),
        reqwest::Client::new(),
        &endpoint.url,
    ));
    let app = router(backend_state(&pod.url, fetcher, Some(ADMIN_KEY)));
    let (status, body) = send(app, admin_status()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["type"], "oauth");
    assert_eq!(body["hasCredentials"], false);
    assert!(
        body["error"].as_str().is_some_and(|e| !e.is_empty()),
        "{body}"
    );

    // A file that is not JSON.
    let broken = dir.path().join("broken.json");
    std::fs::write(&broken, "wp2-file-text-not-json").unwrap();
    let fetcher = Arc::new(OAuthFetcher::with_token_url(
        FsAuthFile::new(&broken),
        reqwest::Client::new(),
        &endpoint.url,
    ));
    let app = router(backend_state(&pod.url, fetcher, Some(ADMIN_KEY)));
    let (status, body) = send(app, admin_status()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["type"], "oauth");
    assert_eq!(body["hasCredentials"], false);
    // Control: the error names the file as invalid, so a leaked file
    // contents would have been in the same string.
    let error = body["error"].as_str().unwrap();
    assert!(error.contains("credentials file is invalid"), "{error}");
    assert!(!error.contains("wp2-file-text-not-json"), "{error}");
}

// ---- credential material is not disclosed --------------------------------------

#[tokio::test]
async fn admin_responses_carry_no_token_material() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let endpoint = MockTokenEndpoint::start(vec![]).await;
    let fetcher = Arc::new(fetcher_over(
        &path,
        ACCESS,
        REFRESH,
        now_ms() + 2 * HOUR_MS,
        &endpoint.url,
    ));
    let pod = MockPod::start(vec![]).await;
    let app = router(backend_state(&pod.url, fetcher, Some(ADMIN_KEY)));

    let (status, status_body) = send(app.clone(), admin_status()).await;
    assert_eq!(status, StatusCode::OK);
    let text = status_body.to_string();
    assert!(text.contains(ACCOUNT), "control: the file was read: {text}");
    assert!(
        !text.contains(ACCESS),
        "the access token is in the status body"
    );
    assert!(
        !text.contains(REFRESH),
        "the refresh token is in the status body"
    );

    let (status, update_body) = send(
        app,
        admin_post(json!({"accessToken": "wp2-pushed-access", "refreshToken": "wp2-pushed-refresh", "expiresAt": 1})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let text = update_body.to_string();
    assert!(
        text.contains("success"),
        "control: the push was handled: {text}"
    );
    assert!(
        !text.contains("wp2-pushed-access") && !text.contains("wp2-pushed-refresh"),
        "{text}"
    );
}

#[tokio::test]
async fn an_error_body_for_an_unusable_file_quotes_none_of_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    std::fs::write(&path, "wp2-file-secret-stand-in is not json").unwrap();
    let endpoint = MockTokenEndpoint::start(vec![]).await;
    let fetcher = Arc::new(OAuthFetcher::with_token_url(
        FsAuthFile::new(&path),
        reqwest::Client::new(),
        &endpoint.url,
    ));
    let pod = MockPod::start(vec![]).await;
    let app = router(backend_state(&pod.url, fetcher, Some(ADMIN_KEY)));

    let (status, body) = chat(app, "/v1/chat/completions").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let error = body["error"].as_str().unwrap();
    assert!(
        error.starts_with("Failed to communicate with upstream API:"),
        "{error}"
    );
    assert!(!error.contains("wp2-file-secret-stand-in"), "{error}");
    assert_eq!(pod.hit_count(), 0);
}

// No test here asserts anything about the proxy's log output. That claim was
// attempted and dropped: a log line captured in-process is not reliable
// enough to fail when a credential leaked into it. tracing-core caches each
// log site's enabled state for the whole process, and while a capture
// subscriber is the only registered one that cache is rebuilt against
// whichever thread reaches the site first (tracing-core 0.1.37,
// `Dispatchers::rebuilder`), so another test's thread can silently switch a
// line off for the rest of the process. Measured: the middleware's own request
// line went missing in about one run in eight of this target, at two test
// threads, whether or not the sites were pre-registered. A control cannot fix
// that: the line it controls for may be the line that disappears. See the
// decision register in openspec/changes/recover-credential-lifecycle/design.md.

// ---- the refresh policy --------------------------------------------------------

#[tokio::test]
async fn a_non_positive_token_lifetime_is_rejected_and_the_stored_token_used() {
    let endpoint = MockTokenEndpoint::start(vec![(
        200,
        json!({"access_token": "wp2-fresh-access", "refresh_token": "wp2-fresh-refresh", "expires_in": 0}),
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let fetcher = fetcher_over(&path, ACCESS, REFRESH, now_ms() - 1000, &endpoint.url);

    let got = fetcher
        .get_credentials()
        .await
        .expect("the stored token is used");
    assert_eq!(got.token, ACCESS);
    assert_eq!(
        endpoint.hits.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the endpoint was asked once"
    );
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        raw["tokens"]["access_token"], ACCESS,
        "nothing bogus was persisted"
    );
}

#[tokio::test]
async fn an_unrotated_refresh_token_is_kept() {
    let endpoint = MockTokenEndpoint::start(vec![(
        200,
        json!({"access_token": "wp2-fresh-access", "refresh_token": "", "expires_in": 3600}),
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let fetcher = fetcher_over(&path, ACCESS, REFRESH, now_ms() - 1000, &endpoint.url);

    let got = fetcher.get_credentials().await.expect("refreshes");
    assert_eq!(got.token, "wp2-fresh-access");
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(raw["tokens"]["access_token"], "wp2-fresh-access");
    assert_eq!(
        raw["tokens"]["refresh_token"], REFRESH,
        "an empty refresh token does not erase the stored one"
    );
}

#[tokio::test]
async fn a_failed_forced_refresh_fails_the_request_with_503() {
    // An expired token whose refresh fails: the stale token is sent (one
    // upstream hit), the upstream rejects it, and the forced refresh that
    // the 401 earns fails too — so the request ends in a 503, with no
    // second attempt.
    let endpoint =
        MockTokenEndpoint::start(vec![(500, json!({"error": "wp2 token endpoint down"}))]).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let fetcher = Arc::new(fetcher_over(
        &path,
        ACCESS,
        REFRESH,
        now_ms() - 1000,
        &endpoint.url,
    ));
    let pod = MockPod::start(vec![Reply::Status(
        401,
        r#"{"error":"unauthorized"}"#.to_string(),
    )])
    .await;
    let app = router(backend_state(&pod.url, fetcher, Some(ADMIN_KEY)));

    let (status, body) = chat(app, "/v1/chat/completions").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let error = body["error"].as_str().unwrap();
    assert!(
        error.starts_with(
            "Failed to communicate with upstream API: token expired and refresh failed"
        ),
        "{error}"
    );
    assert_eq!(
        pod.hit_count(),
        1,
        "no second attempt after a failed forced refresh"
    );
}

// ---- an unusable store ---------------------------------------------------------

#[tokio::test]
async fn a_missing_credential_file_fails_data_plane_requests_with_503() {
    let endpoint = MockTokenEndpoint::start(vec![]).await;
    let dir = tempfile::tempdir().unwrap();
    let fetcher = Arc::new(OAuthFetcher::with_token_url(
        FsAuthFile::new(dir.path().join("none").join("auth.json")),
        reqwest::Client::new(),
        &endpoint.url,
    ));
    let pod = MockPod::start(vec![]).await;
    let app = router(backend_state(&pod.url, fetcher, Some(ADMIN_KEY)));

    for path in ["/v1/chat/completions", "/v1/responses"] {
        let (status, body) = chat(app.clone(), path).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{path}");
        let error = body["error"].as_str().unwrap();
        assert!(
            error.starts_with("Failed to communicate with upstream API: failed to get credentials"),
            "{path}: {error}"
        );
    }
    assert_eq!(
        pod.hit_count(),
        0,
        "nothing is sent upstream without credentials"
    );
}

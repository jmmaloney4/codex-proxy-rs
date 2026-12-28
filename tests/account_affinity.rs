//! Characterization tests for the `account-affinity` capability (#39): how a
//! router with an affinity store keeps a conversation on one account, what it
//! does without a store or without an identity, and what the store guarantees.
//! Part of the recovered baseline `recover-account-affinity`.
//!
//! The tests whose name starts with `redis_` need a disposable Redis-compatible
//! server. They are ignored by default so that a plain `cargo test` never
//! reports Redis coverage it did not exercise. To run them, set
//! `CODEX_PROXY_TEST_REDIS_SERVER` to a `redis-server`-compatible binary and
//! pass `--ignored`. Each one starts its own instance on 127.0.0.1 and stops
//! it by the child it started.

mod wp2_support;

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use codex_proxy_rs::affinity::{AffinityStore, InMemoryAffinityStore, Pin, RedisAffinityStore};
use codex_proxy_rs::conversation::resolve_conversation_key;
use codex_proxy_rs::server::router;
use pretty_assertions::assert_eq;
use serde_json::Value;
use tokio::sync::Mutex;
use tower::ServiceExt;
use wp2_support::{
    ADMIN_KEY, MockPod, RecordingStore, Reply, bearer, body_string, chat_body, post,
    responses_body, router_state,
};

const FROM_A: &str = "data: from-a\n\n";
const FROM_B: &str = "data: from-b\n\n";

/// The conversation key the proxy derives for a request body.
fn key_of_body(body: &str) -> String {
    let body: Value = serde_json::from_str(body).unwrap();
    resolve_conversation_key(&HeaderMap::new(), &body)
        .expect("a head resolves")
        .key
}

/// The conversation key the proxy derives for a chat head.
fn key_of(model: &str, head: &str) -> String {
    key_of_body(&chat_body(model, head))
}

fn turn(model: &str, head: &str) -> Request<Body> {
    bearer(post("/v1/chat/completions", chat_body(model, head)))
}

async fn go(app: axum::Router, req: Request<Body>) -> (StatusCode, String) {
    let resp = app.oneshot(req).await.unwrap();
    let status = resp.status();
    (status, body_string(resp.into_body()).await)
}

/// Two pods, "a" and "b", each answering every request with its own body.
async fn two_pods(n: usize) -> (String, MockPod, MockPod) {
    let pod_a = MockPod::start(vec![Reply::Sse(FROM_A.into()); n]).await;
    let pod_b = MockPod::start(vec![Reply::Sse(FROM_B.into()); n]).await;
    (format!("a={},b={}", pod_a.url, pod_b.url), pod_a, pod_b)
}

async fn pinned(store: &InMemoryAffinityStore, model: &str, head: &str) -> Option<Pin> {
    store.get(&key_of(model, head)).await
}

// ---- a conversation stays on its account ---------------------------------------

#[tokio::test]
async fn every_turn_of_a_conversation_goes_to_the_account_of_its_first_turn() {
    let (spec, pod_a, pod_b) = two_pods(2).await;
    let store = Arc::new(InMemoryAffinityStore::default());
    let app = router(router_state(&spec, Some(store.clone()), Some(ADMIN_KEY)));

    let (status, first) = go(app.clone(), turn("gpt-5.4", "wp2 one conversation")).await;
    assert_eq!((status, first.as_str()), (StatusCode::OK, FROM_A));
    assert_eq!(
        pinned(&store, "gpt-5.4", "wp2 one conversation")
            .await
            .map(|p| p.slug)
            .as_deref(),
        Some("a"),
        "the first turn pins the conversation"
    );

    let (status, second) = go(app, turn("gpt-5.4", "wp2 one conversation")).await;
    assert_eq!(
        (status, second.as_str()),
        (StatusCode::OK, FROM_A),
        "the second turn follows the pin"
    );
    assert_eq!((pod_a.hit_count(), pod_b.hit_count()), (2, 0));
}

#[tokio::test]
async fn a_conversation_on_the_responses_endpoint_is_pinned_and_followed_too() {
    let (spec, pod_a, pod_b) = two_pods(2).await;
    let store = Arc::new(InMemoryAffinityStore::default());
    let app = router(router_state(&spec, Some(store.clone()), Some(ADMIN_KEY)));

    let body = responses_body("gpt-5.4", "wp2 responses conversation");
    let (status, first) = go(app.clone(), bearer(post("/v1/responses", body.clone()))).await;
    assert_eq!((status, first.as_str()), (StatusCode::OK, FROM_A));
    let (status, second) = go(app, bearer(post("/v1/responses", body))).await;
    assert_eq!((status, second.as_str()), (StatusCode::OK, FROM_A));
    assert_eq!((pod_a.hit_count(), pod_b.hit_count()), (2, 0));
    let key = key_of_body(&responses_body("gpt-5.4", "wp2 responses conversation"));
    assert_eq!(
        store.get(&key).await.map(|p| p.slug),
        Some("a".to_string()),
        "the pin was written for the Responses-shaped head"
    );
}

#[tokio::test]
async fn a_later_turn_follows_a_failing_pinned_account_to_another() {
    let pod_a = MockPod::start(vec![
        Reply::Sse(FROM_A.into()),
        Reply::Status(429, "{}".into()),
    ])
    .await;
    let pod_b = MockPod::start(vec![Reply::Sse(FROM_B.into())]).await;
    let spec = format!("a={},b={}", pod_a.url, pod_b.url);
    let store = Arc::new(InMemoryAffinityStore::default());
    let app = router(router_state(&spec, Some(store.clone()), Some(ADMIN_KEY)));

    let (status, _) = go(app.clone(), turn("gpt-5.4", "wp2 re-pin")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        pinned(&store, "gpt-5.4", "wp2 re-pin").await.unwrap().slug,
        "a"
    );

    // The pinned account now rate-limits this turn.
    let (status, body) = go(app, turn("gpt-5.4", "wp2 re-pin")).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, FROM_B));
    assert_eq!(
        pinned(&store, "gpt-5.4", "wp2 re-pin").await.unwrap().slug,
        "b",
        "re-pinned to the account that answered"
    );
}

#[tokio::test]
async fn a_pin_is_removed_when_no_account_answers_a_later_turn() {
    let pod_a = MockPod::start(vec![
        Reply::Sse(FROM_A.into()),
        Reply::Status(429, "{}".into()),
    ])
    .await;
    let pod_b = MockPod::start(vec![Reply::Status(429, r#"{"error":"from-b"}"#.into())]).await;
    let spec = format!("a={},b={}", pod_a.url, pod_b.url);
    let store = Arc::new(InMemoryAffinityStore::default());
    let app = router(router_state(&spec, Some(store.clone()), Some(ADMIN_KEY)));

    go(app.clone(), turn("gpt-5.4", "wp2 dropped pin")).await;
    assert!(
        pinned(&store, "gpt-5.4", "wp2 dropped pin").await.is_some(),
        "control: pinned first"
    );

    let (status, body) = go(app, turn("gpt-5.4", "wp2 dropped pin")).await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::TOO_MANY_REQUESTS, r#"{"error":"from-b"}"#)
    );
    assert!(
        pinned(&store, "gpt-5.4", "wp2 dropped pin").await.is_none(),
        "the stale pin is gone"
    );
}

#[tokio::test]
async fn a_model_change_between_turns_does_not_move_the_conversation() {
    let (spec, pod_a, pod_b) = two_pods(2).await;
    let store = Arc::new(InMemoryAffinityStore::default());
    let app = router(router_state(&spec, Some(store.clone()), Some(ADMIN_KEY)));

    let head = "wp2 model switch";
    let (status, _) = go(app.clone(), turn("gpt-5.4", head)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        pinned(&store, "gpt-5.4", head).await.unwrap().model,
        "gpt-5.4"
    );

    let (status, body) = go(app, turn("gpt-5.6-luna", head)).await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::OK, FROM_A),
        "still the pinned account"
    );
    assert_eq!((pod_a.hit_count(), pod_b.hit_count()), (2, 0));
    assert_eq!(
        pinned(&store, "gpt-5.4", head).await.unwrap().model,
        "gpt-5.6-luna",
        "the pin records the latest model"
    );
}

#[tokio::test]
async fn a_turn_that_is_answered_writes_the_pin_again() {
    let (spec, pod_a, pod_b) = two_pods(2).await;
    let store = Arc::new(RecordingStore::new());
    let app = router(router_state(&spec, Some(store.clone()), Some(ADMIN_KEY)));

    go(app.clone(), turn("gpt-5.4", "wp2 renew")).await;
    assert_eq!(store.puts.load(std::sync::atomic::Ordering::SeqCst), 1);
    go(app, turn("gpt-5.4", "wp2 renew")).await;
    assert_eq!(
        store.puts.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "every answered turn re-writes the pin"
    );
    assert_eq!((pod_a.hit_count(), pod_b.hit_count()), (2, 0));
}

// ---- a pin the router cannot use ------------------------------------------------

#[tokio::test]
async fn a_pinned_account_in_cooldown_is_not_used() {
    // Put "a" into cooldown through another conversation, then send a
    // conversation that is pinned to "a".
    let pod_a = MockPod::start(vec![Reply::Status(429, "{}".into())]).await;
    let pod_b = MockPod::start(vec![Reply::Sse(FROM_B.into()); 2]).await;
    let spec = format!("a={},b={}", pod_a.url, pod_b.url);
    let store = Arc::new(InMemoryAffinityStore::default());
    store
        .put(
            &key_of("gpt-5.4", "wp2 pinned to a"),
            &Pin {
                slug: "a".to_string(),
                model: "gpt-5.4".to_string(),
            },
        )
        .await;
    let app = router(router_state(&spec, Some(store.clone()), Some(ADMIN_KEY)));

    let (status, body) = go(app.clone(), turn("gpt-5.4", "wp2 other conversation")).await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::OK, FROM_B),
        "\"a\" rate-limits the other conversation"
    );

    let (status, body) = go(app, turn("gpt-5.4", "wp2 pinned to a")).await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::OK, FROM_B),
        "the pin to a cooling account is not followed"
    );
    assert_eq!(
        pinned(&store, "gpt-5.4", "wp2 pinned to a")
            .await
            .unwrap()
            .slug,
        "b",
        "and the conversation is re-pinned"
    );
    // Without this the answer alone cannot tell "the cooling pin was not
    // followed" from "it was followed, the account rate-limited, and the
    // request was carried over": both end at `b`. What distinguishes them is
    // whether the cooling account was asked at all.
    assert_eq!(
        pod_a.hit_count(),
        1,
        "the cooling account is not asked again, rather than asked and failed over from"
    );
}

#[tokio::test]
async fn a_pin_naming_an_account_not_in_the_pool_is_replaced() {
    let (spec, pod_a, pod_b) = two_pods(1).await;
    let store = Arc::new(InMemoryAffinityStore::default());
    store
        .put(
            &key_of("gpt-5.4", "wp2 ghost pin"),
            &Pin {
                slug: "ghost".to_string(),
                model: "gpt-5.4".to_string(),
            },
        )
        .await;
    let app = router(router_state(&spec, Some(store.clone()), Some(ADMIN_KEY)));

    let (status, body) = go(app, turn("gpt-5.4", "wp2 ghost pin")).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, FROM_A));
    assert_eq!(
        pinned(&store, "gpt-5.4", "wp2 ghost pin")
            .await
            .unwrap()
            .slug,
        "a"
    );
    assert_eq!((pod_a.hit_count(), pod_b.hit_count()), (1, 0));
}

// ---- no store, no identity ------------------------------------------------------

#[tokio::test]
async fn without_a_store_turns_of_one_conversation_are_not_kept_together() {
    let (spec, pod_a, pod_b) = two_pods(1).await;
    let app = router(router_state(&spec, None, Some(ADMIN_KEY)));

    let (_, first) = go(app.clone(), turn("gpt-5.4", "wp2 stateless")).await;
    let (status, second) = go(app, turn("gpt-5.4", "wp2 stateless")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (first.as_str(), second.as_str()),
        (FROM_A, FROM_B),
        "each turn is a fresh round-robin pick"
    );
    assert_eq!((pod_a.hit_count(), pod_b.hit_count()), (1, 1));
}

#[tokio::test]
async fn a_request_without_an_identity_neither_reads_nor_writes_the_store() {
    let pod = MockPod::start(vec![Reply::Sse(FROM_A.into())]).await;
    let store = Arc::new(RecordingStore::new());
    let app = router(router_state(
        &format!("a={}", pod.url),
        Some(store.clone()),
        Some(ADMIN_KEY),
    ));

    // No header, no system message, no first user message.
    let (status, body) = go(
        app,
        bearer(post(
            "/v1/chat/completions",
            r#"{"model":"gpt-5.4","messages":[]}"#,
        )),
    )
    .await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, FROM_A));
    use std::sync::atomic::Ordering::SeqCst;
    assert_eq!(
        (
            store.gets.load(SeqCst),
            store.puts.load(SeqCst),
            store.clears.load(SeqCst)
        ),
        (0, 0, 0)
    );
}

// ---- a disposable Redis-compatible server ----------------------------------------

/// A server this test started. Dropping it stops it, by the child it spawned.
struct RespServer {
    child: std::process::Child,
    url: String,
    /// Keeps the server's working directory alive with it.
    _dir: tempfile::TempDir,
}

impl Drop for RespServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn start_resp_server(port: u16) -> RespServer {
    let binary = std::env::var("CODEX_PROXY_TEST_REDIS_SERVER").expect(
        "set CODEX_PROXY_TEST_REDIS_SERVER to a redis-server-compatible binary and run with --ignored",
    );
    let dir = tempfile::tempdir().unwrap();
    let child = std::process::Command::new(binary)
        .args([
            "--port",
            &port.to_string(),
            "--bind",
            "127.0.0.1",
            "--save",
            "",
            "--appendonly",
            "no",
            "--dir",
            dir.path().to_str().unwrap(),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("the server binary starts");

    let url = format!("redis://127.0.0.1:{port}");
    // Wait for the port to accept a connection.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok()
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the server did not start"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    RespServer {
        child,
        url,
        _dir: dir,
    }
}

async fn connect(server: &RespServer, ttl_secs: u64) -> RedisAffinityStore {
    RedisAffinityStore::connect(&server.url, ttl_secs)
        .await
        .expect("connects to the disposable server")
}

#[tokio::test]
#[ignore = "needs a disposable Redis-compatible server: set CODEX_PROXY_TEST_REDIS_SERVER and run with --ignored"]
async fn redis_a_pin_expires_after_the_configured_ttl() {
    let server = start_resp_server(16391).await;
    let store = connect(&server, 1).await;
    let key = "wp2-redis-ttl-expiry";

    store
        .put(
            key,
            &Pin {
                slug: "a".to_string(),
                model: String::new(),
            },
        )
        .await;
    assert_eq!(
        store.get(key).await.map(|p| p.slug),
        Some("a".to_string()),
        "control: the pin was written"
    );

    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(store.get(key).await, None, "one TTL later the pin is gone");
}

#[tokio::test]
#[ignore = "needs a disposable Redis-compatible server: set CODEX_PROXY_TEST_REDIS_SERVER and run with --ignored"]
async fn redis_each_write_restarts_the_pins_ttl() {
    let server = start_resp_server(16392).await;
    let store = connect(&server, 2).await;
    let key = "wp2-redis-ttl-renewal";
    let pin = Pin {
        slug: "a".to_string(),
        model: String::new(),
    };

    store.put(key, &pin).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    store.put(key, &pin).await;
    // Three seconds after the first write, one and a half after the second.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        store.get(key).await.is_some(),
        "the second write restarted the TTL"
    );

    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert!(
        store.get(key).await.is_none(),
        "and it still expires after a TTL without a write"
    );
}

#[tokio::test]
#[ignore = "needs a disposable Redis-compatible server: set CODEX_PROXY_TEST_REDIS_SERVER and run with --ignored"]
async fn redis_two_routers_over_one_store_agree_on_a_conversations_account() {
    // Two router instances: separate pools, separate store connections, one
    // server. The second sees the pin the first wrote.
    let server = start_resp_server(16393).await;
    let (spec, pod_a, pod_b) = two_pods(2).await;
    let store_a = Arc::new(connect(&server, 60).await);
    let store_b = Arc::new(connect(&server, 60).await);

    let router_one = router(router_state(&spec, Some(store_a), Some(ADMIN_KEY)));

    // A throwaway conversation first, so this pool's counter has moved on. That
    // matters: the second router below has a counter of its own, so without the
    // shared pin it would round-robin to the account the first one did *not*
    // use, and the answer alone could not tell a followed pin from a coincidence.
    let (status, _) = go(router_one.clone(), turn("gpt-5.4", "wp2 throwaway")).await;
    assert_eq!(status, StatusCode::OK);

    let (status, first) = go(router_one, turn("gpt-5.4", "wp2 two routers")).await;
    assert_eq!((status, first.as_str()), (StatusCode::OK, FROM_B));

    let router_two = router(router_state(&spec, Some(store_b), Some(ADMIN_KEY)));
    let (status, second) = go(router_two, turn("gpt-5.4", "wp2 two routers")).await;
    assert_eq!(
        (status, second.as_str()),
        (StatusCode::OK, FROM_B),
        "the second router follows the shared pin"
    );
    assert_eq!(
        (pod_a.hit_count(), pod_b.hit_count()),
        (1, 2),
        "the throwaway went to a, both turns of the conversation to b"
    );
}

#[tokio::test]
#[ignore = "needs a disposable Redis-compatible server: set CODEX_PROXY_TEST_REDIS_SERVER and run with --ignored"]
async fn redis_a_lookup_during_a_store_outage_yields_no_pin() {
    let mut server = start_resp_server(16394).await;
    let store = connect(&server, 60).await;
    let key = "wp2-redis-outage-lookup";

    store
        .put(
            key,
            &Pin {
                slug: "a".to_string(),
                model: String::new(),
            },
        )
        .await;
    assert!(
        store.get(key).await.is_some(),
        "control: the pin was written while the store was up"
    );

    // The store goes away.
    server.child.kill().unwrap();
    server.child.wait().unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;

    let looked_up = tokio::time::timeout(Duration::from_secs(5), store.get(key)).await;
    assert_eq!(
        looked_up,
        Ok(None),
        "an unreachable store is a miss, not an error or a wait"
    );
}

// ---- behavior recorded for the decision register, not a requirement -------------
//
// ADR 007 §4 says a store outage degrades to stateless routing and never
// fails a request. Observed against a disposable server: after the server
// stops, a lookup returns at once, but a write does not return. A request
// that has a conversation identity writes its pin after the backend answers,
// so during an outage such a request is never answered: it stalls for as
// long as the store is gone (more than four minutes in the first run of this
// test). See the register in
// openspec/changes/recover-account-affinity/design.md. Cited by no scenario.

#[tokio::test]
#[ignore = "needs a disposable Redis-compatible server: set CODEX_PROXY_TEST_REDIS_SERVER and run with --ignored"]
async fn observation_redis_a_store_outage_stalls_requests_that_have_an_identity() {
    let mut server = start_resp_server(16396).await;
    let (spec, pod_a, pod_b) = two_pods(2).await;
    let store = Arc::new(connect(&server, 60).await);
    let app = router(router_state(&spec, Some(store.clone()), Some(ADMIN_KEY)));

    let (status, _) = go(app.clone(), turn("gpt-5.4", "wp2 outage")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        store.get(&key_of("gpt-5.4", "wp2 outage")).await.is_some(),
        "control: the pin was written while the store was up"
    );

    // The store goes away.
    server.child.kill().unwrap();
    server.child.wait().unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;

    let answered = tokio::time::timeout(
        Duration::from_secs(3),
        go(app, turn("gpt-5.4", "wp2 outage")),
    )
    .await;
    assert!(
        answered.is_err(),
        "the request was answered during the outage: this suspected defect is gone; update the register"
    );
    assert_eq!(
        pod_a.hit_count() + pod_b.hit_count(),
        2,
        "the backend answered; the client never heard it"
    );
}

#[tokio::test]
#[ignore = "needs a disposable Redis-compatible server: set CODEX_PROXY_TEST_REDIS_SERVER and run with --ignored"]
async fn redis_concurrent_first_turns_of_one_conversation_are_all_answered() {
    let server = start_resp_server(16395).await;
    let (spec, pod_a, pod_b) = two_pods(8).await;
    let store = Arc::new(connect(&server, 60).await);
    let app = router(router_state(&spec, Some(store), Some(ADMIN_KEY)));

    let results = Arc::new(Mutex::new(Vec::new()));
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let app = app.clone();
        let results = Arc::clone(&results);
        tasks.push(tokio::spawn(async move {
            let (status, _) = go(app, turn("gpt-5.4", "wp2 concurrent first turns")).await;
            results.lock().await.push(status);
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
    let got = results.lock().await.clone();
    assert!(got.iter().all(|s| *s == StatusCode::OK), "{got:?}");
    assert_eq!(
        pod_a.hit_count() + pod_b.hit_count(),
        8,
        "every request was sent on exactly once"
    );
}

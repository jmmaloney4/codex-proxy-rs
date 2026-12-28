//! Observability an operator reads from inside the process: the request log
//! line, and what `/metrics` serves and when it changes.
//!
//! Log lines are captured on the test thread by a subscriber that records each
//! event with exactly the fields the event carries, so a claim about "only
//! these fields" is a claim about the whole line. Quota comes from a loopback
//! upstream that can attach the quota headers to its answers.

mod support;

#[path = "support/operational.rs"]
mod ops;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderValue, Request, StatusCode};
use codex_proxy_rs::server::router;
use http_body_util::BodyExt;
use ops::Reply;
use serde_json::{Value, json};
use support::{StaticCredentials, TEST_ADMIN_KEY, codex_sse_fixture, test_state};
use tower::ServiceExt;

/// `GET path` through the router with no key: status, content type, body.
async fn get(app: &Router, path: &str) -> (StatusCode, Option<HeaderValue>, String) {
    let response = app
        .clone()
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let content_type = response.headers().get("content-type").cloned();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        content_type,
        String::from_utf8_lossy(&body).into_owned(),
    )
}

async fn metrics(app: &Router) -> String {
    let (status, content_type, body) = get(app, "/metrics").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        content_type.unwrap(),
        "text/plain; version=0.0.4",
        "content type of /metrics"
    );
    body
}

/// A chat-completion request with the test key.
fn chat_request(stream: bool) -> Request<Body> {
    Request::post("/v1/chat/completions")
        .header("authorization", format!("Bearer {TEST_ADMIN_KEY}"))
        .header("content-type", "application/json")
        .body(Body::from(
            json!({"model": "gpt-5", "stream": stream, "messages": [{"role": "user", "content": "hi"}]})
                .to_string(),
        ))
        .unwrap()
}

/// The lines of `/metrics` output that carry a series.
fn samples(metrics: &str) -> Vec<&str> {
    metrics
        .lines()
        .filter(|line| line.starts_with("codex_subscription_") && line.contains('{'))
        .collect()
}

fn assert_no_samples(metrics: &str, context: &str) {
    assert!(
        samples(metrics).is_empty(),
        "{context}: series present:\n{metrics}"
    );
}

#[test]
fn every_request_is_logged_with_its_method_target_user_agent_status_and_duration() {
    let (_, logs) = ops::with_logs(|_| async {
        let upstream = ops::start_upstream(vec![]).await;
        let app = router(test_state(
            &upstream.url,
            Arc::new(StaticCredentials::new("t", "a")),
        ));
        let request = |method: &str, target: &str, agent: &str, body: Body| {
            Request::builder()
                .method(method)
                .uri(target)
                .header("user-agent", agent)
                .header("content-type", "application/json")
                .body(body)
                .unwrap()
        };
        // Served, refused at the admin gate, and no such route.
        app.clone()
            .oneshot(request(
                "GET",
                "/health?probe=1",
                "probe-agent/7",
                Body::empty(),
            ))
            .await
            .unwrap();
        app.clone()
            .oneshot(request(
                "POST",
                "/v1/chat/completions",
                "probe-agent/8",
                Body::from("{}"),
            ))
            .await
            .unwrap();
        app.clone()
            .oneshot(request("GET", "/nowhere", "probe-agent/9", Body::empty()))
            .await
            .unwrap();
    });

    let requests = logs.with_message("request");
    assert_eq!(requests.len(), 3, "one line per request");
    for line in &requests {
        let keys: Vec<&str> = line.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            [
                "duration_ms",
                "message",
                "method",
                "status",
                "uri",
                "user_agent"
            ],
            "the request line carries these fields and no others: {line:?}"
        );
        line["duration_ms"]
            .parse::<u64>()
            .unwrap_or_else(|_| panic!("duration_ms is a whole number of milliseconds: {line:?}"));
    }

    // The target is logged whole, query string included.
    assert_eq!(
        without_duration(requests[0].clone()),
        line(&[
            ("method", "GET"),
            ("uri", "/health?probe=1"),
            ("user_agent", "probe-agent/7"),
            ("status", "200"),
        ])
    );
    assert_eq!(
        without_duration(requests[1].clone()),
        line(&[
            ("method", "POST"),
            ("uri", "/v1/chat/completions"),
            ("user_agent", "probe-agent/8"),
            ("status", "401"),
        ])
    );
    assert_eq!(
        without_duration(requests[2].clone()),
        line(&[
            ("method", "GET"),
            ("uri", "/nowhere"),
            ("user_agent", "probe-agent/9"),
            ("status", "404"),
        ])
    );
}

/// The request line these fields produce, `duration_ms` left out of the
/// comparison.
fn line(fields: &[(&str, &str)]) -> BTreeMap<String, String> {
    let mut expected: BTreeMap<String, String> = fields
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    expected.insert("message".into(), "request".into());
    expected
}

fn without_duration(mut event: BTreeMap<String, String>) -> BTreeMap<String, String> {
    event.remove("duration_ms");
    event
}

#[test]
fn a_streamed_response_is_logged_when_its_head_is_sent_not_when_it_ends() {
    let (_, _) = ops::with_logs(|logs| async move {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let upstream = ops::start_upstream(vec![Reply::stalled(rx)]).await;
        let app = router(test_state(
            &upstream.url,
            Arc::new(StaticCredentials::new("t", "a")),
        ));

        // The handler answers as soon as the upstream's response head is in.
        let response = app.clone().oneshot(chat_request(true)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(
            response.headers()["content-type"]
                .to_str()
                .unwrap()
                .starts_with("text/event-stream")
        );

        // The stream stays open: the upstream has sent nothing and the client
        // has read nothing. The wait is long against the bound below so the
        // bound is headroom rather than a race: what is asserted is that the
        // line's time is the time to the response head, and a head served in
        // microseconds must not read as a multi-second stream.
        tokio::time::sleep(Duration::from_secs(2)).await;
        let logged = logs.with_message("request");
        assert_eq!(
            logged.len(),
            1,
            "the request is logged while its stream is still open: {logged:?}"
        );
        let elapsed: u64 = logged[0]["duration_ms"].parse().unwrap();
        assert!(
            elapsed < 500,
            "duration is the time to the response head, not the stream's life: {:?}",
            logged[0]
        );
        assert_eq!(logged[0]["status"], "200");

        // The stream then ends. Nothing more is logged for this request.
        tx.send(Ok(axum::body::Bytes::from_static(b"data: [DONE]\n\n")))
            .await
            .unwrap();
        drop(tx);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert!(String::from_utf8_lossy(&body).contains("data: [DONE]"));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(logs.with_message("request").len(), 1);
    });
}

#[test]
fn metrics_are_served_without_a_key_and_stay_empty_until_quota_is_seen() {
    let (_, _) = ops::with_logs(|_| async {
        let upstream = ops::start_upstream(vec![]).await;
        let backend = router(test_state(
            &upstream.url,
            Arc::new(StaticCredentials::new("t", "a")),
        ));
        let router_mode = router(ops::router_state(&upstream.url));

        // Before any upstream answer has reported quota, the body is empty:
        // not zero-valued series and not metric families, nothing at all.
        for (label, app) in [("backend", &backend), ("router", &router_mode)] {
            assert_eq!(
                metrics(app).await,
                "",
                "{label}: series present before any quota"
            );
        }

        // An upstream answer that carries no quota headers adds nothing.
        let upstream = ops::start_upstream(vec![Reply::sse(codex_sse_fixture())]).await;
        let app = router(test_state(
            &upstream.url,
            Arc::new(StaticCredentials::new("t", "a")),
        ));
        let response = app.clone().oneshot(chat_request(false)).await.unwrap();
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "the chat request is served"
        );
        assert_eq!(
            metrics(&app).await,
            "",
            "after an answer with no quota headers"
        );
    });
}

#[test]
fn quota_on_an_upstream_answer_becomes_gauges_by_account_and_window() {
    let (_, _) = ops::with_logs(|_| async {
        let full = |primary: &str, secondary: &str| {
            Reply::sse(codex_sse_fixture())
                .with_quota("primary", primary, 300, 1_704_069_000)
                .with_quota("secondary", secondary, 10_080, 1_704_669_000)
        };
        let upstream = ops::start_upstream(vec![
            // chat completion, 200
            full("12.5", "73"),
            // Responses request, 200 with a JSON body. The secondary window
            // reports a new used percentage and window length but no reset
            // time, so its reset gauge can only keep the first answer's value
            // if a gauge really holds its last value.
            Reply::json(200, r#"{"object":"response","status":"completed"}"#)
                .with_quota("primary", "20", 300, 1_704_069_000)
                .with_header("x-codex-secondary-used-percent", "80")
                .with_header("x-codex-secondary-window-minutes", "10080"),
            // Responses request the upstream refuses, 429
            Reply::json(429, r#"{"error":"rate limited"}"#).with_quota(
                "primary",
                "99",
                300,
                1_704_069_000,
            ),
        ])
        .await;
        let mut state = test_state(&upstream.url, Arc::new(StaticCredentials::new("t", "a")));
        state.account = Arc::from("acct-a");
        let app = router(state);
        let responses_request = || {
            Request::post("/v1/responses")
                .header("authorization", format!("Bearer {TEST_ADMIN_KEY}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"model": "gpt-5", "input": "hi"}).to_string(),
                ))
                .unwrap()
        };

        // Chat completion: one series per gauge per window.
        let response = app.clone().oneshot(chat_request(false)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let text = metrics(&app).await;
        for series in [
            r#"codex_subscription_used_percent{account="acct-a",window="primary"} 12.5"#,
            r#"codex_subscription_window_seconds{account="acct-a",window="primary"} 18000"#,
            r#"codex_subscription_reset_timestamp_seconds{account="acct-a",window="primary"} 1704069000"#,
            r#"codex_subscription_used_percent{account="acct-a",window="secondary"} 73"#,
            r#"codex_subscription_window_seconds{account="acct-a",window="secondary"} 604800"#,
            r#"codex_subscription_reset_timestamp_seconds{account="acct-a",window="secondary"} 1704669000"#,
        ] {
            assert!(text.contains(series), "missing `{series}` in:\n{text}");
        }
        assert_eq!(samples(&text).len(), 6, "{text}");
        // Each gauge is declared, with its unit, once it has a series.
        for (family, help) in [
            (
                "codex_subscription_used_percent",
                "Fraction (0-100) of the subscription quota window consumed.",
            ),
            (
                "codex_subscription_window_seconds",
                "Rolling subscription quota window duration, in seconds.",
            ),
            (
                "codex_subscription_reset_timestamp_seconds",
                "Absolute Unix timestamp (seconds) at which the quota window resets.",
            ),
        ] {
            assert!(text.contains(&format!("# HELP {family} {help}")), "{text}");
            assert!(text.contains(&format!("# TYPE {family} gauge")), "{text}");
        }

        // A Responses request moves them to the upstream's latest reading.
        let response = app.clone().oneshot(responses_request()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let text = metrics(&app).await;
        assert!(
            text.contains(
                r#"codex_subscription_used_percent{account="acct-a",window="primary"} 20"#
            ) && text.contains(
                r#"codex_subscription_used_percent{account="acct-a",window="secondary"} 80"#
            ),
            "{text}"
        );
        // The secondary window's reset time was not reported again and keeps
        // its last value.
        assert!(
            text.contains(r#"codex_subscription_reset_timestamp_seconds{account="acct-a",window="secondary"} 1704669000"#),
            "{text}"
        );

        // A request the upstream refuses still reports quota, and it is recorded.
        let response = app.clone().oneshot(responses_request()).await.unwrap();
        assert_eq!(response.status().as_u16(), 429);
        let text = metrics(&app).await;
        assert!(
            text.contains(
                r#"codex_subscription_used_percent{account="acct-a",window="primary"} 99"#
            ),
            "{text}"
        );
        assert_eq!(upstream.hits.load(std::sync::atomic::Ordering::SeqCst), 3);
    });
}

#[test]
fn gauges_keep_their_last_value_when_an_answer_reports_no_quota() {
    let (_, _) = ops::with_logs(|_| async {
        let with_quota =
            Reply::sse(codex_sse_fixture()).with_quota("primary", "12.5", 300, 1_704_069_000);
        let upstream = ops::start_upstream(vec![with_quota, Reply::sse(codex_sse_fixture())]).await;
        let mut state = test_state(&upstream.url, Arc::new(StaticCredentials::new("t", "a")));
        state.account = Arc::from("acct-a");
        let app = router(state);

        app.clone().oneshot(chat_request(false)).await.unwrap();
        let before = metrics(&app).await;
        assert_eq!(samples(&before).len(), 3, "{before}");

        app.clone().oneshot(chat_request(false)).await.unwrap();
        let after = metrics(&app).await;
        assert_eq!(
            samples(&after),
            samples(&before),
            "an answer without quota headers leaves every series as it was"
        );
        assert_eq!(upstream.hits.load(std::sync::atomic::Ordering::SeqCst), 2);
    });
}

#[test]
fn a_router_records_no_quota() {
    let (_, _) = ops::with_logs(|_| async {
        let backend = ops::start_upstream(vec![
            Reply::json(200, r#"{"object":"chat.completion"}"#)
                .with_quota("primary", "12.5", 300, 1_704_069_000)
                .with_quota("secondary", "73", 10_080, 1_704_669_000),
            Reply::json(200, r#"{"object":"response","status":"completed"}"#).with_quota(
                "primary",
                "12.5",
                300,
                1_704_069_000,
            ),
        ])
        .await;
        let app = router(ops::router_state(&backend.url));

        let response = app.clone().oneshot(chat_request(false)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let response = app
            .clone()
            .oneshot(
                Request::post("/v1/responses")
                    .header("authorization", format!("Bearer {TEST_ADMIN_KEY}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"model": "gpt-5", "input": "hi"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(backend.hits.load(std::sync::atomic::Ordering::SeqCst), 2);

        assert_no_samples(
            &metrics(&app).await,
            "router after two answers with quota headers",
        );
    });
}

#[test]
fn metrics_carry_the_quota_headers_values_and_no_other_header_value() {
    const COOKIE: &str = "COOKIEVALUE-0123456789";
    const HEADER_TOKEN: &str = "HEADERVALUE-0123456789";

    let (_, _) = ops::with_logs(|_| async {
        let reply = Reply::sse(codex_sse_fixture())
            .with_header("set-cookie", format!("__cf_bm={COOKIE}; HttpOnly"))
            .with_header("authorization", format!("Bearer {HEADER_TOKEN}"))
            .with_header("x-session-id", "SESSIONVALUE-0123456789")
            .with_quota("primary", "12.5", 300, 1_704_069_000);
        let upstream = ops::start_upstream(vec![reply]).await;
        let mut state = test_state(&upstream.url, Arc::new(StaticCredentials::new("t", "a")));
        state.account = Arc::from("acct-a");
        let app = router(state);
        app.clone().oneshot(chat_request(false)).await.unwrap();
        let text = metrics(&app).await;

        let leaked: Vec<&str> = [
            COOKIE,
            HEADER_TOKEN,
            "SESSIONVALUE-0123456789",
            TEST_ADMIN_KEY,
        ]
        .into_iter()
        .filter(|secret| text.contains(secret))
        .collect();
        assert!(
            leaked.is_empty(),
            "values that are not quota reached /metrics: {leaked:?}\n{text}"
        );

        // The search is looking at output that has content: the quota it
        // should carry is there...
        assert!(
            text.contains(
                r#"codex_subscription_used_percent{account="acct-a",window="primary"} 12.5"#
            ),
            "{text}"
        );
        // ...and the same search finds a planted copy.
        let planted = format!("{text}\n{COOKIE}");
        assert!(planted.contains(COOKIE));
    });
}

#[test]
fn a_malformed_quota_value_is_left_out_and_the_request_still_succeeds() {
    let (_, _) = ops::with_logs(|_| async {
        let reply = Reply::sse(codex_sse_fixture())
            .with_header("x-codex-primary-used-percent", "150")
            .with_header("x-codex-primary-window-minutes", "soon");
        let upstream = ops::start_upstream(vec![reply]).await;
        let mut state = test_state(&upstream.url, Arc::new(StaticCredentials::new("t", "a")));
        state.account = Arc::from("acct-a");
        let app = router(state);

        // Control: the upstream was asked and its answer was relayed.
        let response = app.clone().oneshot(chat_request(false)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert!(
            body["choices"].is_array(),
            "a completion reached the client: {body}"
        );

        let text = metrics(&app).await;
        assert_eq!(samples(&text).len(), 1, "{text}");
        assert!(
            text.contains(
                r#"codex_subscription_used_percent{account="acct-a",window="primary"} 100"#
            ),
            "an over-range percentage is published at the top of its range: {text}"
        );
    });
}

#[test]
fn a_window_that_reports_no_used_percentage_records_nothing() {
    let (_, _) = ops::with_logs(|_| async {
        // One window reports a length and a reset time but no used percentage,
        // and the other reports a used percentage. If the first were recorded
        // at all, its series would appear beside the second's.
        let reply = Reply::sse(codex_sse_fixture())
            .with_header("x-codex-secondary-window-minutes", "10080")
            .with_header("x-codex-secondary-reset-at", "1704669000")
            .with_header("x-codex-primary-used-percent", "12.5");
        let upstream = ops::start_upstream(vec![reply]).await;
        let mut state = test_state(&upstream.url, Arc::new(StaticCredentials::new("t", "a")));
        state.account = Arc::from("acct-a");
        let app = router(state);

        // Control: the upstream was asked and its answer was relayed, so a
        // missing series below is about the window, not about the request.
        let response = app.clone().oneshot(chat_request(false)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert!(
            body["choices"].is_array(),
            "a completion reached the client: {body}"
        );

        let text = metrics(&app).await;
        // The window that did report a used percentage is recorded...
        assert_eq!(samples(&text).len(), 1, "{text}");
        assert!(
            text.contains(
                r#"codex_subscription_used_percent{account="acct-a",window="primary"} 12.5"#
            ),
            "{text}"
        );
        // ...and the window with no used percentage records no gauge of any
        // kind: not a used percentage, not a window length, not a reset time.
        assert!(
            !text.contains(r#"window="secondary""#),
            "a window with no used percentage must record nothing: {text}"
        );
    });
}

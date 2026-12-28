//! Lifecycle of the real binary, observed as an operator sees it: what starts,
//! what refuses to start and with which message, what `/health` says, what the
//! log carries, and how the process leaves on a signal.
//!
//! Every child runs with an empty environment plus what the test passes, so a
//! variable left in the shell cannot change the outcome. None of these tests
//! sends a data-plane request in backend mode: that would call the real
//! upstream, whose address the binary does not take from the environment. A
//! data-plane request is made only in router mode, against a loopback backend.
//!
//! The binary's stderr is the proxy's own log (it writes nothing to stdout).

mod support;

#[path = "support/operational.rs"]
mod ops;

use std::time::Duration;

use ops::{Proxy, Reply, json_log_events, json_log_line};
use serde_json::{Value, json};
use support::TEST_ADMIN_KEY;

/// A line of the text log with its terminal color escapes removed. They sit
/// between each field name and its value (`uri<Esc>[3m=<Esc>[0m/health`),
/// whether or not stderr is a terminal.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for c in chars.by_ref() {
                if c == 'm' {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Starts the binary, expects it to exit on its own within 10 s, and returns
/// its exit code with its stderr.
///
/// The port is probed on every tick *while the process is still alive*, so the
/// assertion is that it never listened — not merely that nothing was listening
/// by the time it had already gone. Checking only after the exit could not tell
/// "exited before binding" from "bound, then crashed".
async fn startup_refusal(env: &[(&str, &str)], args: &[&str]) -> (i32, String) {
    let mut proxy = Proxy::start(env, args, None);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let mut listened = false;
    let code = loop {
        if tokio::net::TcpStream::connect(("127.0.0.1", proxy.port))
            .await
            .is_ok()
        {
            listened = true;
            break 0;
        }
        if let Some(code) = proxy.exit_code_within(Duration::from_millis(50)).await {
            break code;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!(
                "a misconfigured proxy kept running; stderr:\n{}",
                proxy.stderr()
            );
        }
    };
    assert!(
        !listened,
        "a process that refused to start began listening on its port"
    );
    // And nothing is left listening once it is gone.
    let refused = tokio::net::TcpStream::connect(("127.0.0.1", proxy.port))
        .await
        .is_err();
    assert!(refused, "a process that refused to start must not listen");
    (code, proxy.stderr())
}

async fn run_to_exit(env: &[(&str, &str)], args: &[&str]) -> (i32, String) {
    let mut proxy = Proxy::start(env, args, None);
    proxy.wait_ready().await;
    proxy.signal("TERM");
    let (code, stderr) = proxy.wait_exit().await;
    (code.expect("exit code"), stderr)
}

async fn get_health(proxy: &Proxy) -> (u16, Value) {
    let response = proxy.get("/health").send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json::<Value>().await.unwrap())
}

#[tokio::test]
async fn a_process_started_with_nothing_set_serves_and_exits_cleanly_on_sigterm() {
    let mut proxy = Proxy::start(&[], &[], None);
    proxy.wait_ready().await;

    // No key was configured and none is sent: /health and /metrics are open.
    let (status, body) = get_health(&proxy).await;
    assert_eq!(status, 200);
    assert_eq!(body, json!({"status": "ok"}));

    let metrics = proxy.get("/metrics").send().await.unwrap();
    assert_eq!(metrics.status().as_u16(), 200);
    assert_eq!(
        metrics.headers().get("content-type").unwrap(),
        "text/plain; version=0.0.4"
    );
    // Until an upstream answer has reported quota, the body is empty: not
    // zero-valued series, no metric families at all.
    let text = metrics.text().await.unwrap();
    assert!(
        text.is_empty(),
        "an unobserved registry renders nothing: {text:?}"
    );

    let port = proxy.port;
    proxy.signal("TERM");
    let (code, stderr) = proxy.wait_exit().await;
    assert_eq!(
        code,
        Some(0),
        "exit status after SIGTERM; stderr:\n{stderr}"
    );
    assert!(stderr.contains("shutdown signal received"), "{stderr}");
    // The startup line names the port it listens on.
    assert!(plain(&stderr).contains(&format!("port={port}")), "{stderr}");
}

#[tokio::test]
async fn the_port_flag_beats_the_port_variable_and_sigint_exits_cleanly() {
    let variable_port = ops::free_port();
    let flag_port = ops::free_port();
    assert_ne!(variable_port, flag_port, "the two ports must differ");
    let variable_port_text = variable_port.to_string();
    let flag_port_text = flag_port.to_string();

    let mut proxy = Proxy::start(
        &[("PORT", variable_port_text.as_str())],
        &["--port", flag_port_text.as_str()],
        Some(flag_port),
    );
    proxy.wait_ready().await;

    // Control: the port the variable named has nothing on it.
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", variable_port))
            .await
            .is_err(),
        "the proxy must listen on the flag's port, not the variable's"
    );

    proxy.signal("INT");
    let (code, stderr) = proxy.wait_exit().await;
    assert_eq!(code, Some(0), "exit status after SIGINT; stderr:\n{stderr}");
    assert!(stderr.contains("shutdown signal received"), "{stderr}");
}

#[tokio::test]
async fn a_signalled_process_finishes_the_request_in_flight_before_it_exits() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut proxy = Proxy::start(&[], &[], None);
    proxy.wait_ready().await;

    // A client has sent the head of a request and stopped one line short of
    // its end: the request is in flight and cannot be answered yet.
    let mut client = tokio::net::TcpStream::connect(("127.0.0.1", proxy.port))
        .await
        .unwrap();
    client
        .write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n")
        .await
        .unwrap();
    // Wait long enough that the partial request has certainly been read and
    // parked before the signal: the assertion below is that the process waits
    // for it, and a signal arriving before hyper has read the head would test
    // something else. This is headroom, not a measurement.
    tokio::time::sleep(Duration::from_secs(2)).await;

    proxy.signal("TERM");

    // Control: a second later the process is still running, because the
    // request has not finished. Left alone, it exits at once (the SIGTERM test
    // above waits for nothing).
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(
        proxy.alive(),
        "the process must wait for the request in flight"
    );

    // The client finishes the request and is answered.
    client.write_all(b"\r\n").await.unwrap();
    let mut answer = String::new();
    let read = tokio::time::timeout(Duration::from_secs(10), client.read_to_string(&mut answer))
        .await
        .expect("the in-flight request is answered after SIGTERM")
        .unwrap();
    assert!(read > 0);
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.contains(r#"{"status":"ok"}"#), "{answer}");
    drop(client);

    let (code, stderr) = proxy.wait_exit().await;
    assert_eq!(code, Some(0), "exit status; stderr:\n{stderr}");
}

#[tokio::test]
async fn health_reports_a_live_process_even_when_it_cannot_serve() {
    // A router whose only backend answers 500, and no affinity store.
    let backend = ops::start_upstream(vec![
        Reply::json(500, r#"{"error":"down"}"#),
        Reply::json(500, r#"{"error":"down"}"#),
    ])
    .await;
    let accounts = format!("acct={}", backend.url);
    let mut proxy = Proxy::start(
        &[
            ("CODEX_PROXY_MODE", "router"),
            ("CODEX_PROXY_ACCOUNTS", accounts.as_str()),
            ("ADMIN_API_KEY", TEST_ADMIN_KEY),
        ],
        &[],
        None,
    );
    proxy.wait_ready().await;

    let (status, body) = get_health(&proxy).await;
    assert_eq!((status, body.clone()), (200, json!({"status": "ok"})));

    // The proxy cannot serve this request...
    let served = proxy
        .post("/v1/chat/completions")
        .header("authorization", format!("Bearer {TEST_ADMIN_KEY}"))
        .json(&json!({"model": "gpt-5", "messages": [{"role": "user", "content": "hi"}]}))
        .send()
        .await
        .unwrap();
    assert!(
        !served.status().is_success(),
        "the backend is failing, so the request is not served: {}",
        served.status()
    );

    // ...and /health still says the process is alive.
    let (status, body) = get_health(&proxy).await;
    assert_eq!((status, body.clone()), (200, json!({"status": "ok"})));

    let (code, stderr) = {
        proxy.signal("TERM");
        proxy.wait_exit().await
    };
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stderr.contains("routing statelessly"), "{stderr}");
}

#[tokio::test]
async fn a_misconfigured_process_refuses_to_start() {
    // Router mode with no account to route to.
    let (code, stderr) = startup_refusal(&[("CODEX_PROXY_MODE", "router")], &[]).await;
    assert_ne!(code, 0);
    assert!(stderr.contains("must list at least one"), "{stderr}");

    // Router mode with an account that is not `slug=url`.
    let (code, stderr) = startup_refusal(
        &[
            ("CODEX_PROXY_MODE", "router"),
            ("CODEX_PROXY_ACCOUNTS", "acct-without-url"),
        ],
        &[],
    )
    .await;
    assert_ne!(code, 0);
    assert!(stderr.contains("invalid account entry"), "{stderr}");

    // The filesystem store with a relative path: a rotated token must never
    // land under the working directory.
    let (code, stderr) = startup_refusal(
        &[],
        &[
            "--mode",
            "backend",
            "--creds-store",
            "fs",
            "--creds-path",
            "auth.json",
        ],
    )
    .await;
    assert_eq!(code, 1);
    assert!(
        stderr.contains("--creds-path must be an absolute path"),
        "{stderr}"
    );

    // The filesystem store with no path and nowhere to default it to.
    let (code, stderr) = startup_refusal(&[("CODEX_PROXY_CREDS_STORE", "fs")], &[]).await;
    assert_eq!(code, 1);
    assert!(
        stderr.contains("--creds-path is required when neither XDG_CONFIG_HOME nor HOME is set"),
        "{stderr}"
    );

    // A value the command line refuses, arriving through the environment.
    let (code, stderr) = startup_refusal(&[("CODEX_PROXY_KEEPALIVE_SECS", "0")], &[]).await;
    assert_eq!(code, 2);
    assert!(
        stderr.contains("invalid value '0' for '--keepalive"),
        "{stderr}"
    );
}

#[tokio::test]
async fn the_filesystem_store_logs_the_path_it_resolves_and_starts_without_a_file() {
    let tmp = tempfile::tempdir().unwrap();
    let xdg = tmp.path().join("xdg");
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&xdg).unwrap();
    std::fs::create_dir_all(&home).unwrap();

    async fn logged_path(env: &[(&str, &str)]) -> (String, String) {
        let env = std::iter::once(("ENV", "production"))
            .chain(env.iter().copied())
            .chain(std::iter::once(("CODEX_PROXY_CREDS_STORE", "fs")))
            .collect::<Vec<_>>();
        let (code, stderr) = run_to_exit(&env, &[]).await;
        assert_eq!(code, 0, "{stderr}");
        let paths: Vec<String> = json_log_events(&stderr)
            .iter()
            .filter(|(message, _)| message == "using filesystem credential store")
            .filter_map(|(_, event)| event["fields"]["path"].as_str().map(str::to_string))
            .collect();
        assert_eq!(paths.len(), 1, "one path line; stderr:\n{stderr}");
        // The file does not exist: that is a warning, not a refusal.
        assert!(
            json_log_events(&stderr)
                .iter()
                .any(|(message, _)| message == "could not load credentials at startup"),
            "{stderr}"
        );
        (paths[0].clone(), stderr)
    }

    // XDG_CONFIG_HOME wins.
    let xdg_text = xdg.to_str().unwrap().to_string();
    let (path, _) = logged_path(&[("XDG_CONFIG_HOME", xdg_text.as_str())]).await;
    assert_eq!(
        path,
        xdg.join("codex-proxy").join("auth.json").to_str().unwrap()
    );

    // HOME/.config is the fallback.
    let home_text = home.to_str().unwrap().to_string();
    let (path, _) = logged_path(&[("HOME", home_text.as_str())]).await;
    assert_eq!(
        path,
        home.join(".config")
            .join("codex-proxy")
            .join("auth.json")
            .to_str()
            .unwrap()
    );

    // A relative XDG_CONFIG_HOME is ignored, per the XDG base-directory spec.
    let (path, _) = logged_path(&[
        ("XDG_CONFIG_HOME", "relative"),
        ("HOME", home_text.as_str()),
    ])
    .await;
    assert_eq!(
        path,
        home.join(".config")
            .join("codex-proxy")
            .join("auth.json")
            .to_str()
            .unwrap()
    );
}

#[tokio::test]
async fn the_log_is_text_for_development_environments_and_json_for_any_other() {
    /// Runs one process, makes one request, and returns its stderr.
    async fn stderr_with_env_variable(env: Option<&str>) -> String {
        let env: Vec<(&str, &str)> = env.map(|value| ("ENV", value)).into_iter().collect();
        let mut proxy = Proxy::start(&env, &[], None);
        proxy.wait_ready().await;
        get_health(&proxy).await;
        proxy.signal("TERM");
        proxy.wait_exit().await.1
    }

    fn assert_text(stderr: &str, label: &str) {
        let lines: Vec<String> = stderr
            .lines()
            .filter(|line| !line.is_empty())
            .map(plain)
            .collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        assert!(!lines.is_empty(), "{label}: no log output");
        for line in &lines {
            assert!(
                json_log_line(line).is_none(),
                "{label}: a line is JSON: {line}"
            );
        }
        let request = lines
            .iter()
            .find(|line| line.contains("request") && line.contains("uri=/health"))
            .unwrap_or_else(|| panic!("{label}: no request line; stderr:\n{stderr}"));
        for field in ["method=GET", "status=200", "duration_ms=", "user_agent="] {
            assert!(
                request.contains(field),
                "{label}: `{field}` missing from: {request}"
            );
        }
    }

    fn assert_json(stderr: &str, label: &str) {
        let lines: Vec<&str> = stderr.lines().filter(|line| !line.is_empty()).collect();
        assert!(!lines.is_empty(), "{label}: no log output");
        for line in &lines {
            assert!(
                json_log_line(line).is_some(),
                "{label}: a line is not JSON: {line}"
            );
        }
        let events = json_log_events(stderr);
        let (_, request) = events
            .iter()
            .find(|(message, _)| message == "request")
            .unwrap_or_else(|| panic!("{label}: no request event; stderr:\n{stderr}"));
        let fields = &request["fields"];
        assert_eq!(fields["method"], "GET", "{label}");
        assert_eq!(fields["uri"], "/health", "{label}");
        assert_eq!(fields["status"], 200, "{label}");
        assert!(fields["duration_ms"].is_u64(), "{label}: {fields}");
        assert!(fields["user_agent"].is_string(), "{label}: {fields}");
        assert!(request["level"].is_string(), "{label}: {request}");
    }

    // Text: the variable unset, empty, `dev` or `development`.
    assert_text(&stderr_with_env_variable(None).await, "ENV unset");
    assert_text(&stderr_with_env_variable(Some("")).await, "ENV empty");
    assert_text(&stderr_with_env_variable(Some("dev")).await, "ENV dev");
    assert_text(
        &stderr_with_env_variable(Some("development")).await,
        "ENV development",
    );

    // JSON: anything else. The README says "anything else is pretty console
    // output"; the code does not do that for these three.
    assert_json(
        &stderr_with_env_variable(Some("production")).await,
        "ENV production",
    );
    assert_json(
        &stderr_with_env_variable(Some("staging")).await,
        "ENV staging",
    );
    assert_json(&stderr_with_env_variable(Some("test")).await, "ENV test");
}

#[tokio::test]
async fn the_log_level_follows_rust_log_and_defaults_to_info() {
    /// Runs one process, makes one request, and returns its stderr.
    async fn stderr_with_rust_log(filter: Option<&str>) -> String {
        let env: Vec<(&str, &str)> = filter
            .map(|value| ("RUST_LOG", value))
            .into_iter()
            .collect();
        let mut proxy = Proxy::start(&env, &[], None);
        proxy.wait_ready().await;
        get_health(&proxy).await;
        proxy.signal("TERM");
        proxy.wait_exit().await.1
    }

    // Unset, the filter is `info`: the request is logged at info.
    let stderr = plain(&stderr_with_rust_log(None).await);
    assert!(stderr.contains("uri=/health"), "{stderr}");

    // An explicit info filter logs it as well.
    let stderr = plain(&stderr_with_rust_log(Some("info")).await);
    assert!(stderr.contains("uri=/health"), "{stderr}");

    // Above info, the request line and the shutdown line are both gone; the
    // process still serves and still exits.
    for filter in ["error", "off"] {
        let stderr = plain(&stderr_with_rust_log(Some(filter)).await);
        assert!(
            !stderr.contains("uri=/health"),
            "RUST_LOG={filter}: {stderr}"
        );
        assert!(
            !stderr.contains("shutdown signal received"),
            "RUST_LOG={filter}: {stderr}"
        );
        assert!(!stderr.contains("panicked"), "RUST_LOG={filter}: {stderr}");
    }

    // A filter that names no level the log knows does not parse, and the
    // default applies.
    let stderr = plain(&stderr_with_rust_log(Some("foo=bogus")).await);
    assert!(stderr.contains("uri=/health"), "{stderr}");

    // A filter for one target lets that target's lines through and no
    // others. The proxy's own target is `codex_proxy`; the request line and
    // the startup line are both logged under it.
    let stderr = plain(&stderr_with_rust_log(Some("codex_proxy=info")).await);
    assert!(stderr.contains("uri=/health"), "{stderr}");
    assert!(stderr.contains("starting codex-proxy"), "{stderr}");

    // A filter that names only some other target leaves nothing to log: the
    // process still serves and still exits.
    let stderr = plain(&stderr_with_rust_log(Some("nonexistent=info")).await);
    assert!(stderr.trim().is_empty(), "{stderr}");
}

#[tokio::test]
async fn the_startup_log_says_whether_credentials_are_set_and_never_what_they_are() {
    const TOKEN: &str = "TOKENVALUE-0123456789-abcdef";
    const ACCOUNT: &str = "ACCOUNTVALUE-9876543210-abcdef";

    /// The secrets that occur anywhere in `text`.
    fn leaked(text: &str, secrets: &[&'static str]) -> Vec<&'static str> {
        secrets
            .iter()
            .filter(|secret| text.contains(**secret))
            .copied()
            .collect()
    }

    let mut proxy = Proxy::start(
        &[
            ("ENV", "production"),
            ("ANTHROPIC_API_KEY", TOKEN),
            ("CLAUDE_USER_ID", ACCOUNT),
        ],
        &[],
        None,
    );
    proxy.wait_ready().await;
    proxy.signal("TERM");
    let (code, stderr) = proxy.wait_exit().await;
    assert_eq!(code, Some(0), "{stderr}");

    let loaded: Vec<Value> = json_log_events(&stderr)
        .into_iter()
        .filter(|(message, _)| message == "credentials loaded")
        .map(|(_, event)| event)
        .collect();
    assert_eq!(
        loaded.len(),
        1,
        "one `credentials loaded` event; stderr:\n{stderr}"
    );
    assert_eq!(loaded[0]["fields"]["token_set"], true, "{}", loaded[0]);
    assert_eq!(loaded[0]["fields"]["account_id_set"], true, "{}", loaded[0]);

    assert!(
        leaked(&stderr, &[TOKEN, ACCOUNT]).is_empty(),
        "a credential value reached the log; stderr:\n{stderr}"
    );
    // Control for the search above: the same search finds a planted copy.
    let planted = format!("{stderr}\n{TOKEN}");
    assert_eq!(leaked(&planted, &[TOKEN, ACCOUNT]), vec![TOKEN]);

    // With no credential configured, the two flags read false and the
    // process starts all the same.
    let stderr = run_to_exit(&[("ENV", "production")], &[]).await.1;
    let loaded: Vec<Value> = json_log_events(&stderr)
        .into_iter()
        .filter(|(message, _)| message == "credentials loaded")
        .map(|(_, event)| event)
        .collect();
    assert_eq!(loaded.len(), 1, "stderr:\n{stderr}");
    assert_eq!(loaded[0]["fields"]["token_set"], false, "{}", loaded[0]);
    assert_eq!(
        loaded[0]["fields"]["account_id_set"], false,
        "{}",
        loaded[0]
    );
}

#[tokio::test]
async fn a_router_without_a_usable_affinity_store_starts_and_routes_statelessly() {
    let backend = ops::start_upstream(vec![]).await;
    let accounts = format!("acct={}", backend.url);

    // No affinity store configured at all.
    let env = [
        ("ENV", "production"),
        ("CODEX_PROXY_MODE", "router"),
        ("CODEX_PROXY_ACCOUNTS", accounts.as_str()),
    ];
    let (code, stderr) = run_to_exit(&env, &[]).await;
    assert_eq!(code, 0, "{stderr}");
    assert!(
        json_log_events(&stderr)
            .iter()
            .any(|(message, _)| message
                == "router mode: no CODEX_PROXY_REDIS_URL; routing statelessly"),
        "{stderr}"
    );

    // An affinity store address that is not a URL: refused as a store, and
    // the router goes on without one.
    let env = [
        ("ENV", "production"),
        ("CODEX_PROXY_MODE", "router"),
        ("CODEX_PROXY_ACCOUNTS", accounts.as_str()),
        ("CODEX_PROXY_REDIS_URL", "not a url"),
    ];
    let mut proxy = Proxy::start(&env, &[], None);
    proxy.wait_ready().await;
    proxy.signal("TERM");
    let (code, stderr) = proxy.wait_exit().await;
    assert_eq!(code, Some(0), "{stderr}");
    assert!(
        json_log_events(&stderr).iter().any(|(message, _)| message
            == "router mode: affinity store unavailable; routing statelessly"),
        "{stderr}"
    );
}

/// An observation for the register, cited by no scenario. The router is given
/// the address of an affinity store nothing listens on, and does not begin
/// serving while the store's retry schedule runs out.
///
/// What this test can show is the start of that blind period: it asserts the
/// process is alive and not listening five seconds in. The end of it is
/// measured, not asserted, because asserting it would hold the suite for
/// eight minutes: run by hand against a closed port on 2026-12-28, the process
/// logged `router mode: affinity store unavailable; routing statelessly` and
/// began listening **473.5 s** after it started. The retry schedule is the
/// redis crate's own — `ConnectionManager::new` retries six times with a 100x
/// factor and a 60 s cap, so the sleeps alone account for the wait. The
/// stateless fallback ADR 007 describes *is* reached; it is reached late.
#[tokio::test]
async fn a_router_with_an_unreachable_affinity_store_does_not_serve_for_minutes() {
    let backend = ops::start_upstream(vec![]).await;
    let accounts = format!("acct={}", backend.url);
    let closed = ops::free_port().to_string();
    let redis_url = format!("redis://127.0.0.1:{closed}");
    let env = [
        ("ENV", "production"),
        ("CODEX_PROXY_MODE", "router"),
        ("CODEX_PROXY_ACCOUNTS", accounts.as_str()),
        ("CODEX_PROXY_REDIS_URL", redis_url.as_str()),
    ];
    let mut proxy = Proxy::start(&env, &[], None);

    // Five seconds on, it has neither exited nor begun to listen. (The same
    // router with no store, or an unparseable one, is serving in well under a
    // second.) The blind period measured 473.5 s; five seconds is well inside
    // it, so this asserts the start of the wait, not its length.
    assert_eq!(
        proxy.exit_code_within(Duration::from_secs(5)).await,
        None,
        "the process exited; stderr:\n{}",
        proxy.stderr()
    );
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", proxy.port))
            .await
            .is_err(),
        "the router is listening"
    );
    // The stateless fallback has not been logged yet: the code that logs it is
    // still behind the retry schedule.
    assert!(
        !proxy.stderr().contains("affinity store"),
        "{}",
        proxy.stderr()
    );
    assert!(
        proxy.stderr().contains("account pool loaded"),
        "{}",
        proxy.stderr()
    );
    // Dropped: the test's own child is killed by its handle.
}

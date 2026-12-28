#![allow(dead_code)]

//! Helpers for the operational characterization tests (`config_surface.rs`,
//! `lifecycle.rs`, `trace_export.rs`, `observability.rs`). Infrastructure, not a
//! product contract. Included with `#[path = "support/operational.rs"]` so that
//! `tests/support/mod.rs` stays untouched while other packages recover around
//! it.
//!
//! - [`Reply`] / [`start_upstream`]: a loopback upstream that can attach
//!   arbitrary response headers (the quota family, cookies).
//! - [`LogCapture`] / [`with_logs`]: captures, on the calling thread, every
//!   `tracing` event with exactly the fields the event carries.
//! - [`Collector`]: a loopback OTLP/HTTP collector; [`decode_trace_export`]
//!   reads the protobuf it receives without a protobuf dependency.
//! - [`Proxy`]: the real `codex-proxy` binary as a child process with a clean
//!   environment, so startup, signals and stderr are observed as an operator
//!   would.

use std::collections::BTreeMap;
use std::future::Future;
use std::net::SocketAddr;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::response::Response;
use axum::routing::any;
use codex_proxy_rs::config::ProxyMode;
use codex_proxy_rs::credentials::EnvCredentials;
use codex_proxy_rs::relay::RelayConfig;
use codex_proxy_rs::router::AccountPool;
use codex_proxy_rs::server::AppState;
use codex_proxy_rs::upstream::{DEFAULT_CODEX_CLI_VERSION, build_upstream_client};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

// ---- loopback upstream ------------------------------------------------------

/// One scripted upstream reply.
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Body,
}

impl Reply {
    fn new(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Body::empty(),
        }
    }

    /// 200 `text/event-stream` with a canned body.
    pub fn sse(body: impl Into<String>) -> Self {
        Self::new(200)
            .with_header("content-type", "text/event-stream")
            .with_body(body.into())
    }

    /// `status` with a JSON body.
    pub fn json(status: u16, body: impl Into<String>) -> Self {
        Self::new(status)
            .with_header("content-type", "application/json")
            .with_body(body.into())
    }

    /// 200 `text/event-stream` fed from a channel the test holds open.
    pub fn stalled(rx: mpsc::Receiver<Result<Bytes, std::io::Error>>) -> Self {
        let mut reply = Self::new(200).with_header("content-type", "text/event-stream");
        reply.body = Body::from_stream(ReceiverStream::new(rx));
        reply
    }

    pub fn with_header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }

    fn with_body(mut self, body: String) -> Self {
        self.body = Body::from(body);
        self
    }

    /// The three quota headers of one window, as the upstream reports them.
    pub fn with_quota(self, window: &str, used_percent: &str, minutes: i64, reset_at: i64) -> Self {
        self.with_header(
            quota_header_name(window, "used-percent"),
            used_percent.to_string(),
        )
        .with_header(
            quota_header_name(window, "window-minutes"),
            minutes.to_string(),
        )
        .with_header(quota_header_name(window, "reset-at"), reset_at.to_string())
    }
}

fn quota_header_name(window: &str, field: &str) -> &'static str {
    match (window, field) {
        ("primary", "used-percent") => "x-codex-primary-used-percent",
        ("primary", "window-minutes") => "x-codex-primary-window-minutes",
        ("primary", "reset-at") => "x-codex-primary-reset-at",
        ("secondary", "used-percent") => "x-codex-secondary-used-percent",
        ("secondary", "window-minutes") => "x-codex-secondary-window-minutes",
        ("secondary", "reset-at") => "x-codex-secondary-reset-at",
        _ => unreachable!("test helper called with an unknown quota header"),
    }
}

pub struct ScriptedUpstream {
    pub url: String,
    pub hits: Arc<AtomicUsize>,
}

/// A loopback upstream whose nth request (0-based) is answered by `replies[n]`;
/// requests beyond the script get 500.
pub async fn start_upstream(replies: Vec<Reply>) -> ScriptedUpstream {
    let hits = Arc::new(AtomicUsize::new(0));
    let replies = Arc::new(tokio::sync::Mutex::new(
        replies.into_iter().map(Some).collect::<Vec<_>>(),
    ));
    let hits_in_handler = hits.clone();

    let app = Router::new().fallback(any(move |_req: axum::extract::Request| {
        let hits = hits_in_handler.clone();
        let replies = replies.clone();
        async move {
            let n = hits.fetch_add(1, Ordering::SeqCst);
            let reply = replies.lock().await.get_mut(n).and_then(Option::take);
            match reply {
                Some(reply) => {
                    let mut builder = Response::builder().status(reply.status);
                    for (name, value) in &reply.headers {
                        builder = builder.header(*name, value);
                    }
                    builder.body(reply.body).unwrap()
                }
                None => Response::builder()
                    .status(500)
                    .body(Body::from("script exhausted"))
                    .unwrap(),
            }
        }
    }));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    ScriptedUpstream {
        url: format!("http://{addr}"),
        hits,
    }
}

/// A router whose one backend account is the loopback upstream at `backend`.
pub fn router_state(backend: &str) -> AppState {
    AppState {
        mode: ProxyMode::Router,
        creds: Arc::new(EnvCredentials::new(String::new(), String::new())),
        http: build_upstream_client(),
        relay: RelayConfig {
            keepalive_interval: Duration::from_millis(50),
        },
        upstream_url: backend.into(),
        codex_cli_version: DEFAULT_CODEX_CLI_VERSION.into(),
        admin_api_key: Some(crate::support::TEST_ADMIN_KEY.into()),
        accounts: Some(Arc::new(
            AccountPool::parse(&format!("acct={backend}")).unwrap(),
        )),
        affinity: None,
        metrics: Arc::new(codex_proxy_rs::metrics::Metrics::new()),
        account: Arc::from("router-host"),
    }
}

// ---- log capture ------------------------------------------------------------

/// Every `tracing` event emitted on the thread running inside [`with_logs`],
/// as the event's own fields (name → rendered value). Nothing is added, so
/// the set of keys is exactly what the event carries.
#[derive(Clone, Default)]
pub struct LogCapture(Arc<Mutex<Vec<BTreeMap<String, String>>>>);

struct EventVisitor<'a>(&'a mut BTreeMap<String, String>);

impl tracing::field::Visit for EventVisitor<'_> {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        // `%x` renders through Debug of a Display wrapper; plain values show
        // their Debug form (`200`, `true`).
        self.0
            .insert(field.name().to_string(), format!("{value:?}"));
    }
}

impl<S> tracing_subscriber::Layer<S> for LogCapture
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
{
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut fields = BTreeMap::new();
        event.record(&mut EventVisitor(&mut fields));
        self.0.lock().unwrap().push(fields);
    }
}

impl LogCapture {
    pub fn take(&self) -> Vec<BTreeMap<String, String>> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }

    /// The events captured so far whose `message` field is `message`.
    pub fn with_message(&self, message: &str) -> Vec<BTreeMap<String, String>> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event.get("message").map(String::as_str) == Some(message))
            .cloned()
            .collect()
    }
}

/// Calls `f` with a capture and runs the future it returns to completion on a
/// current-thread runtime whose thread has a capturing subscriber as its
/// default. Nothing global is installed: the proxy's own `init_tracing` is
/// never called here. Returns the future's output and the capture, so a test
/// can read what was logged at a point inside its own future.
pub fn with_logs<T, F, Fut>(f: F) -> (T, LogCapture)
where
    F: FnOnce(LogCapture) -> Fut,
    Fut: Future<Output = T>,
{
    use tracing_subscriber::layer::SubscriberExt;
    let capture = LogCapture::default();
    let subscriber = tracing_subscriber::registry().with(capture.clone());
    let output = tracing::subscriber::with_default(subscriber, || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(f(capture.clone()))
    });
    (output, capture)
}

// ---- loopback OTLP collector ------------------------------------------------

/// One POST the collector received.
#[derive(Debug, Clone)]
pub struct Export {
    pub path: String,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

#[derive(Clone, Default)]
pub struct Collector {
    pub url: String,
    pub exports: Arc<Mutex<Vec<Export>>>,
}

impl Collector {
    pub fn received(&self) -> Vec<Export> {
        self.exports.lock().unwrap().clone()
    }
}

/// An OTLP/HTTP collector listening on `addr`. `None` when the address cannot
/// be bound (another process already holds it).
pub async fn start_collector_on(addr: SocketAddr) -> Option<Collector> {
    let exports = Arc::new(Mutex::new(Vec::new()));
    let exports_in_handler = exports.clone();
    let app = Router::new().fallback(any(move |req: axum::extract::Request| {
        let exports = exports_in_handler.clone();
        async move {
            let path = req.uri().path().to_string();
            let content_type = req
                .headers()
                .get("content-type")
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            let body = axum::body::to_bytes(req.into_body(), 16 << 20)
                .await
                .unwrap_or_default();
            exports.lock().unwrap().push(Export {
                path,
                content_type,
                body: body.to_vec(),
            });
            Response::builder().status(200).body(Body::empty()).unwrap()
        }
    }));
    let listener = tokio::net::TcpListener::bind(addr).await.ok()?;
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    Some(Collector { url, exports })
}

pub async fn start_collector() -> Collector {
    start_collector_on("127.0.0.1:0".parse().unwrap())
        .await
        .expect("loopback collector binds an ephemeral port")
}

// ---- protobuf, enough to read an OTLP export --------------------------------

#[derive(Debug, Clone)]
pub enum PbValue {
    Varint(u64),
    Fixed64(u64),
    Bytes(Vec<u8>),
    Fixed32(u32),
}

/// A decoded protobuf message: its (field number, value) pairs in wire order.
#[derive(Debug, Clone, Default)]
pub struct PbMessage(pub Vec<(u32, PbValue)>);

fn read_varint(buf: &[u8]) -> Option<(u64, usize)> {
    let mut value = 0u64;
    for (i, byte) in buf.iter().take(10).enumerate() {
        value |= u64::from(byte & 0x7f) << (7 * i);
        if byte & 0x80 == 0 {
            return Some((value, i + 1));
        }
    }
    None
}

impl PbMessage {
    pub fn parse(buf: &[u8]) -> Self {
        let mut fields = Vec::new();
        let mut i = 0;
        while i < buf.len() {
            let Some((key, n)) = read_varint(&buf[i..]) else {
                break;
            };
            i += n;
            let value = match (key & 7) as u8 {
                0 => {
                    let Some((v, n)) = read_varint(&buf[i..]) else {
                        break;
                    };
                    i += n;
                    PbValue::Varint(v)
                }
                1 => {
                    let Some(chunk) = buf.get(i..i + 8) else {
                        break;
                    };
                    i += 8;
                    PbValue::Fixed64(u64::from_le_bytes(chunk.try_into().unwrap()))
                }
                2 => {
                    let Some((len, n)) = read_varint(&buf[i..]) else {
                        break;
                    };
                    i += n;
                    let Some(chunk) = buf.get(i..i + len as usize) else {
                        break;
                    };
                    i += len as usize;
                    PbValue::Bytes(chunk.to_vec())
                }
                5 => {
                    let Some(chunk) = buf.get(i..i + 4) else {
                        break;
                    };
                    i += 4;
                    PbValue::Fixed32(u32::from_le_bytes(chunk.try_into().unwrap()))
                }
                _ => break,
            };
            fields.push(((key >> 3) as u32, value));
        }
        Self(fields)
    }

    fn first(&self, field: u32) -> Option<&PbValue> {
        self.0.iter().find(|(n, _)| *n == field).map(|(_, v)| v)
    }

    pub fn varint(&self, field: u32) -> Option<u64> {
        match self.first(field)? {
            PbValue::Varint(v) => Some(*v),
            _ => None,
        }
    }

    pub fn bytes(&self, field: u32) -> Option<&[u8]> {
        match self.first(field)? {
            PbValue::Bytes(b) => Some(b),
            _ => None,
        }
    }

    pub fn string(&self, field: u32) -> Option<String> {
        self.bytes(field)
            .and_then(|b| std::str::from_utf8(b).ok())
            .map(str::to_string)
    }

    /// Every length-delimited value of `field`, each decoded as a message.
    pub fn messages(&self, field: u32) -> Vec<PbMessage> {
        self.0
            .iter()
            .filter(|(n, _)| *n == field)
            .filter_map(|(_, v)| match v {
                PbValue::Bytes(b) => Some(PbMessage::parse(b)),
                _ => None,
            })
            .collect()
    }
}

fn attributes(message: &PbMessage, field: u32) -> BTreeMap<String, String> {
    message
        .messages(field)
        .into_iter()
        .filter_map(|kv| {
            let key = kv.string(1)?;
            let value = match kv.messages(2).first()? {
                any if any.bytes(1).is_some() => any.string(1)?,
                any if any.varint(3).is_some() => any.varint(3)?.to_string(),
                any if any.varint(2).is_some() => {
                    format!("{}", any.varint(2)? != 0)
                }
                any if any.first(4).is_some() => match any.first(4)? {
                    PbValue::Fixed64(bits) => format!("{}", f64::from_bits(*bits)),
                    _ => return None,
                },
                _ => return None,
            };
            Some((key, value))
        })
        .collect()
}

/// One span of an export.
#[derive(Debug, Clone)]
pub struct ExportedSpan {
    pub trace_id: String,
    pub span_id: String,
    pub parent_span_id: String,
    pub name: String,
    pub kind: u64,
    pub start_unix_nano: u64,
    pub end_unix_nano: u64,
    pub attributes: BTreeMap<String, String>,
}

#[derive(Debug, Default)]
pub struct TraceExport {
    pub resource: BTreeMap<String, String>,
    pub spans: Vec<ExportedSpan>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Reads an `ExportTraceServiceRequest`: one result per `ResourceSpans`.
pub fn decode_trace_export(body: &[u8]) -> Vec<TraceExport> {
    PbMessage::parse(body)
        .messages(1)
        .into_iter()
        .map(|resource_spans| {
            let resource_message = resource_spans.messages(1);
            let resource = resource_message.first();
            let spans = resource_spans
                .messages(2)
                .into_iter()
                .flat_map(|scope_spans| scope_spans.messages(2))
                .map(|span| ExportedSpan {
                    trace_id: span.bytes(1).map(hex).unwrap_or_default(),
                    span_id: span.bytes(2).map(hex).unwrap_or_default(),
                    parent_span_id: span.bytes(4).map(hex).unwrap_or_default(),
                    name: span.string(5).unwrap_or_default(),
                    kind: span.varint(6).unwrap_or(0),
                    start_unix_nano: span.varint(7).unwrap_or(0),
                    end_unix_nano: span.varint(8).unwrap_or(0),
                    attributes: attributes(&span, 9),
                })
                .collect();
            TraceExport {
                resource: resource.map(|r| attributes(r, 1)).unwrap_or_default(),
                spans,
            }
        })
        .collect()
}

/// Every span in every export a collector received, in arrival order.
pub fn exported_spans(collector: &Collector) -> Vec<ExportedSpan> {
    collector
        .received()
        .iter()
        .flat_map(|export| decode_trace_export(&export.body))
        .flat_map(|batch| batch.spans)
        .collect()
}

// ---- the real binary as a child process -------------------------------------

pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A running `codex-proxy`, started with an empty environment plus what the
/// test passes. Dropped children are killed, so a failing test leaves none.
pub struct Proxy {
    child: Child,
    stderr: Arc<Mutex<String>>,
    pub port: u16,
    client: reqwest::Client,
}

impl Proxy {
    /// Starts the binary on `port` (an ephemeral one when `None`), with
    /// `PORT` unset from the environment's point of view unless the test
    /// passes it in `env`.
    pub fn start(env: &[(&str, &str)], args: &[&str], port: Option<u16>) -> Self {
        let port = port.unwrap_or_else(free_port);
        let mut command = Command::new(binary_path());
        command
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if !args.contains(&"--port") && !env.iter().any(|(key, _)| *key == "PORT") {
            command.env("PORT", port.to_string());
        }
        for (key, value) in env {
            command.env(key, value);
        }
        command.args(args);
        let mut child = command.spawn().expect("spawn codex-proxy");
        let stderr = Arc::new(Mutex::new(String::new()));
        let sink = stderr.clone();
        let source = child.stderr.take().unwrap();
        std::thread::spawn(move || {
            use std::io::BufRead;
            let reader = std::io::BufReader::new(source);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                sink.lock().unwrap().push_str(&line);
                sink.lock().unwrap().push('\n');
            }
        });
        // Nothing is written to stdout today; drain it so a write could never
        // block the child.
        if let Some(stdout) = child.stdout.take() {
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut std::io::BufReader::new(stdout), &mut std::io::sink());
            });
        }
        Self {
            child,
            stderr,
            port,
            client: reqwest::Client::new(),
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// Polls `/health` until it answers, and panics with the process's stderr
    /// if the process exits first.
    pub async fn wait_ready(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Ok(response) = self.client.get(self.url("/health")).send().await
                && response.status().is_success()
            {
                return;
            }
            if let Some(status) = self.child.try_wait().unwrap() {
                panic!(
                    "codex-proxy exited with {status} before serving; stderr:\n{}",
                    self.stderr()
                );
            }
            assert!(
                Instant::now() < deadline,
                "codex-proxy did not serve /health in 20 s; stderr:\n{}",
                self.stderr()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    pub fn get(&self, path: &str) -> reqwest::RequestBuilder {
        self.client.get(self.url(path))
    }

    pub fn post(&self, path: &str) -> reqwest::RequestBuilder {
        self.client.post(self.url(path))
    }

    pub fn stderr(&self) -> String {
        self.stderr.lock().unwrap().clone()
    }

    pub fn alive(&mut self) -> bool {
        self.child.try_wait().unwrap().is_none()
    }

    /// Sends the signal by name (`TERM`, `INT`) to this child's pid only.
    pub fn signal(&self, signal: &str) {
        let status = Command::new("kill")
            .arg(format!("-{signal}"))
            .arg(self.child.id().to_string())
            .status()
            .expect("run kill");
        assert!(status.success(), "kill -{signal} failed");
    }

    /// Waits up to `timeout` for the process to exit on its own; returns its
    /// exit code, or `None` when it is still running when the time is up.
    pub async fn exit_code_within(&mut self, timeout: Duration) -> Option<i32> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code();
            }
            if Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Waits for the process to exit and returns `(exit code, stderr)`.
    /// Panics, after killing it, when it does not exit in 20 s.
    pub async fn wait_exit(mut self) -> (Option<i32>, String) {
        match self.exit_code_within(Duration::from_secs(20)).await {
            Some(code) => (Some(code), self.stderr()),
            None => panic!(
                "codex-proxy did not exit in 20 s; stderr:\n{}",
                self.stderr()
            ),
        }
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        // Only the child this test started, by its own handle.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn binary_path() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_codex-proxy"))
}

/// The JSON object of one `tracing-subscriber` JSON log line, or `None` for
/// a line that is not one.
pub fn json_log_line(line: &str) -> Option<serde_json::Value> {
    if !line.starts_with('{') {
        return None;
    }
    serde_json::from_str(line).ok()
}

/// The JSON log lines of a process's stderr, with their `fields.message`.
pub fn json_log_events(stderr: &str) -> Vec<(String, serde_json::Value)> {
    stderr
        .lines()
        .filter_map(json_log_line)
        .map(|value| {
            let message = value["fields"]["message"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            (message, value)
        })
        .collect()
}

/// A backend `AppState` whose quota label is `account`.
pub fn backend_state(base: AppState, account: &str) -> AppState {
    let mut state = base;
    state.account = Arc::from(account);
    state
}

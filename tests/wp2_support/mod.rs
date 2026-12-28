#![allow(dead_code)]

//! Shared helpers for the security-and-state characterization tests
//! (`tests/proxy_authentication.rs`, `credential_lifecycle.rs`,
//! `conversation_identity.rs`, `account_routing.rs`, `account_affinity.rs`;
//! #39). Test infrastructure, not a product contract: loopback mocks,
//! temporary directories and inert strings only. No real credential appears
//! here; nothing here is sent anywhere but 127.0.0.1.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::Response;
use axum::routing::any;
use codex_proxy_rs::affinity::{AffinityStore, Pin};
use codex_proxy_rs::config::ProxyMode;
use codex_proxy_rs::relay::RelayConfig;
use codex_proxy_rs::router::AccountPool;
use codex_proxy_rs::server::AppState;
use serde_json::{Value, json};
use tokio::sync::Mutex;

/// An inert admin key for the tests. Not a real credential.
pub const ADMIN_KEY: &str = "wp2-test-admin-key";

/// An origin nothing listens on, for "the account cannot be reached".
pub const UNREACHABLE: &str = "http://127.0.0.1:9";

// ---- mock backend pod ---------------------------------------------------------

/// One request as a backend pod saw it.
#[derive(Clone, Debug)]
pub struct SeenRequest {
    pub method: Method,
    /// The request target: path and query as sent.
    pub target: String,
    pub headers: HeaderMap,
    pub body: Bytes,
}

/// One scripted reply from a mock backend pod.
#[derive(Clone)]
pub enum Reply {
    /// This status, `application/json`, this body.
    Status(u16, String),
    /// 200 `text/event-stream`, this body.
    Sse(String),
    /// Like [`Reply::Status`], with extra headers.
    StatusWithHeaders(u16, String, Vec<(&'static str, String)>),
}

/// A mock backend pod: a real axum server on 127.0.0.1 that records every
/// request and answers the nth request with `script[n]`. Beyond the script it
/// answers 500.
pub struct MockPod {
    pub url: String,
    pub hits: Arc<AtomicUsize>,
    pub seen: Arc<Mutex<Vec<SeenRequest>>>,
}

impl MockPod {
    pub async fn start(script: Vec<Reply>) -> Self {
        let hits = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let script = Arc::new(Mutex::new(script));

        let (hits_c, seen_c, script_c) = (hits.clone(), seen.clone(), script.clone());
        let app = Router::new().fallback(any(
            move |req: Request| -> std::pin::Pin<
                Box<dyn std::future::Future<Output = Response> + Send + 'static>,
            > {
                let hits = hits_c.clone();
                let seen = seen_c.clone();
                let script = script_c.clone();
                Box::pin(async move {
                    let (parts, body) = req.into_parts();
                    let bytes = axum::body::to_bytes(body, usize::MAX)
                        .await
                        .unwrap_or_default();
                    let n = hits.fetch_add(1, Ordering::SeqCst);
                    seen.lock().await.push(SeenRequest {
                        method: parts.method,
                        target: parts
                            .uri
                            .path_and_query()
                            .map(|pq| pq.as_str().to_string())
                            .unwrap_or_default(),
                        headers: parts.headers,
                        body: bytes,
                    });
                    let reply = script.lock().await.get(n).cloned();
                    match reply {
                        Some(Reply::Status(code, body)) => Response::builder()
                            .status(StatusCode::from_u16(code).unwrap())
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(body))
                            .unwrap(),
                        Some(Reply::Sse(body)) => Response::builder()
                            .status(200)
                            .header(header::CONTENT_TYPE, "text/event-stream")
                            .body(Body::from(body))
                            .unwrap(),
                        Some(Reply::StatusWithHeaders(code, body, extra)) => {
                            let mut builder = Response::builder()
                                .status(StatusCode::from_u16(code).unwrap())
                                .header(header::CONTENT_TYPE, "application/json");
                            for (name, value) in extra {
                                builder = builder.header(name, value);
                            }
                            builder.body(Body::from(body)).unwrap()
                        }
                        None => Response::builder()
                            .status(500)
                            .body(Body::from("wp2 mock script exhausted"))
                            .unwrap(),
                    }
                })
            },
        ));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        Self {
            url: format!("http://{addr}"),
            hits,
            seen,
        }
    }

    pub fn hit_count(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }

    pub async fn requests(&self) -> Vec<SeenRequest> {
        self.seen.lock().await.clone()
    }
}

// ---- application states -------------------------------------------------------

/// A credential store that always hands out the same inert token and account,
/// and counts forced refreshes.
pub struct StaticCredentials {
    pub token: &'static str,
    pub account_id: &'static str,
    pub refreshes: AtomicUsize,
    /// When set, handing out credentials fails, as an unusable store would.
    pub unavailable: AtomicBool,
}

impl StaticCredentials {
    pub fn new(token: &'static str, account_id: &'static str) -> Arc<Self> {
        Arc::new(Self {
            token,
            account_id,
            refreshes: AtomicUsize::new(0),
            unavailable: AtomicBool::new(false),
        })
    }
}

#[async_trait::async_trait]
impl codex_proxy_rs::credentials::CredentialsFetcher for StaticCredentials {
    fn kind(&self) -> codex_proxy_rs::credentials::CredentialsKind {
        codex_proxy_rs::credentials::CredentialsKind::Basic
    }

    async fn get_credentials(
        &self,
    ) -> Result<
        codex_proxy_rs::credentials::Credentials,
        codex_proxy_rs::credentials::CredentialsError,
    > {
        if self.unavailable.load(Ordering::SeqCst) {
            return Err(codex_proxy_rs::credentials::CredentialsError::Unavailable(
                "wp2 store is down".to_string(),
            ));
        }
        Ok(codex_proxy_rs::credentials::Credentials {
            token: self.token.to_string(),
            account_id: self.account_id.to_string(),
        })
    }

    async fn refresh_credentials(
        &self,
    ) -> Result<(), codex_proxy_rs::credentials::CredentialsError> {
        self.refreshes.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// A backend (single-account) state over a mock upstream, with this admin key.
pub fn backend_state(
    upstream_url: &str,
    creds: Arc<dyn codex_proxy_rs::credentials::CredentialsFetcher>,
    admin_api_key: Option<&str>,
) -> AppState {
    AppState {
        mode: ProxyMode::Backend,
        creds,
        http: codex_proxy_rs::upstream::build_upstream_client(),
        relay: RelayConfig {
            keepalive_interval: std::time::Duration::from_millis(50),
        },
        upstream_url: upstream_url.into(),
        codex_cli_version: codex_proxy_rs::upstream::DEFAULT_CODEX_CLI_VERSION.into(),
        admin_api_key: admin_api_key.map(Into::into),
        accounts: None,
        affinity: None,
        metrics: Arc::new(codex_proxy_rs::metrics::Metrics::new()),
        account: Arc::from("wp2-test-backend"),
    }
}

/// A router state over this account list and affinity store, with this admin key.
pub fn router_state(
    accounts: &str,
    affinity: Option<Arc<dyn AffinityStore>>,
    admin_api_key: Option<&str>,
) -> AppState {
    AppState {
        mode: ProxyMode::Router,
        creds: StaticCredentials::new("", ""),
        http: codex_proxy_rs::upstream::build_upstream_client(),
        relay: RelayConfig {
            keepalive_interval: std::time::Duration::from_millis(50),
        },
        upstream_url: "http://unused".into(),
        codex_cli_version: codex_proxy_rs::upstream::DEFAULT_CODEX_CLI_VERSION.into(),
        admin_api_key: admin_api_key.map(Into::into),
        accounts: Some(Arc::new(AccountPool::parse(accounts).unwrap())),
        affinity,
        metrics: Arc::new(codex_proxy_rs::metrics::Metrics::new()),
        account: Arc::from("wp2-test-router"),
    }
}

// ---- requests and responses ---------------------------------------------------

/// A POST with a JSON content type, no credential, this body.
pub fn post(uri: &str, body: impl Into<Bytes>) -> Request<Body> {
    Request::post(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.into()))
        .unwrap()
}

/// The same request, carrying the admin key as a Bearer credential.
pub fn bearer(req: Request<Body>) -> Request<Body> {
    with_header(
        req,
        header::AUTHORIZATION.as_str(),
        format!("Bearer {ADMIN_KEY}"),
    )
}

/// The same request, carrying this value in `name`.
pub fn with_header(mut req: Request<Body>, name: &str, value: impl Into<String>) -> Request<Body> {
    let value: String = value.into();
    req.headers_mut().insert(
        axum::http::HeaderName::from_lowercase(name.as_bytes()).unwrap(),
        value.parse().unwrap(),
    );
    req
}

/// A chat-completions body: a system message and a first user message. The
/// pair is a conversation's head, so distinct `first_user` values are distinct
/// conversations.
pub fn chat_body(model: &str, first_user: &str) -> String {
    json!({
        "model": model,
        "messages": [
            {"role": "system", "content": "wp2 system prompt"},
            {"role": "user", "content": first_user},
        ],
    })
    .to_string()
}

/// A Responses-shaped body: one user message in `input`.
pub fn responses_body(model: &str, first_user: &str) -> String {
    json!({
        "model": model,
        "input": [
            {"role": "user", "content": [{"type": "input_text", "text": first_user}]},
        ],
    })
    .to_string()
}

pub async fn body_bytes(body: Body) -> Bytes {
    http_body_util::BodyExt::collect(body)
        .await
        .unwrap()
        .to_bytes()
}

pub async fn body_string(body: Body) -> String {
    String::from_utf8(body_bytes(body).await.to_vec()).unwrap()
}

pub async fn body_json(body: Body) -> Value {
    serde_json::from_slice(&body_bytes(body).await).unwrap()
}

// ---- OAuth token endpoint mock ------------------------------------------------

/// A mock token endpoint. The nth refresh is answered with `script[n]`
/// (status, JSON body); beyond the script, 500.
pub struct MockTokenEndpoint {
    pub url: String,
    pub hits: Arc<AtomicUsize>,
}

impl MockTokenEndpoint {
    pub async fn start(script: Vec<(u16, Value)>) -> Self {
        let hits = Arc::new(AtomicUsize::new(0));
        let script = Arc::new(Mutex::new(script));
        let (hits_c, script_c) = (hits.clone(), script.clone());
        let app = Router::new().route(
            "/oauth/token",
            axum::routing::post(move |axum::Json(_body): axum::Json<Value>| {
                let hits = hits_c.clone();
                let script = script_c.clone();
                async move {
                    let n = hits.fetch_add(1, Ordering::SeqCst);
                    let reply = script.lock().await.get(n).cloned();
                    match reply {
                        Some((code, body)) => {
                            (StatusCode::from_u16(code).unwrap(), axum::Json(body))
                        }
                        None => (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            axum::Json(json!({"error": "wp2 token script exhausted"})),
                        ),
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self {
            url: format!("http://{addr}/oauth/token"),
            hits,
        }
    }
}

// ---- affinity store double ----------------------------------------------------

/// An in-memory store that counts what the router asked of it. With `fail`
/// set it answers every operation as a dead store would: a miss and no write.
#[derive(Default)]
pub struct RecordingStore {
    pub map: Mutex<HashMap<String, Pin>>,
    pub gets: AtomicUsize,
    pub puts: AtomicUsize,
    pub clears: AtomicUsize,
    pub fail: AtomicBool,
}

impl RecordingStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn get_sync(&self, key: &str) -> Option<Pin> {
        self.map.lock().await.get(key).cloned()
    }
}

#[async_trait::async_trait]
impl AffinityStore for RecordingStore {
    async fn get(&self, conversation_key: &str) -> Option<Pin> {
        self.gets.fetch_add(1, Ordering::SeqCst);
        if self.fail.load(Ordering::SeqCst) {
            return None;
        }
        self.map.lock().await.get(conversation_key).cloned()
    }

    async fn put(&self, conversation_key: &str, pin: &Pin) {
        self.puts.fetch_add(1, Ordering::SeqCst);
        if self.fail.load(Ordering::SeqCst) {
            return;
        }
        self.map
            .lock()
            .await
            .insert(conversation_key.to_string(), pin.clone());
    }

    async fn clear(&self, conversation_key: &str) {
        self.clears.fetch_add(1, Ordering::SeqCst);
        if self.fail.load(Ordering::SeqCst) {
            return;
        }
        self.map.lock().await.remove(conversation_key);
    }
}

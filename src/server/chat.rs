//! POST /v1/chat/completions — port of Go `chatCompletionsHandler`
//! (`server.go:127-270`).

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Json, Response};
use serde_json::Value;

use super::AppState;
use super::error::ApiError;
use super::stream::{
    RelayMode, is_event_stream, mirror_error_response, mirror_success_response, relay_response,
    response_reader,
};
use crate::buffered::buffer_chat_completion;
use crate::conversation::resolve_conversation_key;
use crate::request::build_codex_request_body;
use crate::upstream::send_with_retry;

pub async fn chat_completions(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let request: Value = serde_json::from_slice(&body)
        .map_err(|_| ApiError::BadRequest("Failed to parse request body".to_string()))?;

    // ADR 006 §2: resolve a stable conversation key. Observability only for now
    // — later phases (account affinity, reasoning persistence) consume it. Log a
    // non-PII fingerprint, never the raw key: an explicit `x-conversation-id` is
    // client-supplied and could carry sensitive/high-cardinality identifiers.
    let conversation = resolve_conversation_key(&headers, &request);
    let conversation_key_fp = conversation
        .as_ref()
        .map(|c| crate::request::hash_to_uuid(&c.key))
        .unwrap_or_default();
    let conversation_key_source = conversation.as_ref().map_or("none", |c| c.source.as_str());

    // Go: only an explicit `"stream": true` selects streaming.
    let stream = request
        .get("stream")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let target = build_codex_request_body(&request);
    // build_codex_request_body always sets the normalized model.
    let normalized_model = target
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or(crate::model::GPT5)
        .to_string();
    let message_count = request
        .get("messages")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    tracing::info!(
        model = %normalized_model,
        stream,
        message_count,
        conversation_key_fp = %conversation_key_fp,
        conversation_key_source,
        "chat completions request",
    );

    let out = Bytes::from(
        serde_json::to_vec(&target).map_err(|_| ApiError::Internal("Failed to process request"))?,
    );

    let resp = send_with_retry(
        &state.http,
        &state.creds,
        &state.upstream_url,
        out,
        &state.codex_cli_version,
    )
    .await
    .map_err(ApiError::Upstream)?;

    // Subscription-usage observability (ADR 008): read the quota headers off the
    // upstream response (success or 429) before relaying. Best-effort and
    // header-name-scoped — never touches the body or the full header set. This
    // handler is mounted only in Backend mode (see the `server::router` route
    // table; Router mode serves `/v1/chat/completions` via `router::proxy`,
    // which never emits), so the per-account `account` label is always correct —
    // the router never mislabels its blended cross-account stream.
    state
        .metrics
        .observe_headers(&state.account, resp.headers());

    if resp.status() != reqwest::StatusCode::OK {
        return Ok(mirror_error_response(resp).await);
    }

    // Only an event stream goes through the chat paths. The proxy always asks
    // the upstream to stream, so a 200 that is not one means the upstream
    // answered with the final object instead: send it on as it came, for a
    // streaming client and a non-streaming client alike. Without this gate a
    // streamed request got the sentinel alone and a buffered one an empty
    // completion that looked complete (#45). ADR 004 already keeps the Go bug
    // that emptied such a body out of this port; the Responses handler has the
    // same gate.
    if !is_event_stream(&resp) {
        return Ok(mirror_success_response(resp).await);
    }

    if stream {
        return Ok(relay_response(
            resp,
            RelayMode::Rewrite {
                model: normalized_model,
            },
            state.relay.clone(),
        ));
    }

    let completion = buffer_chat_completion(response_reader(resp), &normalized_model)
        .await
        .map_err(|err| {
            tracing::error!(error = %err, "failed to buffer chat completion");
            ApiError::Internal("Failed to process streaming response")
        })?;
    Ok(Json(completion).into_response())
}

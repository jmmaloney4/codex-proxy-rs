mod openai;
mod upstream;

use std::collections::HashMap;

use openai::{ChatCompletionChunk, ChunkChoice, ChunkDelta, FunctionDelta, ToolCallDelta, Usage};
use serde_json::Value;
use thiserror::Error;
use upstream::EventEnvelope;

#[derive(Error, Debug)]
pub enum TransformError {
    #[error("invalid upstream JSON chunk: {0}")]
    InvalidJson(String),
    #[error("failed to marshal chunk: {0}")]
    MarshalError(String),
}

/// Result of transforming a single upstream SSE event.
///
/// Distinguishes three semantically different states that the Go implementation
/// conflated into a single `(bytes, bool)` pair:
///
/// - `Emitted`: one or more frames to send downstream (each a `Vec<u8>`)
/// - `Swallowed`: event was handled but produced no output (relay may keepalive)
/// - `Done`: stream is complete, relay must emit `[DONE]` sentinel
///
/// See ADR 002 for rationale.
#[derive(Debug)]
pub enum TransformResult {
    /// Per-frame bytes to emit downstream. Each `Vec<u8>` is a complete JSON line.
    Emitted(Vec<Vec<u8>>),
    /// Upstream event was handled but produced no downstream output.
    /// The relay should consider emitting an SSE keepalive comment if
    /// the idle interval has elapsed.
    Swallowed,
    /// Stream is complete. The relay must emit `data: [DONE]\n\n`.
    Done,
}

/// Stateful SSE transformer converting upstream Codex events into
/// OpenAI chat-completion chunk JSON. Single-stream, no locking.
pub struct SSETransformer {
    pub model: String,
    pub response_id: String,
    pub role_sent: bool,
    pub tool_index_by_item_id: HashMap<String, usize>,
    pub tool_id_by_item_id: HashMap<String, String>,
    pub tool_name_by_item_id: HashMap<String, String>,
    pub next_tool_index: usize,
    pub saw_tool_calls: bool,
    /// A chunk carrying a finish reason has been produced for the current
    /// answer. The relay reads it at end of stream: an upstream that closes
    /// before this is true stopped early, and the stream must say so (#44).
    /// Cleared by `response.created`, which starts a new answer.
    pub finish_sent: bool,
    // ADR 006 §5 / Spike: per-response reasoning-capture counters, emitted as
    // tracing fields at `response.completed`. Observability only — they do not
    // affect emitted frames.
    pub reasoning_items: usize,
    pub reasoning_encrypted_bytes: usize,
    pub reasoning_summary_present: bool,
}

const DEFAULT_MODEL: &str = "gpt-5";

impl SSETransformer {
    pub fn new(model: &str) -> Self {
        let model = model.trim();
        let model = if model.is_empty() {
            DEFAULT_MODEL
        } else {
            model
        };
        Self {
            model: model.to_string(),
            response_id: String::new(),
            role_sent: false,
            tool_index_by_item_id: HashMap::new(),
            tool_id_by_item_id: HashMap::new(),
            tool_name_by_item_id: HashMap::new(),
            next_tool_index: 0,
            saw_tool_calls: false,
            finish_sent: false,
            reasoning_items: 0,
            reasoning_encrypted_bytes: 0,
            reasoning_summary_present: false,
        }
    }

    /// Reset per-response state. Called when a new `response.created` arrives
    /// to prevent state leaks when reusing the transformer across responses.
    fn reset_response_state(&mut self) {
        self.role_sent = false;
        self.tool_index_by_item_id.clear();
        self.tool_id_by_item_id.clear();
        self.tool_name_by_item_id.clear();
        self.next_tool_index = 0;
        self.saw_tool_calls = false;
        self.finish_sent = false;
        self.reasoning_items = 0;
        self.reasoning_encrypted_bytes = 0;
        self.reasoning_summary_present = false;
    }

    fn send_role(&mut self, seq: Option<u64>) -> Result<Option<Vec<u8>>, TransformError> {
        if self.role_sent {
            return Ok(None);
        }
        let chunk = self.make_chunk(
            seq,
            ChunkDelta {
                role: Some("assistant"),
                ..Default::default()
            },
            None,
            None,
        )?;
        self.role_sent = true;
        Ok(Some(chunk))
    }

    fn make_chunk(
        &self,
        seq: Option<u64>,
        delta: ChunkDelta,
        finish_reason: Option<&'static str>,
        usage: Option<Usage>,
    ) -> Result<Vec<u8>, TransformError> {
        let chunk = ChatCompletionChunk {
            id: self.response_id.clone(),
            object: "chat.completion.chunk",
            created: seq,
            model: self.model.clone(),
            choices: vec![ChunkChoice {
                index: 0,
                delta,
                finish_reason,
            }],
            usage,
        };
        serde_json::to_vec(&chunk).map_err(|e| TransformError::MarshalError(e.to_string()))
    }

    /// Accumulate reasoning-capture stats from a `response.output_item.done`
    /// event (ADR 006 §5). No-op for non-reasoning items.
    fn note_reasoning_item(&mut self, envelope: &EventEnvelope) {
        if let Some(item) = upstream::reasoning_item_from_output_item_done(envelope) {
            tracing::debug!(
                reasoning_item_id = item.id.as_deref().unwrap_or(""),
                encrypted = item.encrypted_content.is_some(),
                summary = item.summary_text.is_some(),
                "captured reasoning item",
            );
            self.reasoning_items += 1;
            if let Some(enc) = &item.encrypted_content {
                self.reasoning_encrypted_bytes += enc.len();
            }
            self.reasoning_summary_present |= item.summary_text.is_some();
        }
    }

    pub fn transform(&mut self, data: &[u8]) -> Result<TransformResult, TransformError> {
        let trimmed = data.trim_ascii();
        if trimmed.is_empty() {
            return Ok(TransformResult::Swallowed);
        }
        if trimmed == b"[DONE]" {
            return Ok(TransformResult::Done);
        }

        let envelope: EventEnvelope = serde_json::from_slice(trimmed)
            .map_err(|e| TransformError::InvalidJson(e.to_string()))?;

        let seq = envelope.sequence_number;

        // -- Reasoning events (prefix match) --
        if envelope.event_type.starts_with("response.reasoning") {
            return self.handle_reasoning(&envelope, seq);
        }

        match envelope.event_type.as_str() {
            "response.created" => self.handle_created(&envelope),
            "response.output_text.delta" => self.handle_text_delta(&envelope, seq),
            "response.completed" => self.handle_completed(&envelope, seq),
            "response.output_item.added" => self.handle_output_item_added(&envelope, seq),
            "response.function_call_arguments.delta" => {
                self.handle_function_call_args_delta(&envelope, seq)
            }
            // Reasoning items finalize here (ADR 006 §5 / Spike: under
            // store:false they arrive via output_item.done, not completed).
            // Accumulate capture stats; still no downstream emission.
            "response.output_item.done" => {
                self.note_reasoning_item(&envelope);
                Ok(TransformResult::Swallowed)
            }
            // Explicitly ignored: handled but no emission
            "response.function_call_arguments.done" | "response.output_text.done" => {
                Ok(TransformResult::Swallowed)
            }
            // Unknown events: handled but no emission
            _ => Ok(TransformResult::Swallowed),
        }
    }

    fn handle_created(
        &mut self,
        envelope: &EventEnvelope,
    ) -> Result<TransformResult, TransformError> {
        // Always reset per-response state on response.created, even if
        // the payload is malformed — prevents stale state leaking across responses.
        self.reset_response_state();

        let payload: upstream::CreatedPayload = match serde_json::from_value(envelope.extra.clone())
        {
            Ok(p) => p,
            Err(_) => return Ok(TransformResult::Swallowed),
        };

        if !payload.response.id.is_empty() {
            self.response_id = format!("chatcmpl-{}", payload.response.id);
        }

        Ok(TransformResult::Swallowed)
    }

    fn handle_text_delta(
        &mut self,
        envelope: &EventEnvelope,
        seq: Option<u64>,
    ) -> Result<TransformResult, TransformError> {
        let payload: upstream::OutputTextDeltaPayload =
            serde_json::from_value(envelope.extra.clone())
                .map_err(|e| TransformError::InvalidJson(e.to_string()))?;

        let mut frames = Vec::new();
        if let Some(role) = self.send_role(seq)? {
            frames.push(role);
        }

        let bytes = self.make_chunk(
            seq,
            ChunkDelta {
                content: Some(payload.delta),
                ..Default::default()
            },
            None,
            None,
        )?;
        frames.push(bytes);
        Ok(TransformResult::Emitted(frames))
    }

    fn handle_completed(
        &mut self,
        envelope: &EventEnvelope,
        seq: Option<u64>,
    ) -> Result<TransformResult, TransformError> {
        let payload: upstream::CompletedPayload = serde_json::from_value(envelope.extra.clone())
            .map_err(|e| TransformError::InvalidJson(e.to_string()))?;

        let finish = if self.saw_tool_calls {
            "tool_calls"
        } else {
            "stop"
        };

        // ADR 006 §5 / Spike: surface what reasoning the upstream returned this
        // response (encrypted_content is dropped from the client stream today;
        // this just records that we received it, for the persistence phase).
        if self.reasoning_items > 0 {
            tracing::info!(
                reasoning_items = self.reasoning_items,
                reasoning_encrypted_bytes = self.reasoning_encrypted_bytes,
                reasoning_summary_present = self.reasoning_summary_present,
                "codex reasoning captured",
            );
        }

        // Always emit usage: prefer upstream values, fall back to zeroed.
        let usage = match payload.response.usage.as_ref() {
            Some(u) => u.to_openai(),
            None => Usage::new(0, 0),
        };

        let bytes = self.make_chunk(seq, ChunkDelta::default(), Some(finish), Some(usage))?;
        self.finish_sent = true;
        Ok(TransformResult::Emitted(vec![bytes]))
    }

    /// Note that a chat-completion chunk the relay is passing through
    /// unchanged carries a finish reason. Such a chunk completes the answer
    /// as `response.completed` does, so a stream made only of them is not
    /// cut short when the upstream closes after the finish chunk.
    ///
    /// The reason has to be a non-empty string. A chunk whose `finish_reason`
    /// is null, empty or not a string says nothing about completion — the
    /// `stream_options.include_usage` chunk has `"choices": []` and the one
    /// that carries the reason before it is a different chunk. Treating either
    /// as a finish reason would let a malformed stream end as complete.
    pub fn note_pass_through_chunk(&mut self, chunk: &Value) {
        let finished = chunk
            .get("choices")
            .and_then(Value::as_array)
            .is_some_and(|choices| {
                choices.iter().any(|choice| {
                    choice
                        .get("finish_reason")
                        .and_then(Value::as_str)
                        .is_some_and(|reason| !reason.is_empty())
                })
            });
        if finished {
            self.finish_sent = true;
        }
    }

    fn handle_reasoning(
        &mut self,
        envelope: &EventEnvelope,
        seq: Option<u64>,
    ) -> Result<TransformResult, TransformError> {
        // Only process the first reasoning item (output_index: 0)
        if envelope.output_index().unwrap_or(0) > 0 {
            return Ok(TransformResult::Swallowed);
        }
        // Only process .delta events
        if !envelope.event_type.contains(".delta") {
            return Ok(TransformResult::Swallowed);
        }
        let reasoning_text = match envelope.extract_reasoning_content() {
            Some(t) => t,
            None => return Ok(TransformResult::Swallowed),
        };

        let mut frames = Vec::new();
        if let Some(role) = self.send_role(seq)? {
            frames.push(role);
        }

        let bytes = self.make_chunk(
            seq,
            ChunkDelta {
                reasoning_content: Some(reasoning_text),
                ..Default::default()
            },
            None,
            None,
        )?;
        frames.push(bytes);
        Ok(TransformResult::Emitted(frames))
    }

    fn handle_output_item_added(
        &mut self,
        envelope: &EventEnvelope,
        seq: Option<u64>,
    ) -> Result<TransformResult, TransformError> {
        let payload: upstream::OutputItemAddedPayload =
            serde_json::from_value(envelope.extra.clone())
                .map_err(|e| TransformError::InvalidJson(e.to_string()))?;

        let item = match payload.item {
            Some(i) => i,
            None => return Ok(TransformResult::Swallowed),
        };

        if item.item_type != "function_call" {
            return Ok(TransformResult::Swallowed);
        }

        // Guard: refuse to record entries under empty keys.
        if item.id.is_empty() || item.name.is_empty() {
            return Ok(TransformResult::Swallowed);
        }

        let fc_id = item.id;
        let call_id = if item.call_id.is_empty() {
            format!("call_{}", fc_id)
        } else {
            item.call_id
        };
        let name = item.name;

        // Assign tool index
        let idx = *self
            .tool_index_by_item_id
            .entry(fc_id.clone())
            .or_insert_with(|| {
                let i = self.next_tool_index;
                self.next_tool_index += 1;
                i
            });

        self.tool_id_by_item_id
            .insert(fc_id.clone(), call_id.clone());
        self.tool_name_by_item_id.insert(fc_id, name.clone());
        self.saw_tool_calls = true;

        let mut frames = Vec::new();
        if let Some(role) = self.send_role(seq)? {
            frames.push(role);
        }

        let bytes = self.make_chunk(
            seq,
            ChunkDelta {
                tool_calls: Some(vec![ToolCallDelta {
                    index: idx,
                    id: Some(call_id),
                    call_type: Some("function"),
                    function: Some(FunctionDelta {
                        name: Some(name),
                        arguments: Some(String::new()),
                    }),
                }]),
                ..Default::default()
            },
            None,
            None,
        )?;
        frames.push(bytes);
        Ok(TransformResult::Emitted(frames))
    }

    fn handle_function_call_args_delta(
        &mut self,
        envelope: &EventEnvelope,
        seq: Option<u64>,
    ) -> Result<TransformResult, TransformError> {
        let payload: upstream::FunctionCallArgsDeltaPayload =
            serde_json::from_value(envelope.extra.clone())
                .map_err(|e| TransformError::InvalidJson(e.to_string()))?;

        let idx = match self.tool_index_by_item_id.get(&payload.item_id) {
            Some(&i) => i,
            None => return Ok(TransformResult::Swallowed),
        };

        let mut frames = Vec::new();
        if let Some(role) = self.send_role(seq)? {
            frames.push(role);
        }

        let bytes = self.make_chunk(
            seq,
            ChunkDelta {
                tool_calls: Some(vec![ToolCallDelta {
                    index: idx,
                    id: None,
                    call_type: None,
                    function: Some(FunctionDelta {
                        name: None,
                        arguments: Some(payload.delta),
                    }),
                }]),
                ..Default::default()
            },
            None,
            None,
        )?;
        frames.push(bytes);
        Ok(TransformResult::Emitted(frames))
    }
}

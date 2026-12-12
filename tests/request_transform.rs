//! Request-transformation parity tests.
//!
//! Ports Go `internal/server/transform_responses_test.go`
//! (`TestTransformResponsesRequestBody` and
//! `TestTransformResponsesRequestBody_ModelSpecificReasoningClamp`) and adds
//! coverage for `build_codex_request_body`.

use codex_proxy_rs::prompts;
use codex_proxy_rs::request::{
    build_codex_request_body, derive_prompt_cache_key, transform_responses_request_body,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

// ---- transform_responses_request_body ----------------------------------

#[test]
fn responses_normalizes_model_effort_and_replaces_names() {
    let mut body = json!({
        "instructions": "Please greet Zed.",
        "input": [{
            "role": "user",
            "content": [{ "type": "input_text", "text": "Hello from Zed" }],
        }],
        "reasoning_effort": "none",
    });

    let (model, effort) =
        transform_responses_request_body(&mut body, "gpt-5-codex-preview", "none");

    assert_eq!(model, "gpt-5-codex");
    assert_eq!(effort, "low");

    // instructions is the explicit user instruction, NOT name-replaced and NOT
    // the canonical Codex-greeting form.
    let instr = body["instructions"].as_str().unwrap();
    assert!(!instr.is_empty());
    assert!(!instr.contains("Please greet Codex."));

    // user text had names replaced inside input.
    let found = body["input"].as_array().unwrap().iter().any(|msg| {
        msg["content"].as_array().is_some_and(|c| {
            c.first()
                .and_then(|item| item["text"].as_str())
                .is_some_and(|t| t == "Hello from Codex")
        })
    });
    assert!(
        found,
        "expected replaced user text in input: {:?}",
        body["input"]
    );

    assert_eq!(body["reasoning"]["effort"], json!("low"));
    assert_eq!(body["store"], json!(false));
    assert_eq!(body["include"], json!(["reasoning.encrypted_content"]));
    assert_eq!(body["tool_choice"], json!("auto"));
    assert_eq!(body["parallel_tool_calls"], json!(false));

    assert!(body.get("max_output_tokens").is_none());
    assert!(body.get("max_tokens").is_none());
    assert!(body.get("reasoning_effort").is_none());

    // every input entry is a message object, never a nested array.
    for entry in body["input"].as_array().unwrap() {
        assert!(!entry.is_array(), "input entry should be a message object");
    }
}

#[test]
fn responses_clamps_effort_per_model() {
    let base = || {
        json!({
            "instructions": "Do something.",
            "input": [{
                "role": "user",
                "content": [{ "type": "input_text", "text": "Hello" }],
            }],
        })
    };

    // explicit low clamps to medium on the mini model.
    let mut b1 = base();
    let (m1, e1) = transform_responses_request_body(&mut b1, "gpt-5.1-codex-mini", "low");
    assert_eq!(m1, "gpt-5.1-codex-mini");
    assert_eq!(e1, "medium");
    assert_eq!(b1["reasoning"]["effort"], json!("medium"));

    // no effort defaults to the model default (medium).
    let mut b2 = base();
    let (m2, e2) = transform_responses_request_body(&mut b2, "gpt-5.1-codex-mini", "");
    assert_eq!(m2, "gpt-5.1-codex-mini");
    assert_eq!(e2, "medium");
    assert_eq!(b2["reasoning"]["effort"], json!("medium"));

    // codex-max preserves xhigh.
    let mut b3 = base();
    let (m3, e3) = transform_responses_request_body(&mut b3, "gpt-5.1-codex-max", "xhigh");
    assert_eq!(m3, "gpt-5.1-codex-max");
    assert_eq!(e3, "xhigh");
    assert_eq!(b3["reasoning"]["effort"], json!("xhigh"));

    // codex-max defaults to low when unspecified.
    let mut b4 = base();
    let (m4, e4) = transform_responses_request_body(&mut b4, "gpt-5.1-codex-max", "");
    assert_eq!(m4, "gpt-5.1-codex-max");
    assert_eq!(e4, "low");
    assert_eq!(b4["reasoning"]["effort"], json!("low"));
}

#[test]
fn gpt63_astra_persistent_effort_goes_upstream_as_disabled() {
    // The Codex CLI keeps `persistent` as a setting name and sends `disabled`
    // (openai/codex rust-v0.177.3 reasoning_effort.rs). Both request paths
    // must do the same, whichever way the caller spells the request.
    let mut responses = json!({
        "instructions": "Do something.",
        "input": [{
            "role": "user",
            "content": [{ "type": "input_text", "text": "Hello" }],
        }],
    });
    let (model, effort) =
        transform_responses_request_body(&mut responses, "gpt-6.3-astra", "persistent");
    assert_eq!(model, "gpt-6.3-astra");
    assert_eq!(effort, "disabled");
    assert_eq!(responses["model"], json!("gpt-6.3-astra"));
    assert_eq!(responses["reasoning"]["effort"], json!("disabled"));

    for request in [
        json!({
            "model": "gpt-6.3-astra",
            "reasoning_effort": "persistent",
            "messages": [{ "role": "user", "content": "hi" }],
        }),
        json!({
            "model": "gpt-6.3-astra-persistent",
            "messages": [{ "role": "user", "content": "hi" }],
        }),
    ] {
        let body = build_codex_request_body(&request);
        assert_eq!(body["model"], json!("gpt-6.3-astra"));
        assert_eq!(body["reasoning"]["effort"], json!("disabled"));
    }

    // Unspecified effort takes the model default.
    let body = build_codex_request_body(&json!({
        "model": "gpt-6.3-astra",
        "messages": [{ "role": "user", "content": "hi" }],
    }));
    assert_eq!(body["reasoning"]["effort"], json!("low"));
}

#[test]
fn responses_forces_stream_true_upstream() {
    // The Codex backend rejects a Responses call without `stream: true`
    // (`{"detail":"Stream must be set to true"}`), so the transform must set it
    // regardless of what the caller asked for. The handler decides separately
    // whether to relay the SSE or aggregate it.
    let base = || {
        json!({
            "input": [{
                "role": "user",
                "content": [{ "type": "input_text", "text": "Hello" }],
            }],
        })
    };

    // Caller omitted `stream` entirely — the LiteLLM chat->responses bridge
    // shape that produced the 400s.
    let mut absent = base();
    transform_responses_request_body(&mut absent, "gpt-5", "");
    assert_eq!(absent["stream"], json!(true));

    // Caller explicitly asked for a non-streaming response.
    let mut explicit_false = base();
    explicit_false["stream"] = json!(false);
    transform_responses_request_body(&mut explicit_false, "gpt-5", "");
    assert_eq!(explicit_false["stream"], json!(true));

    // Caller already wanted streaming — unchanged.
    let mut explicit_true = base();
    explicit_true["stream"] = json!(true);
    transform_responses_request_body(&mut explicit_true, "gpt-5", "");
    assert_eq!(explicit_true["stream"], json!(true));
}

// ---- build_codex_request_body ------------------------------------------

#[test]
fn build_codex_request_sets_static_fields_and_prepends_greeting() {
    let request = json!({
        "model": "gpt-5.2-high",
        "messages": [
            { "role": "system", "content": "You help with Zed." },
            { "role": "user", "content": "Fix the bug in Cursor" },
        ],
    });

    let body = build_codex_request_body(&request);

    assert_eq!(body["model"], json!("gpt-5.2"));
    assert_eq!(
        body["instructions"],
        json!(prompts::CODEX_INSTRUCTIONS_PREFIX)
    );
    assert_eq!(body["store"], json!(false));
    assert_eq!(body["stream"], json!(true));
    assert_eq!(body["include"], json!(["reasoning.encrypted_content"]));
    assert_eq!(body["tool_choice"], json!("auto"));
    assert_eq!(body["parallel_tool_calls"], json!(false));
    // gpt-5.2 with effort suffix -high resolves to high.
    assert_eq!(body["reasoning"]["effort"], json!("high"));

    let input = body["input"].as_array().unwrap();
    // [0] override greeting (developer / inverse prompt), [1] developer system,
    // [2] the user message.
    assert_eq!(input[0]["role"], json!("developer"));
    assert_eq!(
        input[0]["content"][0]["text"],
        json!(prompts::INVERSE_PROMPT)
    );
    assert_eq!(input[1]["role"], json!("developer"));
    // system text had names replaced.
    assert_eq!(
        input[1]["content"][0]["text"],
        json!("You help with Codex.")
    );
    assert_eq!(input[2]["role"], json!("user"));
    assert_eq!(
        input[2]["content"][0]["text"],
        json!("Fix the bug in Codex")
    );

    // a prompt_cache_key was derived (36-char UUID).
    let key = body["prompt_cache_key"].as_str().unwrap();
    assert_eq!(key.len(), 36);
}

#[test]
fn build_codex_request_gpt56_bare_alias_resolves_to_sol() {
    let request = json!({
        "model": "gpt-5.6",
        "messages": [
            { "role": "user", "content": "Ship it" },
        ],
    });

    let body = build_codex_request_body(&request);

    assert_eq!(body["model"], json!("gpt-5.6-sol"));
    // Bare 5.6 aliases to sol, which defaults to low reasoning.
    assert_eq!(body["reasoning"]["effort"], json!("low"));
}

#[test]
fn build_codex_request_gpt6_astra_reaches_upstream_unmangled() {
    // The point of the model: before it was known, "gpt-6-astra" fell through
    // normalize_model's fallback and was sent upstream as "gpt-5" — a silent
    // substitution the caller never saw.
    let request = json!({
        "model": "gpt-6-astra",
        "messages": [
            { "role": "user", "content": "Ship it" },
        ],
    });

    let body = build_codex_request_body(&request);

    assert_eq!(body["model"], json!("gpt-6-astra"));
    // Upstream's default_reasoning_level for astra is low.
    assert_eq!(body["reasoning"]["effort"], json!("low"));
}

#[test]
fn build_codex_request_gpt6_astra_preserves_ultra_effort() {
    let request = json!({
        "model": "gpt-6-astra-ultra",
        "messages": [
            { "role": "user", "content": "Ship it" },
        ],
    });

    let body = build_codex_request_body(&request);

    assert_eq!(body["model"], json!("gpt-6-astra"));
    assert_eq!(body["reasoning"]["effort"], json!("ultra"));
}

#[test]
fn responses_gpt6_astra_effort_round_trip() {
    let base = || {
        json!({
            "model": "gpt-6-astra",
            "input": [{
                "type": "message",
                "role": "user",
                "content": [{ "type": "input_text", "text": "Hello" }],
            }],
        })
    };

    // max and ultra are the two levels above xhigh that astra accepts.
    let mut b1 = base();
    let (m1, e1) = transform_responses_request_body(&mut b1, "gpt-6-astra", "max");
    assert_eq!(m1, "gpt-6-astra");
    assert_eq!(e1, "max");
    assert_eq!(b1["reasoning"]["effort"], json!("max"));

    // The handler resolves the effort (including a `-<effort>` suffix on the
    // model id) before calling this; the transform takes it as given, so the
    // suffixed id and the explicit level must land on the same pair.
    let mut b2 = base();
    let (m2, e2) = transform_responses_request_body(&mut b2, "gpt-6-astra-ultra", "ultra");
    assert_eq!(m2, "gpt-6-astra");
    assert_eq!(e2, "ultra");
    assert_eq!(b2["reasoning"]["effort"], json!("ultra"));

    // minimal is not in astra's set and clamps to its default.
    let mut b3 = base();
    let (m3, e3) = transform_responses_request_body(&mut b3, "gpt-6-astra", "minimal");
    assert_eq!(m3, "gpt-6-astra");
    assert_eq!(e3, "low");
    assert_eq!(b3["reasoning"]["effort"], json!("low"));
}

#[test]
fn build_codex_request_maps_tools_and_no_tools_is_null() {
    let with_tools = json!({
        "model": "gpt-5",
        "messages": [{ "role": "user", "content": "hi" }],
        "tools": [{
            "type": "function",
            "function": {
                "name": "get_weather",
                "description": "Get weather",
                "parameters": { "type": "object" },
            },
        }, {
            "type": "other",
            "function": { "name": "ignored" },
        }],
    });
    let body = build_codex_request_body(&with_tools);
    let tools = body["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["type"], json!("function"));
    assert_eq!(tools[0]["name"], json!("get_weather"));
    assert_eq!(tools[0]["strict"], json!(false));
    assert_eq!(tools[0]["parameters"], json!({ "type": "object" }));

    let no_tools = json!({
        "model": "gpt-5",
        "messages": [{ "role": "user", "content": "hi" }],
    });
    let body = build_codex_request_body(&no_tools);
    assert_eq!(body["tools"], Value::Null);
}

#[test]
fn build_codex_request_maps_assistant_tool_calls_and_tool_output() {
    let request = json!({
        "model": "gpt-5",
        "messages": [
            { "role": "user", "content": "call the tool" },
            {
                "role": "assistant",
                "content": "",
                "tool_calls": [{
                    "id": "call_abc",
                    "function": { "name": "lookup", "arguments": "{\"q\":1}" },
                }],
            },
            { "role": "tool", "tool_call_id": "call_abc", "content": "result text" },
        ],
    });

    let body = build_codex_request_body(&request);
    let input = body["input"].as_array().unwrap();

    let fc = input
        .iter()
        .find(|m| m["type"] == json!("function_call"))
        .expect("function_call entry present");
    assert_eq!(fc["name"], json!("lookup"));
    assert_eq!(fc["call_id"], json!("call_abc"));
    assert_eq!(fc["arguments"], json!("{\"q\":1}"));

    let fco = input
        .iter()
        .find(|m| m["type"] == json!("function_call_output"))
        .expect("function_call_output entry present");
    assert_eq!(fco["call_id"], json!("call_abc"));
    assert_eq!(fco["output"], json!("result text"));
}

// ---- new tests (1–20) ----------------------------------------------------

#[test]
fn responses_input_null_when_no_input_key() {
    let mut body = json!({ "instructions": "test" });
    let (_m, _e) = transform_responses_request_body(&mut body, "gpt-5", "");
    assert_eq!(body["input"], Value::Null);
}

#[test]
fn responses_input_null_when_input_is_json_null() {
    let mut body = json!({ "instructions": "test", "input": null });
    let (_m, _e) = transform_responses_request_body(&mut body, "gpt-5", "");
    assert_eq!(body["input"], Value::Null);
}

// Go's `allInstructions` is a nil slice: an empty `input` array never gets an
// `append`, so Go marshals `"input": null`. Verified against the Go package.
#[test]
fn responses_input_null_when_empty_array() {
    let mut body = json!({ "instructions": "test", "input": [] });
    let (_m, _e) = transform_responses_request_body(&mut body, "gpt-5", "");
    assert_eq!(body["input"], Value::Null);
}

// All-system input with no user instructions: the system text moves to
// `instructions` and nothing is ever appended to Go's nil slice → null.
#[test]
fn responses_input_null_when_only_system_messages() {
    let mut body = json!({
        "input": [
            { "role": "system", "content": [{ "type": "text", "text": "Sys" }] },
        ],
    });
    let (_m, _e) = transform_responses_request_body(&mut body, "gpt-5", "");
    assert_eq!(body["instructions"], json!("Sys"));
    assert_eq!(body["input"], Value::Null);
}

// All-system input WITH user instructions: the developer-message prepend makes
// the slice non-empty, so Go emits a one-element array, not null.
#[test]
fn responses_input_developer_msg_when_only_system_plus_instructions() {
    let mut body = json!({
        "instructions": "test",
        "input": [
            { "role": "system", "content": [{ "type": "text", "text": "Sys" }] },
        ],
    });
    let (_m, _e) = transform_responses_request_body(&mut body, "gpt-5", "");
    assert_eq!(body["instructions"], json!("test"));
    assert_eq!(
        body["input"],
        json!([{ "role": "developer", "content": "Sys" }]),
    );
}

#[test]
fn responses_removes_max_tokens_fields() {
    let mut body = json!({
        "instructions": "test",
        "input": [],
        "max_output_tokens": 4096,
        "max_tokens": 8192,
    });
    let (_m, _e) = transform_responses_request_body(&mut body, "gpt-5", "");
    assert!(body.get("max_output_tokens").is_none());
    assert!(body.get("max_tokens").is_none());
}

#[test]
fn responses_removes_user_field() {
    // The ChatGPT Codex backend rejects any top-level `user` field with
    // {"detail":"Unsupported parameter: user"}. LiteLLM's Responses-API
    // bridge synthesizes it from metadata.user_id on every promoted
    // request, so it must be stripped before forwarding. jmmaloney4/garden#2150.
    let mut body = json!({
        "instructions": "test",
        "input": [],
        "user": "user-field-id",
    });
    let (_m, _e) = transform_responses_request_body(&mut body, "gpt-5", "");
    assert!(body.get("user").is_none());
}

#[test]
fn responses_reasoning_effort_removed() {
    let mut body = json!({
        "instructions": "test",
        "input": [],
        "reasoning_effort": "high",
    });
    let (_m, _e) = transform_responses_request_body(&mut body, "gpt-5", "high");
    assert!(body.get("reasoning_effort").is_none());
    assert_eq!(body["reasoning"]["effort"], json!("high"));
}

#[test]
fn responses_system_messages_extracted_from_input() {
    let mut body = json!({
        "instructions": "user instruction",
        "input": [
            { "role": "system", "content": [{ "type": "text", "text": "System prompt" }] },
            { "role": "user", "content": [{ "type": "input_text", "text": "Hello" }] },
        ],
    });
    let (_m, _e) = transform_responses_request_body(&mut body, "gpt-5", "");
    // system messages should be extracted out of input
    for entry in body["input"].as_array().unwrap() {
        assert!(
            entry["role"] != json!("system"),
            "system messages should be removed from input: {:?}",
            entry,
        );
    }
    // instructions should be the user instruction
    assert_eq!(body["instructions"], json!("user instruction"));
}

#[test]
fn responses_developer_message_inserted_when_both_instructions_and_system() {
    let mut body = json!({
        "instructions": "user instruction",
        "input": [
            { "role": "system", "content": [{ "type": "text", "text": "System text mentioning Zed" }] },
        ],
    });
    let (_m, _e) = transform_responses_request_body(&mut body, "gpt-5", "");
    assert_eq!(body["instructions"], json!("user instruction"));
    let input = body["input"].as_array().unwrap();
    let dev = input
        .iter()
        .find(|m| m["role"] == json!("developer"))
        .expect("developer message should exist");
    let content = dev["content"].as_str().unwrap();
    assert!(
        content.contains("Codex"),
        "system text should have names replaced, got: {}",
        content,
    );
}

#[test]
fn responses_empty_instructions_when_neither() {
    let mut body = json!({
        "input": [{ "role": "user", "content": [{ "type": "input_text", "text": "Hi" }] }],
    });
    let (_m, _e) = transform_responses_request_body(&mut body, "gpt-5", "");
    assert_eq!(body["instructions"], json!(""));
}

#[test]
fn responses_prompt_cache_key_derived() {
    let mut body = json!({
        "instructions": "test",
        "input": [{ "role": "user", "content": [{ "type": "input_text", "text": "Hello" }] }],
    });
    let (_m, _e) = transform_responses_request_body(&mut body, "gpt-5", "");
    let key = body["prompt_cache_key"].as_str().unwrap();
    assert_eq!(key.len(), 36);
    assert!(key.contains('-'), "should be UUID formatted");
}

#[test]
fn build_codex_request_no_messages() {
    let request = json!({ "model": "gpt-5" });
    let body = build_codex_request_body(&request);
    let input = body["input"].as_array().unwrap();
    assert!(
        !input.is_empty(),
        "should have at least the greeting developer message"
    );
    assert_eq!(input[0]["role"], json!("developer"));
}

#[test]
fn build_codex_request_tool_choice_default() {
    let request = json!({
        "model": "gpt-5",
        "messages": [{ "role": "user", "content": "hi" }],
    });
    let body = build_codex_request_body(&request);
    assert_eq!(body["tool_choice"], json!("auto"));
}

#[test]
fn build_codex_request_tool_choice_passthrough() {
    let request = json!({
        "model": "gpt-5",
        "messages": [{ "role": "user", "content": "hi" }],
        "tool_choice": "required",
    });
    let body = build_codex_request_body(&request);
    assert_eq!(body["tool_choice"], json!("required"));
}

#[test]
fn build_codex_request_parallel_tool_calls_default() {
    let request = json!({
        "model": "gpt-5",
        "messages": [{ "role": "user", "content": "hi" }],
    });
    let body = build_codex_request_body(&request);
    assert_eq!(body["parallel_tool_calls"], json!(false));
}

#[test]
fn build_codex_request_parallel_tool_calls_explicit() {
    let request = json!({
        "model": "gpt-5",
        "messages": [{ "role": "user", "content": "hi" }],
        "parallel_tool_calls": true,
    });
    let body = build_codex_request_body(&request);
    assert_eq!(body["parallel_tool_calls"], json!(true));
}

#[test]
fn build_codex_request_empty_tools_array() {
    let request = json!({
        "model": "gpt-5",
        "messages": [{ "role": "user", "content": "hi" }],
        "tools": [],
    });
    let body = build_codex_request_body(&request);
    assert!(body["tools"].is_array());
    assert_eq!(body["tools"].as_array().unwrap().len(), 0);
}

#[test]
fn build_codex_request_tool_with_empty_call_id_skipped() {
    let request = json!({
        "model": "gpt-5",
        "messages": [
            { "role": "user", "content": "call the tool" },
            { "role": "tool", "tool_call_id": "", "content": "orphan result" },
        ],
    });
    let body = build_codex_request_body(&request);
    let input = body["input"].as_array().unwrap();
    assert!(
        input
            .iter()
            .all(|m| m["type"] != json!("function_call_output")),
        "tool with empty call_id should be skipped",
    );
}

#[test]
fn build_codex_request_assistant_empty_content_with_tool_calls() {
    let request = json!({
        "model": "gpt-5",
        "messages": [
            { "role": "user", "content": "call it" },
            {
                "role": "assistant",
                "content": "",
                "tool_calls": [
                    { "id": "call_1", "function": { "name": "run", "arguments": "{}" } },
                ],
            },
        ],
    });
    let body = build_codex_request_body(&request);
    let input = body["input"].as_array().unwrap();
    // empty string content should not produce output_text
    let has_output_text = input.iter().any(|m| {
        m["role"] == json!("assistant") && m["content"].as_array().is_some_and(|c| !c.is_empty())
    });
    assert!(
        !has_output_text,
        "empty string content should not produce output_text"
    );
    let fc = input.iter().find(|m| m["type"] == json!("function_call"));
    assert!(fc.is_some(), "function_call should be present");
}

#[test]
fn build_codex_request_system_message_content_array() {
    let request = json!({
        "model": "gpt-5",
        "messages": [
            {
                "role": "system",
                "content": [
                    { "type": "text", "text": "Multi-part" },
                    { "type": "text", "text": "system prompt" },
                ],
            },
            { "role": "user", "content": "hi" },
        ],
    });
    let body = build_codex_request_body(&request);
    let input = body["input"].as_array().unwrap();
    // Developer message should have concatenated system text.
    // input[0] = greeting developer, input[1] = system developer
    let dev = input
        .iter()
        .find(|m| {
            m["role"] == json!("developer")
                && m.get("content")
                    .and_then(|c| c.as_array())
                    .is_some_and(|c| {
                        c.first()
                            .and_then(|item| item["text"].as_str())
                            .is_some_and(|t| t.contains("Multi-part"))
                    })
        })
        .unwrap();
    let text = dev["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Multi-part"), "should contain first part");
    assert!(text.contains("system prompt"), "should contain second part");
}

#[test]
fn build_codex_request_model_defaults_to_gpt5() {
    let request = json!({ "messages": [{ "role": "user", "content": "hi" }] });
    let body = build_codex_request_body(&request);
    assert_eq!(body["model"], json!("gpt-5"));
}

#[test]
fn build_codex_request_prompt_cache_key_deterministic() {
    let r1 = json!({
        "model": "gpt-5",
        "messages": [{ "role": "user", "content": "hello" }],
    });
    let r2 = json!({
        "model": "gpt-5",
        "messages": [{ "role": "user", "content": "hello" }],
    });
    let b1 = build_codex_request_body(&r1);
    let b2 = build_codex_request_body(&r2);
    assert_eq!(b1["prompt_cache_key"], b2["prompt_cache_key"]);
}

// ── Golden cache-key cross-check against Go ─────────────────────────

#[test]
fn cache_key_golden_case_0_basic() {
    assert_eq!(
        derive_prompt_cache_key("gpt-5", "You are helpful", "Hello world"),
        "cbe62c8f-af81-5f74-b790-bfc7ed54a652"
    );
}

#[test]
fn cache_key_golden_case_1_empty_instructions() {
    assert_eq!(
        derive_prompt_cache_key("gpt-5.2-codex", "", "Write a function"),
        "bfedab42-f85c-5744-a13c-892536caf7de"
    );
}

#[test]
fn cache_key_golden_case_2_html_chars() {
    assert_eq!(
        derive_prompt_cache_key("gpt-5", "System prompt with <html> & stuff", "What's up?"),
        "fe77bbea-9c3f-51f3-b400-247fd48565fd"
    );
}

#[test]
fn cache_key_golden_case_3_all_empty() {
    assert_eq!(derive_prompt_cache_key("", "", ""), "");
}

#[test]
fn cache_key_golden_case_4_multiline() {
    assert_eq!(
        derive_prompt_cache_key(
            "gpt-5.1-codex-max",
            "Multiple\nlines\nof\ninstructions",
            "First user text"
        ),
        "525b7dac-915e-569e-8f68-bdb832259f87"
    );
}

// ── /v1/responses whitelist (jmmaloney4/codex-proxy-rs#19) ────────────

/// The whitelist as pinned by `src/request.rs::CODEX_RESPONSES_KEYS`,
/// duplicated here on purpose: this module is the drift guard, so an edit to
/// either spelling must fail a test until both move together.
const PINNED_RESPONSES_WHITELIST: [&str; 11] = [
    "model",
    "instructions",
    "store",
    "stream",
    "input",
    "tools",
    "tool_choice",
    "parallel_tool_calls",
    "reasoning",
    "include",
    "prompt_cache_key",
];

#[test]
fn responses_whitelist_matches_chat_path_key_set() {
    // The whitelist is defined as "the key set build_codex_request_body
    // emits" — the backend's proven accept-list. Two assertions close the
    // loop completely: the const equals this module's pinned copy, and the
    // chat path's emitted keys equal that copy too — so const, pinned copy,
    // and proven surface cannot silently diverge in any direction.
    assert_eq!(
        codex_proxy_rs::request::CODEX_RESPONSES_KEYS,
        PINNED_RESPONSES_WHITELIST,
        "CODEX_RESPONSES_KEYS and its pinned test copy diverged"
    );

    let request = json!({
        "model": "gpt-5",
        "messages": [{ "role": "user", "content": "hello" }],
        "tools": [
            { "type": "function", "name": "get_weather",
              "parameters": { "type": "object", "properties": {} } }
        ],
        "tool_choice": "auto",
        "parallel_tool_calls": false,
        "reasoning_effort": "high",
    });
    let chat_body = build_codex_request_body(&request);
    let mut chat_keys: Vec<&str> = chat_body
        .as_object()
        .unwrap()
        .keys()
        .map(|k| k.as_str())
        .collect();
    chat_keys.sort_unstable();
    let mut pinned: Vec<&str> = PINNED_RESPONSES_WHITELIST.to_vec();
    pinned.sort_unstable();
    assert_eq!(chat_keys, pinned);
}

#[test]
fn responses_whitelist_strips_unknown_client_params() {
    // Full-parameter outbound shape captured empirically from LiteLLM
    // 1.83.0's Anthropic-Messages -> Responses bridge (spike evidence on
    // jmmaloney4/codex-proxy-rs#19): the bridge emits at most `model, input,
    // instructions, max_output_tokens, reasoning{effort}, stream,
    // temperature, tool_choice, tools, user`. `user` is rejected by the
    // backend (garden#2150); `temperature` / `max_output_tokens` are not
    // honored for gpt-5.x reasoning models — the whitelist drops all three
    // by construction instead of a delete-list learning them one mirrored
    // 400 at a time. `safety_identifier`, `metadata`, and `text` were never
    // bridge fields; they are here to prove unknown keys cannot survive.
    let mut body = json!({
        "model": "gpt-5",
        "instructions": "captured bridge instructions",
        "input": [
            { "role": "user", "content": [{ "type": "input_text", "text": "spike probe" }] }
        ],
        "max_output_tokens": 2048,
        "reasoning": { "effort": "minimal" },
        "stream": true,
        "temperature": 1,
        "tool_choice": { "type": "auto" },
        "tools": [
            { "type": "function", "name": "get_weather",
              "parameters": { "type": "object", "properties": {} } }
        ],
        "user": "user_acct_8817c26019484c2b9f5e7d3a1b6c8d0e_outer_scope_padding_t",
        "safety_identifier": "operator-id",
        "metadata": { "user_id": "operator-id" },
        "text": { "verbosity": "low" },
    });
    // "minimal" is what `resolve_reasoning_effort` extracts from the nested
    // `reasoning.effort` above — the handler passes it in as the param.
    let (_m, _e) = transform_responses_request_body(&mut body, "gpt-5", "minimal");

    let out = body.as_object().unwrap();
    let mut out_keys: Vec<&str> = out.keys().map(|k| k.as_str()).collect();
    out_keys.sort_unstable();
    let mut pinned: Vec<&str> = PINNED_RESPONSES_WHITELIST.to_vec();
    pinned.sort_unstable();
    assert_eq!(out_keys, pinned);

    for dropped in [
        "user",
        "temperature",
        "max_output_tokens",
        "safety_identifier",
        "metadata",
        "text",
    ] {
        assert!(out.get(dropped).is_none(), "{dropped} should be stripped");
    }
    // Bridge-dependent pass-throughs survive the whitelist intact.
    assert_eq!(out["tool_choice"], json!({ "type": "auto" }));
    assert_eq!(out["reasoning"]["effort"], json!("minimal"));
    assert_eq!(out["stream"], json!(true));
    assert_eq!(out["store"], json!(false));
}

#[test]
fn responses_temperature_is_deliberately_stripped() {
    // Recorded decision (jmmaloney4/codex-proxy-rs#19): LiteLLM's bridge
    // forwards `temperature` on the captured outbound shape, but gpt-5.x
    // reasoning models do not honor it, and whether the Codex backend
    // accepts it is unproven. Stripping is intended behavior, pinned here so
    // it reads as a decision rather than an accident.
    let mut body = json!({
        "instructions": "test",
        "input": [],
        "temperature": 0.2,
    });
    let (_m, _e) = transform_responses_request_body(&mut body, "gpt-5", "");
    assert!(body.get("temperature").is_none());
}

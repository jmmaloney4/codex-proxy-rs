//! Characterization tests for the `conversation-identity` capability (#39):
//! how the proxy names a conversation, from an explicit header or from the
//! head of the request, for both request shapes. Part of the recovered
//! baseline `recover-conversation-identity`.

use axum::http::{HeaderMap, HeaderName, HeaderValue};
use codex_proxy_rs::conversation::{KeySource, resolve_conversation_key};
use codex_proxy_rs::request::derive_prompt_cache_key;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
    let mut h = HeaderMap::new();
    for (k, v) in pairs {
        h.insert(
            HeaderName::from_static(k),
            HeaderValue::from_str(v).unwrap(),
        );
    }
    h
}

fn key(headers: &HeaderMap, body: &Value) -> Option<String> {
    resolve_conversation_key(headers, body).map(|k| k.key)
}

fn source(headers: &HeaderMap, body: &Value) -> Option<KeySource> {
    resolve_conversation_key(headers, body).map(|k| k.source)
}

/// A chat-completions body: one system message, then `turns` user messages
/// whose first is `first_user`.
fn chat(model: &str, system: &str, first_user: &str, extra_turns: usize) -> Value {
    let mut messages = vec![
        json!({"role": "system", "content": system}),
        json!({"role": "user", "content": first_user}),
    ];
    for n in 0..extra_turns {
        messages.push(json!({"role": "assistant", "content": format!("answer {n}")}));
        messages.push(json!({"role": "user", "content": format!("follow-up {n}")}));
    }
    json!({"model": model, "messages": messages})
}

/// A Responses-shaped body: one user message in `input`.
fn responses(first_user: &str) -> Value {
    json!({
        "model": "gpt-5.4",
        "input": [
            {"role": "user", "content": [{"type": "input_text", "text": first_user}]},
        ],
    })
}

fn none() -> HeaderMap {
    HeaderMap::new()
}

// ---- the explicit header -------------------------------------------------------

#[test]
fn a_valid_explicit_header_is_the_identity_trimmed() {
    let k = resolve_conversation_key(
        &headers(&[("x-conversation-id", "  wp2-conversation-17  ")]),
        &chat("gpt-5.4", "sys", "hi", 0),
    )
    .expect("resolves");
    assert_eq!(k.key, "wp2-conversation-17");
    assert_eq!(k.source, KeySource::Explicit);
}

#[test]
fn an_explicit_header_wins_over_the_head() {
    // Whatever the head is, the header names the conversation.
    let a = key(
        &headers(&[("x-conversation-id", "wp2-conversation-17")]),
        &chat("gpt-5.4", "sys", "one head", 0),
    );
    let b = key(
        &headers(&[("x-conversation-id", "wp2-conversation-17")]),
        &chat("gpt-5.9", "other", "another head", 3),
    );
    assert_eq!(a, b);
}

#[test]
fn an_explicit_header_that_is_blank_or_too_long_is_ignored() {
    let big = format!("x{}", "y".repeat(256));
    for value in ["   ", big.as_str()] {
        let k = resolve_conversation_key(
            &headers(&[("x-conversation-id", value)]),
            &chat("gpt-5.4", "sys", "hi", 0),
        )
        .expect("falls through to the head");
        assert_eq!(k.source, KeySource::HeadHash, "{value:?}");
        assert_ne!(k.key, value.trim(), "{value:?}");
    }
    // The bound is inclusive: 256 bytes is accepted.
    let exact = "z".repeat(256);
    let k = resolve_conversation_key(
        &headers(&[("x-conversation-id", exact.as_str())]),
        &chat("gpt-5.4", "sys", "hi", 0),
    )
    .expect("resolves");
    assert_eq!(
        (k.key.as_str(), k.source),
        (exact.as_str(), KeySource::Explicit)
    );
}

#[test]
fn an_explicit_header_with_a_control_character_is_ignored() {
    // A tab is the one control character an HTTP header value can carry to
    // this code; anything else is refused by the header parser itself.
    let k = resolve_conversation_key(
        &headers(&[("x-conversation-id", "wp2\ttabbed")]),
        &chat("gpt-5.4", "sys", "hi", 0),
    )
    .expect("falls through to the head");
    assert_eq!(k.source, KeySource::HeadHash);
}

#[test]
fn an_explicit_header_that_is_not_text_is_ignored() {
    // Bytes above 0x7F are legal in a header value but are not a UTF-8 string.
    let mut h = HeaderMap::new();
    h.insert(
        HeaderName::from_static("x-conversation-id"),
        HeaderValue::from_bytes(&[0xff, 0xfe]).unwrap(),
    );
    let k = resolve_conversation_key(&h, &chat("gpt-5.4", "sys", "hi", 0))
        .expect("falls through to the head");
    assert_eq!(k.source, KeySource::HeadHash);
}

// ---- the derived identity ------------------------------------------------------

#[test]
fn the_identity_survives_appended_turns_and_follows_the_head() {
    let two = key(&none(), &chat("gpt-5.4", "sys", "hello", 0));
    let many = key(&none(), &chat("gpt-5.4", "sys", "hello", 20));
    assert_eq!(two, many, "later turns do not change the identity");

    // The head is both the system instructions and the first user message.
    assert_ne!(
        key(&none(), &chat("gpt-5.4", "other system", "hello", 0)),
        two
    );
    assert_ne!(key(&none(), &chat("gpt-5.4", "sys", "goodbye", 0)), two);
}

#[test]
fn every_system_message_is_part_of_the_head() {
    let one = json!({"model": "m", "messages": [
        {"role": "system", "content": "first system"},
        {"role": "user", "content": "hello"},
    ]});
    let two = json!({"model": "m", "messages": [
        {"role": "system", "content": "first system"},
        {"role": "system", "content": "second system"},
        {"role": "user", "content": "hello"},
    ]});
    assert_ne!(key(&none(), &one), key(&none(), &two));

    // Control: a message that is not a system message does not shape the head,
    // so this pair must agree. Without it the test above holds whether or not
    // the role filter is applied — every message would be in the head either
    // way, and adding one changes the key.
    let later_turn = json!({"model": "m", "messages": [
        {"role": "system", "content": "first system"},
        {"role": "user", "content": "hello"},
        {"role": "user", "content": "a later turn"},
    ]});
    assert_eq!(
        key(&none(), &one),
        key(&none(), &later_turn),
        "a later non-system message is not part of the head"
    );
}

#[test]
fn the_prompt_cache_key_depends_on_the_model_and_the_identity_does_not() {
    let a = chat("gpt-5.4", "sys", "hello", 0);
    let b = chat("gpt-5.2-codex", "sys", "hello", 0);
    assert_eq!(
        key(&none(), &a),
        key(&none(), &b),
        "identity survives a model change"
    );
    assert_eq!(source(&none(), &a), Some(KeySource::HeadHash));

    let cache_a = derive_prompt_cache_key("gpt-5.4", "sys", "hello");
    let cache_b = derive_prompt_cache_key("gpt-5.2-codex", "sys", "hello");
    assert_ne!(
        cache_a, cache_b,
        "control: the cache key does follow the model"
    );
    assert_ne!(
        key(&none(), &a).as_deref(),
        Some(cache_a.as_str()),
        "the two keys differ"
    );
}

#[test]
fn without_a_header_and_without_a_head_there_is_no_identity() {
    let empty = json!({"model": "gpt-5.4", "messages": []});
    assert_eq!(resolve_conversation_key(&none(), &empty), None);

    // A system message alone is a usable head.
    let system_only =
        json!({"model": "gpt-5.4", "messages": [{"role": "system", "content": "sys"}]});
    assert_eq!(source(&none(), &system_only), Some(KeySource::HeadHash));
}

#[test]
fn the_user_field_is_not_an_identity() {
    let mut r = chat("gpt-5.4", "sys", "hello", 0);
    r["user"] = json!("wp2-end-user");
    let k = resolve_conversation_key(&none(), &r).expect("resolves from the head");
    assert_eq!(k.source, KeySource::HeadHash);
    assert_ne!(k.key, "wp2-end-user");

    // Control: the same head without the field gives the same identity.
    assert_eq!(
        Some(k.key),
        key(&none(), &chat("gpt-5.4", "sys", "hello", 0))
    );
}

// ---- the Responses request shape -----------------------------------------------

#[test]
fn a_responses_request_gets_an_identity_from_its_first_user_message() {
    let a = resolve_conversation_key(&none(), &responses("hello")).expect("resolves");
    assert_eq!(a.source, KeySource::HeadHash);
    assert_eq!(Some(a.key.clone()), key(&none(), &responses("hello")));
    assert_ne!(Some(a.key.clone()), key(&none(), &responses("different")));

    // Later items in `input` do not change it.
    let mut longer = responses("hello");
    longer["input"]
        .as_array_mut()
        .unwrap()
        .push(json!({"role": "assistant", "content": [{"type": "output_text", "text": "answer"}]}));
    assert_eq!(Some(a.key), key(&none(), &longer));
}

#[test]
fn a_string_input_without_a_header_has_no_identity() {
    let r = json!({"model": "gpt-5.4", "input": "hello"});
    assert_eq!(resolve_conversation_key(&none(), &r), None);
}

// ---- behavior recorded for the decision register, not requirements -------------
//
// Two facts about the Responses shape that no document decides. See the
// register in openspec/changes/recover-conversation-identity/design.md.
// Cited by no scenario.

#[test]
fn observation_system_items_in_a_responses_input_do_not_shape_the_identity() {
    let mut with_system = responses("hello");
    with_system["input"].as_array_mut().unwrap().insert(
        0,
        json!({"role": "system", "content": [{"type": "input_text", "text": "be terse"}]}),
    );
    let mut with_other = with_system.clone();
    with_other["input"][0]["content"][0]["text"] = json!("be verbose");
    assert_eq!(
        key(&none(), &with_system),
        key(&none(), &responses("hello"))
    );
    assert_eq!(key(&none(), &with_system), key(&none(), &with_other));
}

#[test]
fn observation_the_two_request_shapes_do_not_share_an_identity_for_the_same_words() {
    // Instructions are read from `messages` only, so the same system and
    // first-user words give one identity in chat shape and another in
    // Responses shape.
    let chat_shaped = chat("gpt-5.4", "sys", "hello", 0);
    let mut responses_shaped = responses("hello");
    responses_shaped["input"].as_array_mut().unwrap().insert(
        0,
        json!({"role": "system", "content": [{"type": "input_text", "text": "sys"}]}),
    );
    assert_ne!(key(&none(), &chat_shaped), key(&none(), &responses_shaped));
}

#[test]
fn observation_surrounding_whitespace_on_the_head_is_ignored() {
    let padded = json!({"model": "gpt-5.4", "messages": [
        {"role": "system", "content": "  sys  "},
        {"role": "user", "content": "\n hello \t"},
    ]});
    assert_eq!(
        key(&none(), &padded),
        key(&none(), &chat("gpt-5.4", "sys", "hello", 0))
    );
}

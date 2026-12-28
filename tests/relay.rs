use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use codex_proxy_rs::relay::{
    RelayConfig, RelayError, pass_through_sse_stream, rewrite_sse_stream,
    rewrite_sse_stream_with_callback,
};
use codex_proxy_rs::transform::TransformResult;
use pretty_assertions::assert_eq;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};

// ---- helpers ---------------------------------------------------------------

/// Run the rewrite relay over a static upstream byte slice, collecting the
/// full downstream output.
async fn run_rewrite(input: &[u8]) -> (String, Result<(), RelayError>) {
    let mut output: Vec<u8> = Vec::new();
    let result = rewrite_sse_stream(input, &mut output, "gpt-5", &RelayConfig::default()).await;
    (String::from_utf8(output).expect("valid utf8"), result)
}

async fn run_pass_through(input: &[u8]) -> (String, Result<(), RelayError>) {
    let mut output: Vec<u8> = Vec::new();
    let result = pass_through_sse_stream(input, &mut output, &RelayConfig::default()).await;
    (String::from_utf8(output).expect("valid utf8"), result)
}

/// Split downstream output into SSE frames (on the blank-line separator).
fn frames(output: &str) -> Vec<&str> {
    output.split("\n\n").filter(|f| !f.is_empty()).collect()
}

/// Parse the JSON payload of a `data: ` frame.
fn frame_json(frame: &str) -> Value {
    let payload = frame.strip_prefix("data: ").expect("data frame");
    serde_json::from_str(payload).expect("valid json frame")
}

const CREATED: &str =
    r#"{"type":"response.created","sequence_number":0,"response":{"id":"resp_123"}}"#;
const TEXT_DELTA: &str = r#"{"type":"response.output_text.delta","sequence_number":80,"item_id":"msg_123","output_index":1,"content_index":0,"delta":"Hello"}"#;
const COMPLETED: &str = r#"{"type":"response.completed","sequence_number":99,"response":{"usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15}}}"#;

fn sse(events: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for event in events {
        out.extend_from_slice(b"data: ");
        out.extend_from_slice(event.as_bytes());
        out.extend_from_slice(b"\n\n");
    }
    out
}

// ---- rewrite relay: framing + termination ----------------------------------

#[tokio::test]
async fn rewrite_happy_path_ends_with_done_sentinel() {
    let input = sse(&[CREATED, TEXT_DELTA, COMPLETED, "[DONE]"]);
    let (output, result) = run_rewrite(&input).await;
    result.expect("relay succeeds");

    let frames = frames(&output);
    // role chunk + content chunk + finish chunk + usage chunk + [DONE]
    assert_eq!(*frames.last().unwrap(), "data: [DONE]");
    let role = frame_json(frames[0]);
    assert_eq!(role["choices"][0]["delta"]["role"], "assistant");
    assert_eq!(role["id"], "chatcmpl-resp_123");
    let content = frame_json(frames[1]);
    assert_eq!(content["choices"][0]["delta"]["content"], "Hello");
    assert_eq!(content["object"], "chat.completion.chunk");
}

#[tokio::test]
async fn rewrite_ends_cleanly_when_the_upstream_closes_after_the_answer_is_complete() {
    // The upstream omits its sentinel after the completing event. The client
    // needs nothing but ours (garden#796).
    let input = sse(&[CREATED, TEXT_DELTA, COMPLETED]);
    let (output, result) = run_rewrite(&input).await;
    result.expect("relay succeeds");

    let frames = frames(&output);
    // role chunk + content chunk + finish chunk + [DONE]
    assert_eq!(frames.len(), 4, "output: {output}");
    assert_eq!(frame_json(frames[2])["choices"][0]["finish_reason"], "stop");
    assert_eq!(frames[3], "data: [DONE]");
    assert!(!output.contains(r#""error""#), "output: {output}");
}

#[tokio::test]
async fn rewrite_reports_an_upstream_that_stops_before_the_answer_is_complete() {
    // #44. The upstream closes cleanly after a delta, with no completing event
    // and no sentinel. Before the fix the client got the sentinel and nothing
    // else, so one waiting only for the sentinel read a cut-short answer as a
    // complete one.
    let input = sse(&[CREATED, TEXT_DELTA]);
    let (output, result) = run_rewrite(&input).await;
    let err = result.expect_err("the upstream stopped early");
    assert!(
        matches!(&err, RelayError::UpstreamRead(e) if e.kind() == std::io::ErrorKind::UnexpectedEof),
        "{err}"
    );

    let frames = frames(&output);
    assert_eq!(frames.len(), 4, "output: {output}");
    // What the client had already received stays.
    assert_eq!(
        frame_json(frames[0])["choices"][0]["delta"]["role"],
        "assistant"
    );
    assert_eq!(
        frame_json(frames[1])["choices"][0]["delta"]["content"],
        "Hello"
    );
    assert!(stream_error(&output).starts_with("stream error: "));
    assert_eq!(frames[3], "data: [DONE]");
}

#[tokio::test]
async fn rewrite_reports_an_empty_upstream() {
    // An event stream with no event in it is an answer that never arrived.
    let (output, result) = run_rewrite(b"").await;
    let err = result.expect_err("the upstream stopped early");
    assert!(
        matches!(&err, RelayError::UpstreamRead(e) if e.kind() == std::io::ErrorKind::UnexpectedEof),
        "{err}"
    );
    let frames = frames(&output);
    assert_eq!(frames.len(), 2, "output: {output}");
    // The one place the message text is pinned. #48 proposes to say which of
    // the ways an answer can stop short happened; whoever does it must update
    // this assertion with the message.
    assert_eq!(
        stream_error(&output),
        "stream error: upstream closed the stream before the answer was complete"
    );
    assert_eq!(frames[1], "data: [DONE]");
}

#[tokio::test]
async fn rewrite_invalid_json_emits_error_event_then_done() {
    // ADR 002 §3: error event + sentinel, and the error is surfaced.
    let input = b"data: {not json\n\n";
    let (output, result) = run_rewrite(input).await;
    assert!(matches!(result, Err(RelayError::Transform(_))));

    let frames = frames(&output);
    assert_eq!(frames.len(), 2);
    let error = frame_json(frames[0]);
    let message = error["error"].as_str().expect("error message");
    assert!(message.starts_with("stream error: "), "message: {message}");
    assert_eq!(frames[1], "data: [DONE]");
}

#[tokio::test]
async fn rewrite_ends_cleanly_when_the_upstream_sends_the_sentinel() {
    // Divergence from Go (documented in the module docs): nothing is relayed
    // after [DONE] — it is always the final frame. The upstream's own sentinel
    // ends the stream cleanly even when no completing event came before it:
    // the upstream said it was done.
    let input = sse(&[CREATED, "[DONE]", TEXT_DELTA]);
    let (output, result) = run_rewrite(&input).await;
    result.expect("relay succeeds");
    assert_eq!(output, "data: [DONE]\n\n");
}

// ---- rewrite relay: OpenAI-chunk pass-through -------------------------------

#[tokio::test]
async fn rewrite_passes_through_openai_chunks_unchanged() {
    // A chunk that carries a finish reason completes the answer, so the
    // upstream may then close without a sentinel.
    let chunk = r#"{"object":"chat.completion.chunk","id":"chatcmpl-x","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#;
    let input = sse(&[chunk]);
    let (output, result) = run_rewrite(&input).await;
    result.expect("relay succeeds");

    let frames = frames(&output);
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0], format!("data: {chunk}"));
    assert_eq!(frames[1], "data: [DONE]");
}

#[tokio::test]
async fn rewrite_passes_through_a_chunk_with_an_unknown_type() {
    // A chunk that carries a `type` the transformer does not know is swallowed
    // by it, then relayed unchanged (Go parity). Its finish reason still
    // completes the answer, so the upstream may close without a sentinel.
    let chunk = r#"{"type":"response.something.else","object":"chat.completion.chunk","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#;
    let input = sse(&[chunk]);
    let (output, result) = run_rewrite(&input).await;
    result.expect("relay succeeds");

    let frames = frames(&output);
    assert_eq!(frames.len(), 2, "output: {output}");
    assert_eq!(frames[0], format!("data: {chunk}"));
    assert_eq!(frames[1], "data: [DONE]");
}

#[tokio::test]
async fn rewrite_reports_a_passed_through_chunk_whose_finish_reason_is_empty() {
    // A chunk that carries a finish reason which says nothing. Only a
    // non-empty string completes the answer, so a malformed upstream cannot
    // make a cut-short stream look complete with an empty reason.
    let chunk = r#"{"object":"chat.completion.chunk","id":"chatcmpl-x","choices":[{"index":0,"delta":{},"finish_reason":""}]}"#;
    let input = sse(&[chunk]);
    let (output, result) = run_rewrite(&input).await;
    assert!(result.is_err(), "the upstream stopped early");

    let frames = frames(&output);
    assert_eq!(frames.len(), 3, "output: {output}");
    assert_eq!(frames[0], format!("data: {chunk}"));
    assert!(stream_error(&output).starts_with("stream error: "));
    assert_eq!(frames[2], "data: [DONE]");
}

#[tokio::test]
async fn rewrite_reports_a_passed_through_chunk_whose_choices_are_empty() {
    // The `stream_options.include_usage` shape: a chunk with no choices. Its
    // reason, when the stream has one, is on an earlier chunk; on its own it
    // completes nothing.
    let chunk = r#"{"object":"chat.completion.chunk","id":"chatcmpl-x","choices":[],"usage":{"prompt_tokens":3,"completion_tokens":2}}"#;
    let input = sse(&[chunk]);
    let (output, result) = run_rewrite(&input).await;
    assert!(result.is_err(), "the upstream stopped early");

    let frames = frames(&output);
    assert_eq!(frames.len(), 3, "output: {output}");
    assert_eq!(frames[0], format!("data: {chunk}"));
    assert!(stream_error(&output).starts_with("stream error: "));
    assert_eq!(frames[2], "data: [DONE]");
}

#[tokio::test]
async fn rewrite_reports_a_passed_through_stream_cut_before_its_finish_chunk() {
    // The same rule for chunks the relay passes through: without a finish
    // reason the answer is not complete.
    let chunk = r#"{"object":"chat.completion.chunk","id":"chatcmpl-x","choices":[{"index":0,"delta":{"content":"Hi"},"finish_reason":null}]}"#;
    let input = sse(&[chunk]);
    let (output, result) = run_rewrite(&input).await;
    assert!(result.is_err(), "the upstream stopped early");

    let frames = frames(&output);
    assert_eq!(frames.len(), 3, "output: {output}");
    assert_eq!(frames[0], format!("data: {chunk}"));
    assert!(stream_error(&output).starts_with("stream error: "));
    assert_eq!(frames[2], "data: [DONE]");
}

#[tokio::test]
async fn rewrite_reports_a_later_answer_cut_short_after_an_earlier_one_completed() {
    // A completing event completes one answer. A second answer that begins in
    // the same stream and stops early is still reported.
    let input = sse(&[CREATED, TEXT_DELTA, COMPLETED, CREATED, TEXT_DELTA]);
    let (output, result) = run_rewrite(&input).await;
    assert!(result.is_err(), "the second answer stopped early");
    let frames = frames(&output);
    // First answer: role + content + finish. Second: role + content, cut short.
    assert_eq!(frames.len(), 7, "output: {output}");
    assert_eq!(frame_json(frames[2])["choices"][0]["finish_reason"], "stop");
    assert_eq!(
        frame_json(frames[4])["choices"][0]["delta"]["content"],
        "Hello"
    );
    assert!(stream_error(&output).starts_with("stream error: "));
    assert_eq!(frames[6], "data: [DONE]");
}

#[tokio::test]
async fn rewrite_reports_a_failed_answer_rather_than_a_complete_one() {
    // `response.failed` is how the upstream says the answer failed. The
    // transformer emits nothing for it, so the stream ends as one that stopped
    // early: with a stream error event, not as a complete answer.
    let failed = r#"{"type":"response.failed","sequence_number":99,"response":{"error":{"code":"server_error","message":"boom"}}}"#;
    let input = sse(&[CREATED, failed]);
    let (output, result) = run_rewrite(&input).await;
    assert!(result.is_err(), "the answer failed");
    let frames = frames(&output);
    assert_eq!(frames.len(), 2, "output: {output}");
    assert!(stream_error(&output).starts_with("stream error: "));
    assert_eq!(frames[1], "data: [DONE]");
}

#[tokio::test]
async fn rewrite_ignores_typeless_non_chunk_json() {
    // Go parity: valid JSON without a `type` is an unknown event — swallowed,
    // not an error. A completing event follows so that the test is about that,
    // not about the stream ending early.
    let input = sse(&[r#"{"object":"something.else","x":1}"#, COMPLETED]);
    let (output, result) = run_rewrite(&input).await;
    result.expect("relay succeeds");
    assert!(!output.contains(r#""error""#), "output: {output}");
    assert_eq!(
        content_values(&output),
        Vec::<String>::new(),
        "output: {output}"
    );
    assert_sentinel_last(&output);
}

// ---- rewrite relay: SSE framing edge cases ----------------------------------

#[tokio::test]
async fn rewrite_handles_crlf_comments_and_multiline_data() {
    let mut input = Vec::new();
    // CRLF line endings, an SSE comment, and a multi-line data event whose
    // joined payload is a single JSON document.
    input.extend_from_slice(b": upstream comment\r\n");
    input.extend_from_slice(b"data: {\"type\":\"response.created\",\r\n");
    input.extend_from_slice(b"data: \"response\":{\"id\":\"resp_9\"}}\r\n");
    input.extend_from_slice(b"\r\n");
    input.extend_from_slice(b"data: [DONE]\r\n\r\n");

    let (output, result) = run_rewrite(&input).await;
    result.expect("relay succeeds");
    assert_eq!(output, "data: [DONE]\n\n");
}

#[tokio::test]
async fn rewrite_flushes_trailing_event_without_blank_line() {
    // No terminating blank line after the final event, no trailing newline.
    let input = b"data: [DONE]";
    let (output, result) = run_rewrite(input).await;
    result.expect("relay succeeds");
    assert_eq!(output, "data: [DONE]\n\n");
}

#[tokio::test]
async fn rewrite_has_no_token_size_cap() {
    // ADR 002 §4: Go's bufio.Scanner capped tokens at 10MB. Build a single
    // 11MB delta event and ensure it relays.
    let big = "x".repeat(11 * 1024 * 1024);
    let event =
        format!(r#"{{"type":"response.output_text.delta","sequence_number":1,"delta":"{big}"}}"#);
    let input = sse(&[CREATED, &event, "[DONE]"]);
    let (output, result) = run_rewrite(&input).await;
    result.expect("relay succeeds");
    assert!(output.contains(&big));
    assert!(output.ends_with("data: [DONE]\n\n"));
}

// ---- rewrite relay: callback -------------------------------------------------

#[tokio::test]
async fn rewrite_callback_observes_each_event() {
    let input = sse(&[CREATED, TEXT_DELTA, "[DONE]"]);
    let mut seen: Vec<(Vec<u8>, &'static str)> = Vec::new();
    let mut output: Vec<u8> = Vec::new();
    rewrite_sse_stream_with_callback(
        input.as_slice(),
        &mut output,
        "gpt-5",
        &RelayConfig::default(),
        |raw, result| {
            let kind = match result {
                TransformResult::Emitted(_) => "emitted",
                TransformResult::Swallowed => "swallowed",
                TransformResult::Done => "done",
            };
            seen.push((raw.to_vec(), kind));
        },
    )
    .await
    .expect("relay succeeds");

    let kinds: Vec<&str> = seen.iter().map(|(_, k)| *k).collect();
    assert_eq!(kinds, vec!["swallowed", "emitted", "done"]);
    assert_eq!(seen[0].0, CREATED.as_bytes());
}

// ---- rewrite relay: keepalive -------------------------------------------------

#[tokio::test(start_paused = true)]
async fn rewrite_emits_keepalive_when_upstream_is_silent() {
    // garden#803: silent upstream must not look idle downstream. With the
    // paused clock, the runtime auto-advances to the keepalive deadline as
    // soon as every task is blocked.
    let (mut upstream_tx, upstream_rx) = tokio::io::duplex(64 * 1024);
    let (downstream_tx, mut downstream_rx) = tokio::io::duplex(64 * 1024);

    let relay = tokio::spawn(async move {
        rewrite_sse_stream(
            BufReader::new(upstream_rx),
            downstream_tx,
            "gpt-5",
            &RelayConfig {
                keepalive_interval: Duration::from_secs(15),
            },
        )
        .await
    });

    // Nothing sent upstream: the first downstream bytes must be a keepalive.
    let mut buf = [0u8; 16];
    let n = downstream_rx.read(&mut buf).await.expect("read keepalive");
    assert_eq!(&buf[..n], b": ping\n\n");

    // End the stream and confirm the sentinel still arrives.
    upstream_tx
        .write_all(b"data: [DONE]\n\n")
        .await
        .expect("write done");
    drop(upstream_tx);

    let mut rest = String::new();
    downstream_rx
        .read_to_string(&mut rest)
        .await
        .expect("read rest");
    assert_eq!(rest, "data: [DONE]\n\n");
    relay.await.expect("join").expect("relay succeeds");
}

#[tokio::test(start_paused = true)]
async fn rewrite_does_not_keepalive_while_actively_streaming() {
    // All events are immediately available, so the idle deadline never wins.
    let input = sse(&[CREATED, TEXT_DELTA, COMPLETED, "[DONE]"]);
    let (output, result) = run_rewrite(&input).await;
    result.expect("relay succeeds");
    assert!(!output.contains(": ping"), "output: {output}");
}

// ---- pass-through relay --------------------------------------------------------

#[tokio::test]
async fn pass_through_copies_events_verbatim() {
    let input = sse(&[CREATED, COMPLETED]);
    let (output, result) = run_pass_through(&input).await;
    result.expect("relay succeeds");

    let frames = frames(&output);
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0], format!("data: {CREATED}"));
    assert_eq!(frames[1], format!("data: {COMPLETED}"));
}

#[tokio::test]
async fn pass_through_relays_done_but_does_not_inject_it() {
    // Responses-API streams have no [DONE] sentinel: it is relayed when
    // upstream sends it, never injected at EOF.
    let (output, result) = run_pass_through(&sse(&[CREATED])).await;
    result.expect("relay succeeds");
    assert!(!output.contains("[DONE]"), "output: {output}");

    let (output, result) = run_pass_through(&sse(&[CREATED, "[DONE]"])).await;
    result.expect("relay succeeds");
    assert!(output.ends_with("data: [DONE]\n\n"), "output: {output}");
}

#[tokio::test]
async fn pass_through_reconstructs_multiline_events_with_per_line_data_prefix() {
    // A multi-line event must come back out as multiple `data:` lines in ONE
    // event (clients rejoin with \n) — not a single `data: ` prefix with a
    // raw embedded newline, which corrupts SSE framing (Go's behavior).
    let input = b"data: first\ndata: second\n\n";
    let (output, result) = run_pass_through(input).await;
    result.expect("relay succeeds");
    assert_eq!(output, "data: first\ndata: second\n\n");
}

#[tokio::test(start_paused = true)]
async fn zero_keepalive_interval_disables_pings_without_busy_looping() {
    // A zero interval must not turn the select! loop into a ping flood.
    let (mut upstream_tx, upstream_rx) = tokio::io::duplex(64 * 1024);
    let (downstream_tx, mut downstream_rx) = tokio::io::duplex(64 * 1024);

    let relay = tokio::spawn(async move {
        rewrite_sse_stream(
            BufReader::new(upstream_rx),
            downstream_tx,
            "gpt-5",
            &RelayConfig {
                keepalive_interval: Duration::ZERO,
            },
        )
        .await
    });

    upstream_tx
        .write_all(b"data: [DONE]\n\n")
        .await
        .expect("write done");
    drop(upstream_tx);

    let mut output = String::new();
    downstream_rx
        .read_to_string(&mut output)
        .await
        .expect("read output");
    assert_eq!(output, "data: [DONE]\n\n");
    assert!(!output.contains(": ping"));
    relay.await.expect("join").expect("relay succeeds");
}

#[tokio::test(start_paused = true)]
async fn pass_through_emits_keepalive_when_upstream_is_silent() {
    let (upstream_tx, upstream_rx) = tokio::io::duplex(64 * 1024);
    let (downstream_tx, mut downstream_rx) = tokio::io::duplex(64 * 1024);

    let relay = tokio::spawn(async move {
        pass_through_sse_stream(
            BufReader::new(upstream_rx),
            downstream_tx,
            &RelayConfig::default(),
        )
        .await
    });

    let mut buf = [0u8; 16];
    let n = downstream_rx.read(&mut buf).await.expect("read keepalive");
    assert_eq!(&buf[..n], b": ping\n\n");

    drop(upstream_tx);
    let mut rest = String::new();
    downstream_rx
        .read_to_string(&mut rest)
        .await
        .expect("read rest");
    assert_eq!(rest, "");
    relay.await.expect("join").expect("relay succeeds");
}

// ---- characterization tests added with the streaming-relay baseline ----------
//
// Each test here makes a scenario in openspec/changes/recover-streaming-relay/
// specs/streaming-relay/spec.md checkable that no earlier test checked, or
// shows one of that change's design claims. The evidence table in the change's
// design.md says which test stands for which scenario. None of them changed
// production code.

/// A reader that records, in a flag its creator keeps, when it is dropped.
struct DropFlag<R> {
    inner: R,
    dropped: Arc<AtomicBool>,
}

impl<R> DropFlag<R>
where
    R: tokio::io::AsyncRead + Unpin,
{
    /// Wrap `inner` as a buffered reader the relay takes, and the flag that is
    /// set once the relay has let go of it.
    fn new(inner: R) -> (BufReader<Self>, Arc<AtomicBool>) {
        let dropped = Arc::new(AtomicBool::new(false));
        let reader = Self {
            inner,
            dropped: Arc::clone(&dropped),
        };
        (BufReader::new(reader), dropped)
    }
}

impl<R> Drop for DropFlag<R> {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::SeqCst);
    }
}

impl<R: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for DropFlag<R> {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.get_mut().inner).poll_read(cx, buf)
    }
}

/// An upstream that yields `prefix` and then fails every read with `message`.
struct FailingReader {
    prefix: std::io::Cursor<Vec<u8>>,
    message: &'static str,
}

impl FailingReader {
    fn new(prefix: &[u8], message: &'static str) -> Self {
        Self {
            prefix: std::io::Cursor::new(prefix.to_vec()),
            message,
        }
    }
}

impl tokio::io::AsyncRead for FailingReader {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let this = self.get_mut();
        if (this.prefix.position() as usize) < this.prefix.get_ref().len() {
            std::pin::Pin::new(&mut this.prefix).poll_read(cx, buf)
        } else {
            std::task::Poll::Ready(Err(std::io::Error::other(this.message)))
        }
    }
}

/// Read from `rx` into `output` until it holds `count` copies of `needle`.
async fn read_until_count(
    rx: &mut tokio::io::DuplexStream,
    output: &mut String,
    needle: &str,
    count: usize,
) {
    let mut buf = [0u8; 4096];
    while output.matches(needle).count() < count {
        let n = rx.read(&mut buf).await.expect("read");
        assert!(n > 0, "stream ended early; got: {output}");
        output.push_str(std::str::from_utf8(&buf[..n]).expect("utf8"));
    }
}

/// Assert that the sentinel is the last frame of a rewritten `output`.
fn assert_sentinel_last(output: &str) {
    assert_eq!(
        frames(output).last().copied(),
        Some("data: [DONE]"),
        "output: {output}"
    );
}

/// The `error` of the one stream error event in a rewritten `output`. Fails
/// if there is not exactly one.
fn stream_error(output: &str) -> String {
    let errors: Vec<String> = frames(output)
        .iter()
        .filter(|frame| frame.starts_with("data: {"))
        .filter_map(|frame| frame_json(frame)["error"].as_str().map(str::to_string))
        .collect();
    assert_eq!(errors.len(), 1, "output: {output}");
    errors[0].clone()
}

/// The text of each chat-completion chunk in `output` that carries content, in
/// order. The role chunk and the finish chunk carry none and are left out.
fn content_values(output: &str) -> Vec<String> {
    frames(output)
        .iter()
        .filter(|frame| frame.starts_with("data: {"))
        .filter_map(|frame| {
            frame_json(frame)["choices"][0]["delta"]["content"]
                .as_str()
                .map(str::to_string)
        })
        .collect()
}

#[tokio::test]
async fn rewrite_upstream_read_error_emits_error_event_then_done() {
    // A failure while reading the upstream ends a rewritten stream the same
    // way an event that cannot be interpreted does (ADR 002 §3).
    let upstream = FailingReader::new(&sse(&[CREATED, TEXT_DELTA]), "upstream broke");
    let mut output: Vec<u8> = Vec::new();
    let result = rewrite_sse_stream(
        BufReader::new(upstream),
        &mut output,
        "gpt-5",
        &RelayConfig::default(),
    )
    .await;
    assert!(matches!(result, Err(RelayError::UpstreamRead(_))));

    let output = String::from_utf8(output).expect("valid utf8");
    assert!(output.contains(r#""content":"Hello""#), "output: {output}");
    let frames = frames(&output);
    let n = frames.len();
    assert_eq!(
        frame_json(frames[n - 2])["error"],
        "stream error: upstream broke"
    );
    assert_eq!(frames[n - 1], "data: [DONE]");
}

#[tokio::test]
async fn pass_through_upstream_read_error_ends_without_injection() {
    // ADR 003 §7: nothing is injected into a pass-through stream, on error
    // either. What was relayed stays; the error is returned to the caller.
    let upstream = FailingReader::new(&sse(&[CREATED, COMPLETED]), "upstream broke");
    let mut output: Vec<u8> = Vec::new();
    let result = pass_through_sse_stream(
        BufReader::new(upstream),
        &mut output,
        &RelayConfig::default(),
    )
    .await;
    assert!(matches!(result, Err(RelayError::UpstreamRead(_))));
    assert_eq!(
        String::from_utf8(output).expect("valid utf8"),
        format!("data: {CREATED}\n\ndata: {COMPLETED}\n\n")
    );
}

#[tokio::test]
async fn pass_through_accepts_crlf_comments_and_multiline_data() {
    // CRLF line endings, a comment line, and one event split over two data
    // lines: the event comes back with LF endings and both data lines. The
    // rewrite counterpart only checks the final sentinel, which a swallowed
    // event would produce just the same.
    let input = concat!(
        ": upstream comment\r\n",
        "data: {\"type\":\"response.created\",\r\n",
        "data: \"response\":{\"id\":\"resp_9\"}}\r\n",
        "\r\n",
    );
    let (output, result) = run_pass_through(input.as_bytes()).await;
    result.expect("relay succeeds");
    assert_eq!(
        output,
        "data: {\"type\":\"response.created\",\ndata: \"response\":{\"id\":\"resp_9\"}}\n\n"
    );
}

#[tokio::test]
async fn rewrite_reads_crlf_comments_and_multiline_data() {
    // The rewrite twin: the event split over two data lines behind a comment
    // with CRLF endings is read, not dropped, which only its output can show.
    let input = concat!(
        ": upstream comment\r\n",
        "data: {\"type\":\"response.output_text.delta\",\"sequence_number\":80,\r\n",
        "data: \"item_id\":\"msg_123\",\"output_index\":1,\"content_index\":0,\"delta\":\"Hello\"}\r\n",
        "\r\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":10,\"output_tokens\":5}}}\r\n",
    );
    let (output, result) = run_rewrite(input.as_bytes()).await;
    result.expect("relay succeeds");
    assert_sentinel_last(&output);
    assert_eq!(
        content_values(&output),
        vec!["Hello".to_string()],
        "output: {output}"
    );
}

#[tokio::test]
async fn pass_through_flushes_trailing_event_without_blank_line() {
    // No closing empty line and no final newline: the last event is still read.
    let (output, result) = run_pass_through(b"data: {\"x\":1}").await;
    result.expect("relay succeeds");
    assert_eq!(output, "data: {\"x\":1}\n\n");
}

#[tokio::test]
async fn rewrite_flushes_trailing_delta_event_without_blank_line() {
    // The rewrite twin, and now a stronger one: the unclosed event is the one
    // that completes the answer, so if it were dropped the stream would be
    // reported as cut short.
    let input = format!("data: {TEXT_DELTA}\n\ndata: {COMPLETED}");
    let (output, result) = run_rewrite(input.as_bytes()).await;
    result.expect("relay succeeds");
    assert_sentinel_last(&output);
    assert!(!output.contains(r#""error""#), "output: {output}");
    assert_eq!(
        content_values(&output),
        vec!["Hello".to_string()],
        "output: {output}"
    );
}

#[tokio::test(start_paused = true)]
async fn rewrite_keepalive_fires_one_interval_after_the_last_write() {
    // The keepalive clock counts from the last write to the client, and each
    // keepalive restarts it. With the clock paused, time moves only when
    // everything is waiting, so each instant below is exact.
    let (mut upstream_tx, upstream_rx) = tokio::io::duplex(64 * 1024);
    let (downstream_tx, mut downstream_rx) = tokio::io::duplex(64 * 1024);
    let interval = Duration::from_secs(15);

    let relay = tokio::spawn(async move {
        rewrite_sse_stream(
            BufReader::new(upstream_rx),
            downstream_tx,
            "gpt-5",
            &RelayConfig {
                keepalive_interval: interval,
            },
        )
        .await
    });

    // CREATED produces no output; TEXT_DELTA is the last write before the stall.
    upstream_tx
        .write_all(&sse(&[CREATED, TEXT_DELTA]))
        .await
        .expect("write events");
    let start = tokio::time::Instant::now();
    let mut output = String::new();
    read_until_count(&mut downstream_rx, &mut output, "\"Hello\"", 1).await;
    assert!(!output.contains(": ping"), "output: {output}");
    assert_eq!(tokio::time::Instant::now(), start);

    read_until_count(&mut downstream_rx, &mut output, ": ping", 1).await;
    assert_eq!(
        tokio::time::Instant::now(),
        start + interval,
        "first keepalive is one interval after the last write"
    );
    read_until_count(&mut downstream_rx, &mut output, ": ping", 2).await;
    assert_eq!(
        tokio::time::Instant::now(),
        start + interval * 2,
        "each keepalive restarts the interval from its own write"
    );

    // The upstream resumes with an event that produces output. It is sent on
    // after the keepalives, and the stream then ends as it would have without
    // them. The sentinel alone could not show this: it is written when the
    // loop ends, whether or not anything after the keepalives was read.
    upstream_tx
        .write_all(&sse(&[COMPLETED, "[DONE]"]))
        .await
        .expect("write events");
    drop(upstream_tx);
    let mut rest = String::new();
    downstream_rx
        .read_to_string(&mut rest)
        .await
        .expect("read rest");
    let resumed = frames(&rest);
    assert_eq!(resumed.len(), 2, "after the keepalives: {rest}");
    assert_eq!(
        frame_json(resumed[0])["choices"][0]["finish_reason"],
        "stop",
        "after the keepalives: {rest}"
    );
    assert_eq!(resumed[1], "data: [DONE]");
    relay.await.expect("join").expect("relay succeeds");
}

#[tokio::test(start_paused = true)]
async fn rewrite_keepalive_counts_from_the_last_event_write() {
    // The interval is measured from the last write to the client: not from
    // the relay's start, and not from the last upstream event. CREATED
    // arrives at the start and produces no write; TEXT_DELTA arrives one
    // second short of a full interval and is written. The first keepalive is
    // therefore due one interval after that write, two seconds short of two.
    let (mut upstream_tx, upstream_rx) = tokio::io::duplex(64 * 1024);
    let (downstream_tx, mut downstream_rx) = tokio::io::duplex(64 * 1024);
    let interval = Duration::from_secs(15);
    let late = interval - Duration::from_secs(1);

    let relay = tokio::spawn(async move {
        rewrite_sse_stream(
            BufReader::new(upstream_rx),
            downstream_tx,
            "gpt-5",
            &RelayConfig {
                keepalive_interval: interval,
            },
        )
        .await
    });

    let start = tokio::time::Instant::now();
    upstream_tx
        .write_all(&sse(&[CREATED]))
        .await
        .expect("write created");
    tokio::time::sleep_until(start + late).await;
    upstream_tx
        .write_all(&sse(&[TEXT_DELTA]))
        .await
        .expect("write delta");

    let mut output = String::new();
    read_until_count(&mut downstream_rx, &mut output, "\"Hello\"", 1).await;
    assert!(!output.contains(": ping"), "output: {output}");
    assert_eq!(tokio::time::Instant::now(), start + late);
    read_until_count(&mut downstream_rx, &mut output, ": ping", 1).await;
    assert_eq!(
        tokio::time::Instant::now(),
        start + late + interval,
        "the keepalive is one interval after the last write, not after the relay started"
    );

    // A completing event, so that the end of the stream is the subject of this
    // test and not the truncation rule.
    upstream_tx
        .write_all(&sse(&[COMPLETED]))
        .await
        .expect("write completed");
    drop(upstream_tx);
    let mut rest = String::new();
    downstream_rx
        .read_to_string(&mut rest)
        .await
        .expect("read rest");
    assert_sentinel_last(&rest);
    assert!(!rest.contains(r#""error""#), "rest: {rest}");
    relay.await.expect("join").expect("relay succeeds");
}

#[tokio::test(start_paused = true)]
async fn pass_through_resumes_after_a_keepalive() {
    let (mut upstream_tx, upstream_rx) = tokio::io::duplex(64 * 1024);
    let (downstream_tx, mut downstream_rx) = tokio::io::duplex(64 * 1024);

    let relay = tokio::spawn(async move {
        pass_through_sse_stream(
            BufReader::new(upstream_rx),
            downstream_tx,
            &RelayConfig::default(),
        )
        .await
    });

    let mut buf = [0u8; 16];
    let n = downstream_rx.read(&mut buf).await.expect("read keepalive");
    assert_eq!(&buf[..n], b": ping\n\n");

    // Events sent after a keepalive are relayed, in whole.
    upstream_tx
        .write_all(&sse(&[CREATED, COMPLETED]))
        .await
        .expect("write events");
    drop(upstream_tx);
    let mut rest = String::new();
    downstream_rx
        .read_to_string(&mut rest)
        .await
        .expect("read rest");
    assert_eq!(
        rest,
        format!("data: {CREATED}\n\ndata: {COMPLETED}\n\n"),
        "after the keepalive"
    );
    relay.await.expect("join").expect("relay succeeds");
}

#[tokio::test(start_paused = true)]
async fn rewrite_keepalive_inside_an_event_loses_nothing() {
    // The first half of an event arrives, a keepalive interval passes, then
    // the rest. The keepalive interrupts the read of the event; the event
    // must still come out whole, after the keepalive.
    let (mut upstream_tx, upstream_rx) = tokio::io::duplex(64 * 1024);
    let (downstream_tx, mut downstream_rx) = tokio::io::duplex(64 * 1024);
    let interval = Duration::from_secs(15);

    let relay = tokio::spawn(async move {
        rewrite_sse_stream(
            BufReader::new(upstream_rx),
            downstream_tx,
            "gpt-5",
            &RelayConfig {
                keepalive_interval: interval,
            },
        )
        .await
    });

    let marker = "\"sequence_number\":80,";
    let (head, tail) = TEXT_DELTA.split_once(marker).expect("marker in TEXT_DELTA");
    assert!(!tail.contains('\n'), "the event is one line: {tail}");
    let head = format!("data: {head}{marker}");
    let tail = format!("{}\n\n", tail);
    let start = tokio::time::Instant::now();
    upstream_tx
        .write_all(head.as_bytes())
        .await
        .expect("write half");
    let mut buf = [0u8; 16];
    let n = downstream_rx.read(&mut buf).await.expect("read keepalive");
    assert_eq!(&buf[..n], b": ping\n\n");
    assert_eq!(tokio::time::Instant::now(), start + interval);

    upstream_tx
        .write_all(tail.as_bytes())
        .await
        .expect("write rest");
    upstream_tx
        .write_all(&sse(&[COMPLETED]))
        .await
        .expect("write completed");
    drop(upstream_tx);
    let mut rest = String::new();
    downstream_rx
        .read_to_string(&mut rest)
        .await
        .expect("read rest");
    assert_sentinel_last(&rest);
    assert_eq!(content_values(&rest), vec!["Hello".to_string()]);
    relay.await.expect("join").expect("relay succeeds");
}

#[tokio::test(start_paused = true)]
async fn pass_through_keepalive_inside_an_event_loses_nothing() {
    // The pass-through twin of the test above.
    let (mut upstream_tx, upstream_rx) = tokio::io::duplex(64 * 1024);
    let (downstream_tx, mut downstream_rx) = tokio::io::duplex(64 * 1024);
    let interval = Duration::from_secs(15);

    let relay = tokio::spawn(async move {
        pass_through_sse_stream(
            BufReader::new(upstream_rx),
            downstream_tx,
            &RelayConfig {
                keepalive_interval: interval,
            },
        )
        .await
    });

    let (head, tail) = CREATED.split_at(CREATED.len() / 2);
    let head = format!("data: {head}");
    let tail = format!("{}\n\n", tail);
    let start = tokio::time::Instant::now();
    upstream_tx
        .write_all(head.as_bytes())
        .await
        .expect("write half");
    let mut buf = [0u8; 16];
    let n = downstream_rx.read(&mut buf).await.expect("read keepalive");
    assert_eq!(&buf[..n], b": ping\n\n");
    assert_eq!(tokio::time::Instant::now(), start + interval);

    upstream_tx
        .write_all(tail.as_bytes())
        .await
        .expect("write rest");
    drop(upstream_tx);
    let mut rest = String::new();
    downstream_rx
        .read_to_string(&mut rest)
        .await
        .expect("read rest");
    assert_eq!(rest, format!("data: {CREATED}\n\n"), "after the keepalive");
    relay.await.expect("join").expect("relay succeeds");
}

#[tokio::test(start_paused = true)]
async fn pass_through_zero_keepalive_interval_disables_pings() {
    // The rewrite twin of this test exists; this one covers the pass-through loop.
    let (mut upstream_tx, upstream_rx) = tokio::io::duplex(64 * 1024);
    let (downstream_tx, mut downstream_rx) = tokio::io::duplex(64 * 1024);

    let relay = tokio::spawn(async move {
        pass_through_sse_stream(
            BufReader::new(upstream_rx),
            downstream_tx,
            &RelayConfig {
                keepalive_interval: Duration::ZERO,
            },
        )
        .await
    });

    upstream_tx
        .write_all(b"data: [DONE]\n\n")
        .await
        .expect("write done");
    drop(upstream_tx);

    let mut output = String::new();
    downstream_rx
        .read_to_string(&mut output)
        .await
        .expect("read output");
    assert_eq!(output, "data: [DONE]\n\n");
    assert!(!output.contains(": ping"));
    relay.await.expect("join").expect("relay succeeds");
}

#[tokio::test]
async fn rewrite_stops_when_the_client_is_already_gone() {
    // A write to a client that closed its side fails; the relay returns that
    // failure instead of reading the upstream to its end.
    let (downstream_tx, downstream_rx) = tokio::io::duplex(64);
    drop(downstream_rx);
    let input = sse(&[CREATED, TEXT_DELTA, "[DONE]"]);
    let (upstream, dropped) = DropFlag::new(input.as_slice());
    let result =
        rewrite_sse_stream(upstream, downstream_tx, "gpt-5", &RelayConfig::default()).await;
    assert!(
        matches!(result, Err(RelayError::DownstreamWrite(_))),
        "got: {result:?}"
    );
    assert!(
        dropped.load(Ordering::SeqCst),
        "the upstream was not let go of"
    );
}

#[tokio::test(start_paused = true)]
async fn rewrite_stops_one_interval_after_a_silent_client_leaves() {
    // Client gone, upstream silent: nothing is written until the first
    // keepalive, and its failed write is what notices the client left. The
    // relay then returns instead of waiting for the upstream, and lets go of
    // it.
    let (downstream_tx, downstream_rx) = tokio::io::duplex(64);
    drop(downstream_rx);
    let (_silent_tx, silent_rx) = tokio::io::duplex(64);
    let (upstream, dropped) = DropFlag::new(silent_rx);
    let interval = RelayConfig::default().keepalive_interval;
    let start = tokio::time::Instant::now();
    let result =
        rewrite_sse_stream(upstream, downstream_tx, "gpt-5", &RelayConfig::default()).await;
    assert!(
        matches!(result, Err(RelayError::DownstreamWrite(_))),
        "got: {result:?}"
    );
    assert_eq!(
        tokio::time::Instant::now(),
        start + interval,
        "the client is noticed at the first keepalive"
    );
    assert!(
        dropped.load(Ordering::SeqCst),
        "the upstream was not let go of"
    );
}

#[tokio::test(start_paused = true)]
async fn pass_through_stops_one_interval_after_a_silent_client_leaves() {
    // The pass-through twin of the test above.
    let (downstream_tx, downstream_rx) = tokio::io::duplex(64);
    drop(downstream_rx);
    let (_silent_tx, silent_rx) = tokio::io::duplex(64);
    let (upstream, dropped) = DropFlag::new(silent_rx);
    let interval = RelayConfig::default().keepalive_interval;
    let start = tokio::time::Instant::now();
    let result = pass_through_sse_stream(upstream, downstream_tx, &RelayConfig::default()).await;
    assert!(
        matches!(result, Err(RelayError::DownstreamWrite(_))),
        "got: {result:?}"
    );
    assert_eq!(
        tokio::time::Instant::now(),
        start + interval,
        "the client is noticed at the first keepalive"
    );
    assert!(
        dropped.load(Ordering::SeqCst),
        "the upstream was not let go of"
    );
}

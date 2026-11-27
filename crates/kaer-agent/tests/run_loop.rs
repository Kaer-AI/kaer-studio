//! The run loop with the mock provider and a fake executor.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use kaer_agent::agent::{CANCELLED_TEXT, COMPACTION_PROMPT, SUMMARY_PREFIX};
use kaer_agent::{
    run, AgentError, AgentEvent, Approval, Approver, Block, ErrorKind, ImageData, Message, MockProvider, MockStep,
    MockTurn, PendingCall, Role, RunOptions, RunSummary, StopReason, Thread, ToolContent, ToolExecutor, ToolOutput,
    ToolSpec, Usage,
};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

struct FakeExec {
    calls: Mutex<Vec<(String, Value)>>,
}

impl FakeExec {
    fn new() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
        }
    }
    fn names(&self) -> Vec<String> {
        self.calls.lock().unwrap().iter().map(|(n, _)| n.clone()).collect()
    }
}

#[async_trait]
impl ToolExecutor for FakeExec {
    async fn call(&self, name: &str, input: Value, cancel: CancellationToken) -> ToolOutput {
        self.calls.lock().unwrap().push((name.to_string(), input.clone()));
        match name {
            "render" => ToolOutput::text("rendered").with_image(ImageData::new("image/png", "iVBORw0KGgo=")),
            "fail" => ToolOutput::error("it broke"),
            "slow" => {
                tokio::select! {
                    _ = cancel.cancelled() => ToolOutput::error("stopped early"),
                    _ = tokio::time::sleep(Duration::from_secs(20)) => ToolOutput::text("slow done"),
                }
            }
            "stuck" => {
                tokio::time::sleep(Duration::from_secs(20)).await;
                ToolOutput::text("never")
            }
            _ => ToolOutput::text(format!("ok {name} {input}")),
        }
    }

    fn needs_approval(&self, name: &str, _input: &Value) -> Option<String> {
        (name == "external").then(|| "Calls an external MCP server".to_string())
    }
}

struct ScriptedApprover {
    decisions: Mutex<VecDeque<Approval>>,
    asked: AtomicUsize,
}

impl ScriptedApprover {
    fn new(decisions: Vec<Approval>) -> Self {
        Self {
            decisions: Mutex::new(decisions.into()),
            asked: AtomicUsize::new(0),
        }
    }
}

#[async_trait]
impl Approver for ScriptedApprover {
    async fn approve(&self, _call: &PendingCall) -> Approval {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.decisions
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Approval::Deny("no more decisions".into()))
    }
}

/// Never answers (the run must stop waiting on cancel).
struct HangingApprover;

#[async_trait]
impl Approver for HangingApprover {
    async fn approve(&self, _call: &PendingCall) -> Approval {
        std::future::pending::<()>().await;
        Approval::Allow
    }
}

fn tools() -> Vec<ToolSpec> {
    let obj = json!({"type": "object"});
    vec![
        ToolSpec::new(
            "edit",
            "Edit a scene",
            json!({"type": "object", "properties": {"scene": {"type": "string"}}, "required": ["scene"]}),
        ),
        ToolSpec::new("render", "Render", obj.clone()),
        ToolSpec::new("external", "External tool", obj.clone()),
        ToolSpec::new("slow", "Slow tool", obj.clone()),
        ToolSpec::new("stuck", "Ignores cancel", obj.clone()),
        ToolSpec::new("fail", "Always fails", obj),
    ]
}

fn thread() -> Thread {
    Thread::new("th_1", "mock", "claude-opus-5-5", "You are Kaer's assistant.", tools())
}

struct Run {
    result: kaer_agent::Result<RunSummary>,
    events: Vec<AgentEvent>,
}

impl Run {
    fn summary(&self) -> &RunSummary {
        self.result.as_ref().expect("run failed")
    }
    fn count(&self, f: impl Fn(&AgentEvent) -> bool) -> usize {
        self.events.iter().filter(|e| f(e)).count()
    }
}

async fn go(
    provider: &MockProvider,
    thread: &mut Thread,
    text: &str,
    exec: &FakeExec,
    approver: &dyn Approver,
    opts: RunOptions,
    cancel: CancellationToken,
) -> Run {
    let events = Mutex::new(Vec::new());
    let sink = |e: AgentEvent| events.lock().unwrap().push(e);
    let result = run(provider, thread, Message::user_text(text), exec, approver, &sink, opts, cancel).await;
    Run {
        result,
        events: events.into_inner().unwrap(),
    }
}

async fn go_simple(provider: &MockProvider, thread: &mut Thread, text: &str, exec: &FakeExec) -> Run {
    let approver = ScriptedApprover::new(vec![]);
    go(provider, thread, text, exec, &approver, RunOptions::default(), CancellationToken::new()).await
}

fn tool_results(m: &Message) -> Vec<(String, bool, String)> {
    m.content
        .iter()
        .filter_map(|b| match b {
            Block::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => {
                let text = content
                    .iter()
                    .filter_map(|c| match c {
                        ToolContent::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("");
                Some((tool_use_id.clone(), *is_error, text))
            }
            _ => None,
        })
        .collect()
}

/// Every runnable tool_use is answered exactly once in the next message.
fn assert_valid(thread: &Thread) {
    let msgs = &thread.messages;
    for (i, m) in msgs.iter().enumerate() {
        if m.role != Role::Assistant {
            continue;
        }
        let ids: Vec<&str> = kaer_agent::transcript::runnable_tool_uses(&m.content)
            .filter_map(|b| match b {
                Block::ToolUse { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        if ids.is_empty() {
            continue;
        }
        let next = msgs.get(i + 1).expect("tool_use without a following message");
        assert_eq!(next.role, Role::User);
        let answered: Vec<String> = tool_results(next).into_iter().map(|r| r.0).collect();
        assert_eq!(answered, ids, "message {i}");
    }
}

fn usage(i: u64, o: u64) -> Usage {
    Usage {
        input_tokens: i,
        output_tokens: o,
        cache_read_tokens: 1,
        cache_write_tokens: 2,
    }
}

#[tokio::test]
async fn tool_round_trip_with_images() {
    let provider = MockProvider::scripted([
        MockTurn::new(vec![
            MockStep::Thinking("plan".into()),
            MockStep::Text("Let me draw.".into()),
            MockStep::ToolCall {
                name: "edit".into(),
                input: json!({"scene": "main"}),
            },
            MockStep::ToolCall {
                name: "render".into(),
                input: json!({}),
            },
        ])
        .with_usage(usage(100, 20)),
        MockTurn::text("Done: a cat.").with_usage(usage(50, 5)),
    ]);
    let exec = FakeExec::new();
    let mut t = thread();
    let r = go_simple(&provider, &mut t, "draw a cat", &exec).await;
    let s = r.summary();
    assert_eq!(s.stop_reason, StopReason::EndTurn);
    assert_eq!(s.steps, 2);
    assert_eq!(s.usage, Usage { input_tokens: 150, output_tokens: 25, cache_read_tokens: 2, cache_write_tokens: 4 });
    assert_eq!(t.usage, s.usage);
    assert_eq!(exec.names(), vec!["edit", "render"]);

    assert_eq!(t.messages.len(), 4);
    assert_eq!(t.messages[0], Message::user_text("draw a cat"));
    assert_eq!(t.messages[1].role, Role::Assistant);
    assert!(matches!(t.messages[1].content[0], Block::Thinking { .. }));
    let results = &t.messages[2];
    assert_eq!(results.role, Role::User);
    assert_eq!(results.content.len(), 2, "one user message with all results");
    match &results.content[1] {
        Block::ToolResult { content, is_error, .. } => {
            assert!(!is_error);
            assert_eq!(content[0], ToolContent::Text { text: "rendered".into() });
            assert_eq!(
                content[1],
                ToolContent::Image {
                    media_type: "image/png".into(),
                    data_b64: "iVBORw0KGgo=".into()
                }
            );
        }
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(t.messages[3], Message::assistant(vec![Block::text("Done: a cat.")]));
    assert_valid(&t);

    // second request carried the frozen system/tools and the results
    let reqs = provider.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1].system, "You are Kaer's assistant.");
    assert_eq!(reqs[1].tool_names.len(), 6);
    assert!(reqs[1].allow_tools);
    assert_eq!(reqs[1].messages, t.messages[..3].to_vec());

    // events
    assert!(r.events.iter().all(|e| e.thread() == "th_1"));
    assert_eq!(r.count(|e| matches!(e, AgentEvent::ToolCall { .. })), 2);
    let render_result = r
        .events
        .iter()
        .find_map(|e| match e {
            AgentEvent::ToolResult { name, images, text_preview, .. } if name == "render" => Some((images.len(), text_preview.clone())),
            _ => None,
        })
        .unwrap();
    assert_eq!(render_result, (1, "rendered".to_string()));
    assert_eq!(r.count(|e| matches!(e, AgentEvent::TextDelta { .. })), 2);
    assert_eq!(r.count(|e| matches!(e, AgentEvent::ThinkingDelta { .. })), 1);
    assert_eq!(r.count(|e| matches!(e, AgentEvent::Usage { .. })), 2);
    assert!(matches!(
        r.events.last(),
        Some(AgentEvent::Done {
            stop_reason: StopReason::EndTurn,
            ..
        })
    ));
}

#[tokio::test]
async fn approval_deny_allow_and_allow_always() {
    let provider = MockProvider::scripted([
        MockTurn::tool("external", json!({"q": 1})),
        MockTurn::tool("external", json!({"q": 2})),
        MockTurn::tool("external", json!({"q": 3})),
        MockTurn::text("finished"),
    ]);
    let exec = FakeExec::new();
    let approver = ScriptedApprover::new(vec![Approval::Deny("not now".into()), Approval::AllowAlways]);
    let mut t = thread();
    let r = go(&provider, &mut t, "use the external tool", &exec, &approver, RunOptions::default(), CancellationToken::new()).await;
    assert_eq!(r.summary().stop_reason, StopReason::EndTurn);
    assert_eq!(approver.asked.load(Ordering::SeqCst), 2, "third call is trusted for the thread");
    assert_eq!(exec.names(), vec!["external", "external"]);
    assert_eq!(t.allowed_tools, vec!["external".to_string()]);
    assert_eq!(r.count(|e| matches!(e, AgentEvent::Approval { .. })), 2);

    let denied = tool_results(&t.messages[2]);
    assert!(denied[0].1);
    assert!(denied[0].2.contains("declined"), "{}", denied[0].2);
    assert!(denied[0].2.contains("not now"));
    let allowed = tool_results(&t.messages[4]);
    assert!(!allowed[0].1);
    assert_valid(&t);
}

#[tokio::test]
async fn cancel_mid_tool_answers_every_call() {
    let provider = MockProvider::scripted([
        MockTurn::new(vec![
            MockStep::ToolCall {
                name: "slow".into(),
                input: json!({}),
            },
            MockStep::ToolCall {
                name: "edit".into(),
                input: json!({"scene": "s"}),
            },
        ]),
        MockTurn::text("unreachable"),
    ]);
    let exec = FakeExec::new();
    let approver = ScriptedApprover::new(vec![]);
    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        c2.cancel();
    });
    let mut t = thread();
    let r = go(&provider, &mut t, "go", &exec, &approver, RunOptions::default(), cancel).await;
    assert_eq!(r.summary().stop_reason, StopReason::Cancelled);
    assert_eq!(exec.names(), vec!["slow"]);
    let results = tool_results(t.messages.last().unwrap());
    assert_eq!(results.len(), 2);
    // the tool wound down within the grace period: its real output is kept
    assert_eq!(results[0].2, "stopped early");
    assert!(results[0].1);
    assert_eq!(results[1].2, CANCELLED_TEXT);
    assert!(results[1].1);
    assert_valid(&t);
    assert_eq!(provider.remaining(), 1);
    assert!(matches!(
        r.events.last(),
        Some(AgentEvent::Done {
            stop_reason: StopReason::Cancelled,
            ..
        })
    ));
}

#[tokio::test]
async fn cancel_abandons_a_stuck_tool_after_grace() {
    let provider = MockProvider::scripted([MockTurn::tool("stuck", json!({}))]);
    let exec = FakeExec::new();
    let approver = ScriptedApprover::new(vec![]);
    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        c2.cancel();
    });
    let opts = RunOptions {
        cancel_grace: Duration::from_millis(50),
        ..RunOptions::default()
    };
    let start = std::time::Instant::now();
    let mut t = thread();
    let r = go(&provider, &mut t, "go", &exec, &approver, opts, cancel).await;
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(r.summary().stop_reason, StopReason::Cancelled);
    let results = tool_results(t.messages.last().unwrap());
    assert_eq!(results[0].2, CANCELLED_TEXT);
    assert_valid(&t);
}

#[tokio::test]
async fn cancel_while_waiting_for_approval() {
    let provider = MockProvider::scripted([MockTurn::tool("external", json!({}))]);
    let exec = FakeExec::new();
    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        c2.cancel();
    });
    let mut t = thread();
    let r = go(&provider, &mut t, "go", &exec, &HangingApprover, RunOptions::default(), cancel).await;
    assert_eq!(r.summary().stop_reason, StopReason::Cancelled);
    assert!(exec.names().is_empty());
    assert_valid(&t);
}

#[tokio::test]
async fn cancel_during_streaming_keeps_thread_valid() {
    let provider = MockProvider::scripted([MockTurn::new(vec![
        MockStep::Text("Thinking about".into()),
        MockStep::Delay(Duration::from_secs(20)),
        MockStep::ToolCall {
            name: "edit".into(),
            input: json!({"scene": "x"}),
        },
    ])]);
    let exec = FakeExec::new();
    let approver = ScriptedApprover::new(vec![]);
    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        c2.cancel();
    });
    let mut t = thread();
    let r = go(&provider, &mut t, "go", &exec, &approver, RunOptions::default(), cancel).await;
    assert_eq!(r.summary().stop_reason, StopReason::Cancelled);
    assert_eq!(t.messages.len(), 1, "partial turn is not stored");
    assert_valid(&t);
}

#[tokio::test]
async fn max_steps_stops_the_loop() {
    let provider = MockProvider::scripted((0..10).map(|i| MockTurn::tool("edit", json!({"scene": format!("s{i}")}))));
    let exec = FakeExec::new();
    let approver = ScriptedApprover::new(vec![]);
    let opts = RunOptions {
        max_steps: 3,
        ..RunOptions::default()
    };
    let mut t = thread();
    let r = go(&provider, &mut t, "loop", &exec, &approver, opts, CancellationToken::new()).await;
    let s = r.summary();
    assert_eq!(s.stop_reason, StopReason::MaxSteps);
    assert_eq!(s.steps, 3);
    assert!(s.message.as_deref().unwrap_or_default().contains("3 steps"));
    assert_eq!(exec.names().len(), 3);
    assert_eq!(t.messages.len(), 7);
    assert_valid(&t);
}

#[tokio::test]
async fn invalid_json_schema_errors_and_unknown_tools_are_not_run() {
    let provider = MockProvider::scripted([
        MockTurn::new(vec![
            MockStep::RawToolCall {
                name: "edit".into(),
                raw: "{\"scene\": \"a\"oops".into(),
            },
            MockStep::ToolCall {
                name: "edit".into(),
                input: json!({"scene": 5}),
            },
            MockStep::ToolCall {
                name: "edit".into(),
                input: json!({}),
            },
            MockStep::ToolCall {
                name: "nope".into(),
                input: json!({}),
            },
            MockStep::ToolCall {
                name: "fail".into(),
                input: json!({}),
            },
        ]),
        MockTurn::text("ok"),
    ]);
    let exec = FakeExec::new();
    let mut t = thread();
    let r = go_simple(&provider, &mut t, "go", &exec).await;
    assert_eq!(r.summary().stop_reason, StopReason::EndTurn);
    assert_eq!(exec.names(), vec!["fail"]);
    let results = tool_results(&t.messages[2]);
    assert_eq!(results.len(), 5);
    assert!(results.iter().all(|r| r.1), "all are errors");
    let first: Value = serde_json::from_str(&results[0].2).unwrap();
    assert_eq!(first["INVALID_JSON"], "{\"scene\": \"a\"oops");
    let second: Value = serde_json::from_str(&results[1].2).unwrap();
    assert_eq!(second["INVALID_JSON"], "{\"scene\":5}");
    assert!(second["error"].as_str().unwrap().contains("expected string"));
    let third: Value = serde_json::from_str(&results[2].2).unwrap();
    assert!(third["error"].as_str().unwrap().contains("missing required field 'scene'"));
    assert!(results[3].2.contains("Unknown tool 'nope'"));
    assert_eq!(results[4].2, "it broke");
    assert_valid(&t);
}

#[tokio::test]
async fn refusal_stops_without_running_tools() {
    let provider = MockProvider::scripted([MockTurn::new(vec![
        MockStep::Text("Partial".into()),
        MockStep::ToolCall {
            name: "edit".into(),
            input: json!({"scene": "x"}),
        },
    ])
    .with_stop(StopReason::Refusal)
    .with_stop_details(json!({"category": "cyber"}))]);
    let exec = FakeExec::new();
    let mut t = thread();
    let r = go_simple(&provider, &mut t, "go", &exec).await;
    let s = r.summary();
    assert_eq!(s.stop_reason, StopReason::Refusal);
    assert!(s.message.as_deref().unwrap().contains("cyber"));
    assert!(exec.names().is_empty());
    assert_eq!(t.messages.len(), 1, "refused partial is discarded");
    assert_eq!(r.count(|e| matches!(e, AgentEvent::Superseded { .. })), 1);
    assert!(matches!(
        r.events.last(),
        Some(AgentEvent::Done {
            stop_reason: StopReason::Refusal,
            message: Some(_),
            ..
        })
    ));

    // refusal with null details still gives a clear message
    let provider = MockProvider::scripted([MockTurn::default().with_stop(StopReason::Refusal)]);
    let mut t = thread();
    let r = go_simple(&provider, &mut t, "go", &exec).await;
    assert!(r.summary().message.as_deref().unwrap().contains("declined"));
}

#[tokio::test]
async fn fallback_boundary_tools_before_it_are_not_run() {
    let provider = MockProvider::scripted([MockTurn::tool("edit", json!({"scene": "a"})), MockTurn::text("done")]);
    // Simulate a provider turn with a fallback block by pre-seeding history is not
    // possible through the mock, so check the helper directly.
    let blocks = vec![
        Block::ToolUse {
            id: "declined".into(),
            name: "edit".into(),
            input: json!({}),
        },
        Block::Opaque {
            provider: "anthropic".into(),
            json: json!({"type": "fallback", "from": {"model": "a"}, "to": {"model": "b"}}),
        },
        Block::ToolUse {
            id: "kept".into(),
            name: "edit".into(),
            input: json!({}),
        },
    ];
    let ids: Vec<_> = kaer_agent::transcript::runnable_tool_uses(&blocks)
        .filter_map(|b| match b {
            Block::ToolUse { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(ids, vec!["kept"]);
    let exec = FakeExec::new();
    let mut t = thread();
    assert_eq!(go_simple(&provider, &mut t, "go", &exec).await.summary().steps, 2);
}

#[tokio::test]
async fn max_tokens_with_pending_tool_retries_once() {
    let provider = MockProvider::scripted([
        MockTurn::tool("edit", json!({"scene": "x"})).with_stop(StopReason::MaxTokens),
        MockTurn::text("ok"),
    ]);
    let exec = FakeExec::new();
    let mut t = thread();
    let r = go_simple(&provider, &mut t, "go", &exec).await;
    assert_eq!(r.summary().stop_reason, StopReason::EndTurn);
    assert!(exec.names().is_empty());
    assert_eq!(t.messages.len(), 2);
    assert_eq!(r.count(|e| matches!(e, AgentEvent::Superseded { .. })), 1);
    assert_eq!(provider.requests()[0].messages, provider.requests()[1].messages);

    // twice in a row: keep the turn, answer with errors, stop
    let provider = MockProvider::scripted([
        MockTurn::tool("edit", json!({"scene": "x"})).with_stop(StopReason::MaxTokens),
        MockTurn::tool("edit", json!({"scene": "y"})).with_stop(StopReason::MaxTokens),
        MockTurn::text("never"),
    ]);
    let mut t = thread();
    let r = go_simple(&provider, &mut t, "go", &exec).await;
    assert_eq!(r.summary().stop_reason, StopReason::MaxTokens);
    assert!(exec.names().is_empty());
    assert_eq!(t.messages.len(), 3);
    let results = tool_results(&t.messages[2]);
    assert!(results[0].1 && results[0].2.contains("max_tokens"));
    assert_valid(&t);

    // max_tokens without a tool call is a normal stop
    let provider = MockProvider::scripted([MockTurn::text("long").with_stop(StopReason::MaxTokens)]);
    let mut t = thread();
    let r = go_simple(&provider, &mut t, "go", &exec).await;
    assert_eq!(r.summary().stop_reason, StopReason::MaxTokens);
    assert_eq!(t.messages.len(), 2);
}

#[tokio::test]
async fn max_tokens_retry_raises_the_output_limit() {
    // the identical retry would most likely be cut off again; the model
    // accepts more, so the retry asks for twice the limit (capped)
    let provider = MockProvider::scripted([
        MockTurn::tool("edit", json!({"scene": "x"})).with_stop(StopReason::MaxTokens),
        MockTurn::tool("edit", json!({"scene": "x"})),
        MockTurn::text("done"),
    ])
    .with_max_output_tokens(100_000);
    let exec = FakeExec::new();
    let mut t = thread();
    let r = go_simple(&provider, &mut t, "go", &exec).await;
    assert_eq!(r.summary().stop_reason, StopReason::EndTurn);
    assert_eq!(exec.names(), vec!["edit"]);
    let limits: Vec<u32> = provider.requests().iter().map(|q| q.max_tokens).collect();
    assert_eq!(limits, vec![64_000, 100_000, 64_000], "only the retry is raised");
    assert_valid(&t);
}

#[tokio::test]
async fn compaction_budget_is_capped_by_the_context_window() {
    // the default 600k budget is far above this model's window: without the
    // cap the thread would never compact and every request would overflow
    let provider = MockProvider::scripted([
        MockTurn::text("first answer ".repeat(50)),
        MockTurn::text("Goal: draw a cat. Next: color it."),
        MockTurn::text("Colored."),
    ])
    .with_context_window(400);
    let exec = FakeExec::new();
    let approver = ScriptedApprover::new(vec![]);
    let mut t = thread();
    let opts = RunOptions::default;
    go(&provider, &mut t, &"long request ".repeat(100), &exec, &approver, opts(), CancellationToken::new()).await;
    assert_eq!(t.messages.len(), 2);
    let r = go(&provider, &mut t, "now color it", &exec, &approver, opts(), CancellationToken::new()).await;
    let s = r.summary();
    assert_eq!(s.stop_reason, StopReason::EndTurn);
    assert_eq!(s.compactions, 1);
    assert_eq!(t.segments, vec![2]);
    assert!(provider.requests()[2].messages[0].text().starts_with(SUMMARY_PREFIX));
}

#[tokio::test]
async fn provider_errors_are_reported() {
    let provider = MockProvider::scripted([MockTurn::new(vec![MockStep::Fail(AgentError::new(
        ErrorKind::Auth,
        "The API key was rejected (401). Check the API key in Settings > Assistant.",
    ))])]);
    let exec = FakeExec::new();
    let mut t = thread();
    let r = go_simple(&provider, &mut t, "go", &exec).await;
    let err = r.result.as_ref().unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Auth);
    assert_eq!(r.count(|e| matches!(e, AgentEvent::Error { .. })), 1);
    assert!(matches!(
        r.events.last(),
        Some(AgentEvent::Done {
            stop_reason: StopReason::Error,
            ..
        })
    ));
    assert_eq!(t.messages.len(), 1);
}

#[tokio::test]
async fn history_is_append_only_across_runs() {
    let provider = MockProvider::scripted([
        MockTurn::new(vec![
            MockStep::Thinking("hmm".into()),
            MockStep::ToolCall {
                name: "render".into(),
                input: json!({"b": 1, "a": [1, 2]}),
            },
        ]),
        MockTurn::text("first done"),
        MockTurn::tool("external", json!({})),
        MockTurn::text("second done"),
        MockTurn::text("third"),
    ]);
    let exec = FakeExec::new();
    let approver = ScriptedApprover::new(vec![Approval::Deny(String::new())]);
    let mut t = thread();
    for text in ["one", "two", "three"] {
        let before: Vec<Vec<u8>> = t.messages.iter().map(|m| serde_json::to_vec(m).unwrap()).collect();
        let system = t.system.clone();
        let fp = t.tools_fingerprint.clone();
        let r = go(&provider, &mut t, text, &exec, &approver, RunOptions::default(), CancellationToken::new()).await;
        assert!(r.result.is_ok());
        let after: Vec<Vec<u8>> = t.messages.iter().map(|m| serde_json::to_vec(m).unwrap()).collect();
        assert!(after.len() > before.len());
        assert_eq!(&after[..before.len()], &before[..], "earlier messages changed during '{text}'");
        assert_eq!(t.system, system);
        assert_eq!(t.tools_fingerprint, fp);
    }
    // each request's messages are a prefix-extension of the previous one
    let reqs = provider.requests();
    for w in reqs.windows(2) {
        let (a, b) = (&w[0].messages, &w[1].messages);
        assert!(b.len() > a.len());
        assert_eq!(&b[..a.len()], &a[..]);
    }
    // persistence round trip
    let saved = serde_json::to_string(&t).unwrap();
    let loaded: Thread = serde_json::from_str(&saved).unwrap();
    assert_eq!(loaded, t);
    assert_valid(&t);
}

#[tokio::test]
async fn compaction_at_run_start_replaces_context_with_summary() {
    let provider = MockProvider::scripted([
        MockTurn::text("first answer ".repeat(50)),
        MockTurn::text("Goal: draw a cat. Done: scene main. Next: color it."),
        MockTurn::text("Colored."),
    ]);
    let exec = FakeExec::new();
    let approver = ScriptedApprover::new(vec![]);
    let mut t = thread();
    let big = RunOptions::default();
    go(&provider, &mut t, &"long request ".repeat(100), &exec, &approver, big, CancellationToken::new()).await;
    assert_eq!(t.messages.len(), 2);

    let small = RunOptions {
        context_budget_tokens: 200,
        ..RunOptions::default()
    };
    let r = go(&provider, &mut t, "now color it", &exec, &approver, small, CancellationToken::new()).await;
    let s = r.summary();
    assert_eq!(s.stop_reason, StopReason::EndTurn);
    assert_eq!(s.compactions, 1);
    assert_eq!(s.steps, 1, "compaction call is not a step");
    assert_eq!(t.segments, vec![2]);
    assert_eq!(t.context_start(), 2);
    assert_eq!(t.messages.len(), 5, "history kept for display");

    let reqs = provider.requests();
    assert_eq!(reqs.len(), 3);
    let compact = &reqs[1];
    assert!(!compact.allow_tools);
    assert_eq!(compact.tool_names.len(), 6, "tools still declared for a stable prefix");
    assert_eq!(compact.messages.len(), 3);
    assert_eq!(compact.messages[2], Message::user_text(COMPACTION_PROMPT));
    let next = &reqs[2];
    assert_eq!(next.messages.len(), 2);
    let summary_text = next.messages[0].text();
    assert!(summary_text.starts_with(SUMMARY_PREFIX));
    assert!(summary_text.contains("Next: color it."));
    assert_eq!(next.messages[1], Message::user_text("now color it"));
    assert!(r.count(|e| matches!(e, AgentEvent::Notice { .. })) >= 2);
}

#[tokio::test]
async fn compaction_mid_run_happens_only_between_rounds() {
    let provider = MockProvider::scripted([
        MockTurn::tool("edit", json!({"scene": "x".repeat(2000)})),
        MockTurn::text("Summary: edited scene x."),
        MockTurn::text("All done."),
    ]);
    let exec = FakeExec::new();
    let approver = ScriptedApprover::new(vec![]);
    let opts = RunOptions {
        context_budget_tokens: 300,
        ..RunOptions::default()
    };
    let mut t = thread();
    let r = go(&provider, &mut t, "edit", &exec, &approver, opts, CancellationToken::new()).await;
    let s = r.summary();
    assert_eq!(s.stop_reason, StopReason::EndTurn);
    assert_eq!(s.compactions, 1);
    let reqs = provider.requests();
    assert_eq!(reqs.len(), 3);
    // the compaction request saw the complete tool round
    assert_eq!(reqs[1].messages.len(), 4);
    assert_eq!(reqs[1].messages[2].role, Role::User);
    // the next turn sees only the summary
    assert_eq!(reqs[2].messages.len(), 1);
    assert!(reqs[2].messages[0].text().contains("edited scene x"));
    assert_eq!(t.segments, vec![3]);
    assert_eq!(t.context().len(), 2);
    assert_valid(&t);
}

#[tokio::test]
async fn rejects_non_user_messages() {
    let provider = MockProvider::echo();
    let exec = FakeExec::new();
    let approver = ScriptedApprover::new(vec![]);
    let mut t = thread();
    let sink = |_e: AgentEvent| {};
    let err = run(
        &provider,
        &mut t,
        Message::assistant(vec![Block::text("x")]),
        &exec,
        &approver,
        &sink,
        RunOptions::default(),
        CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Config);
    assert!(t.messages.is_empty());

    let r = go_simple(&provider, &mut t, "hello", &exec).await;
    assert_eq!(r.summary().stop_reason, StopReason::EndTurn);
    assert_eq!(t.messages[1].text(), "Echo: hello");
}

#[test]
fn run_future_is_send() {
    fn assert_send<T: Send>(_: &T) {}
    let provider = MockProvider::echo();
    let exec = FakeExec::new();
    let approver = ScriptedApprover::new(vec![]);
    let mut t = thread();
    let sink = |_e: AgentEvent| {};
    let fut = run(
        &provider,
        &mut t,
        Message::user_text("x"),
        &exec,
        &approver,
        &sink,
        RunOptions::default(),
        CancellationToken::new(),
    );
    assert_send(&fut);
}

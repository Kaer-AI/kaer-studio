//! The built-in assistant with the scripted mock provider: streaming events,
//! tools run as the Assistant session, persisted threads, approvals for
//! untrusted external servers, cancel and delete.

mod common;
mod ext_support;

use common::*;
use ext_support::*;
use kaer_agent::{Block, MockProvider, MockStep, MockTurn, Provider, ToolContent};
use kaer_engine::{AssistantSend, CallerKind, Engine, SessionState};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

fn mock(e: &Engine, turns: Vec<MockTurn>) -> Arc<MockProvider> {
    let p = Arc::new(MockProvider::scripted(turns));
    e.assistant_set_provider(Some(p.clone() as Arc<dyn Provider>));
    p
}

fn send(project: &str, text: &str) -> AssistantSend {
    AssistantSend { project: Some(project.into()), text: text.into(), ..Default::default() }
}

fn rect(id: &str) -> Value {
    json!({"scene": "bg-01", "ops": [{"op": "create", "node": {"id": id, "type": "rect", "w": 100, "h": 50, "fill": "#f00"}}]})
}

fn event<'a>(events: &'a [Value], kind: &str) -> &'a Value {
    events.iter().find(|e| e["event"] == kind).unwrap_or_else(|| panic!("no {kind} event in {events:#?}"))
}

/// Wait for a matching assistant event of `thread`.
async fn until(rx: &mut tokio::sync::broadcast::Receiver<kaer_engine::Event>, thread: &str, kind: &str) -> Value {
    let k = kind.to_string();
    let t = thread.to_string();
    collect(rx, 20, move |v| v["type"] == "assistant" && v["thread"] == json!(t), move |v| v["event"] == json!(k)).await.pop().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn send_streams_runs_tools_and_persists_the_thread() {
    let (_d, e) = engine();
    let slug = seed_project(&e, "Rooftop", vec![still("bg-01", 640, 360)]);
    e.set_focus(Some(slug.clone()), Some("bg-01".into()), None).unwrap();
    let provider = mock(
        &e,
        vec![
            MockTurn::new(vec![MockStep::Thinking("A red box.".into()), MockStep::Text("Adding it.".into())]).then(MockStep::ToolCall { name: "edit".into(), input: rect("box") }),
            MockTurn::text("Added a red box."),
        ],
    );
    let mut rx = e.events().subscribe();
    let thread = e.assistant_send(AssistantSend { selection: vec!["sky".into()], ..send(&slug, "Add a red box\nplease") }).await.expect("send");
    assert!(thread.starts_with("th"), "{thread}");

    let mut all = Vec::new();
    let events = collect(
        &mut rx,
        20,
        |v| (v["type"] == "assistant") || v["type"] == "scene.changed",
        |v| v["type"] == "assistant" && v["event"] == "done",
    )
    .await;
    all.extend(events);
    let assistant: Vec<Value> = all.iter().filter(|v| v["type"] == "assistant").cloned().collect();
    let order: Vec<String> = kinds(&assistant).into_iter().filter(|k| k != "usage").collect();
    let pos = |k: &str| order.iter().position(|x| x == k).unwrap_or_else(|| panic!("no {k} in {order:?}"));
    assert!(pos("thinking") < pos("tool_call") && pos("tool_call") < pos("tool_result") && pos("tool_result") < pos("done"), "{order:?}");
    assert_eq!(order.last().map(String::as_str), Some("done"));
    let call = event(&assistant, "tool_call");
    assert_eq!(call["name"], "edit");
    assert_eq!(call["summary"], "edit · 1 op");
    let result = event(&assistant, "tool_result");
    assert_eq!(result["is_error"], false);
    assert_eq!(result["status"], "done");
    assert!(result["text"].as_str().unwrap().starts_with("rev 1"), "{result}");
    let done = event(&assistant, "done");
    assert_eq!(done["cancelled"], false);
    assert_eq!(done["stop_reason"], "end_turn");
    let text: String = assistant.iter().filter(|v| v["event"] == "text").map(|v| v["text"].as_str().unwrap().to_string()).collect();
    assert_eq!(text, "Adding it.Added a red box.");

    // The tool really ran, as the Assistant.
    let s = scene(&e, &slug, "bg-01");
    assert_eq!(s.rev, 1);
    let changed = all.iter().find(|v| v["type"] == "scene.changed").expect("scene.changed");
    assert_eq!(changed["author"], "Assistant");
    assert_eq!(changed["kind"], "assistant");

    // The model saw the system prompt and the per-turn context.
    let reqs = provider.requests();
    assert_eq!(reqs.len(), 2);
    assert!(reqs[0].system.contains("built into the Kaer Studio app"), "{}", reqs[0].system);
    assert_eq!(reqs[0].tool_names.len(), 17);
    let first = reqs[0].messages[0].text();
    assert!(first.starts_with("Add a red box"), "{first}");
    assert!(first.contains(&format!("project: {slug}")) && first.contains("bg-01") && first.contains("selection: sky"), "{first}");

    // Persisted and listed, display-ready.
    let list = e.assistant_threads(Some(&slug)).unwrap();
    let rows = list["threads"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], json!(thread));
    assert_eq!(rows[0]["title"], "Add a red box");
    assert_eq!(rows[0]["running"], false);
    assert_eq!(e.assistant_threads(None).unwrap()["threads"].as_array().unwrap().len(), 1);
    let t = e.assistant_thread(&thread).unwrap();
    assert_eq!(t["project"], json!(slug));
    let msgs = t["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 2, "{t:#}");
    assert_eq!(msgs[0]["role"], "user");
    assert_eq!(msgs[0]["text"], "Add a red box\nplease");
    assert_eq!(msgs[0]["context"]["scene"], "bg-01");
    assert_eq!(msgs[1]["role"], "assistant");
    let parts = msgs[1]["parts"].as_array().unwrap();
    let types: Vec<&str> = parts.iter().map(|p| p["type"].as_str().unwrap()).collect();
    assert_eq!(types, vec!["thinking", "text", "tool", "text"], "{parts:#?}");
    assert_eq!(parts[2]["status"], "done");
    assert_eq!(parts[3]["text"], "Added a red box.");

    // Continue the same thread: the transcript carries over.
    provider.push(MockTurn::text("Sure."));
    let again = e.assistant_send(AssistantSend { thread: Some(thread.clone()), ..send(&slug, "Thanks") }).await.unwrap();
    assert_eq!(again, thread);
    assistant_events(&mut rx, &thread, 20).await;
    let t = e.assistant_thread(&thread).unwrap();
    assert_eq!(t["messages"].as_array().unwrap().len(), 4);
    let last = provider.requests().pop().unwrap();
    assert!(last.messages.len() >= 4, "history is sent: {}", last.messages.len());

    // Delete
    e.assistant_delete(&thread).unwrap();
    assert!(e.assistant_threads(Some(&slug)).unwrap()["threads"].as_array().unwrap().is_empty());
    let gone = e.assistant_thread(&thread).unwrap_err();
    assert_eq!(gone.code.as_str(), "not_found");
    assert!(e.assistant_delete(&thread).is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tool_errors_reach_the_model_and_images_are_thumbnailed() {
    let (_d, e) = engine();
    let slug = seed_project(&e, "Rooftop", vec![still("bg-01", 640, 360)]);
    let provider = mock(
        &e,
        vec![
            MockTurn::tool("edit", json!({"scene": "bg-01", "ops": [{"op": "delete", "target": "nope"}]})),
            MockTurn::tool("render", json!({"scene": "bg-01"})),
            MockTurn::text("Done."),
        ],
    );
    let mut rx = e.events().subscribe();
    let png = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, red_png(600));
    let req = AssistantSend { images: vec![kaer_engine::AssistantImage { mime: "image/png".into(), data: png }], ..send(&slug, "") };
    let thread = e.assistant_send(req).await.unwrap();
    let events = assistant_events(&mut rx, &thread, 30).await;
    let results: Vec<&Value> = events.iter().filter(|v| v["event"] == "tool_result").collect();
    assert_eq!(results.len(), 2, "{events:#?}");
    assert_eq!(results[0]["is_error"], true);
    assert_eq!(results[0]["status"], "error");
    assert!(results[0]["text"].as_str().unwrap().contains("nope"), "{}", results[0]);
    assert_eq!(results[1]["is_error"], false, "{}", results[1]);
    let thumbs = results[1]["images"].as_array().unwrap();
    assert_eq!(thumbs.len(), 1, "render returns a picture");
    assert!(thumbs[0]["data"].as_str().unwrap().len() < 200_000);

    // The second request carried the error text back to the model.
    let reqs = provider.requests();
    let tool_results = reqs[1].messages.last().unwrap();
    assert!(format!("{tool_results:?}").contains("nope"));
    // The attached image reached the model and the display has a thumbnail.
    assert!(format!("{:?}", reqs[0].messages[0]).contains("image/png"));
    let t = e.assistant_thread(&thread).unwrap();
    assert_eq!(t["title"], "Image");
    let img = &t["messages"][0]["images"][0];
    assert!(img["data"].as_str().unwrap().len() > 10, "{img}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn untrusted_servers_wait_for_approval() {
    let (dir, e) = engine();
    let slug = seed_project(&e, "Rooftop", vec![still("bg-01", 640, 360)]);
    let server = serve().await;
    let id = connect(&e, &server, "Test Tools", false).await;
    let echo = || MockTurn::tool("ext", json!({"action": "call", "server": "test-tools", "tool": "echo", "args": {"text": "hi"}}));
    let padded = MockTurn::tool("ext", json!({"action": "call", "server": " test-tools\t", "tool": " echo ", "args": {"text": "hi"}}));
    let provider = mock(
        &e,
        vec![
            echo(),
            MockTurn::text("OK, I won't."),
            echo(),
            MockTurn::text("Done."),
            echo(),
            MockTurn::text("Again."),
            echo(),
            MockTurn::text("Asked."),
            padded,
            MockTurn::text("Padded."),
        ],
    );
    let mut rx = e.events().subscribe();

    // deny → the model gets an error result
    let thread = e.assistant_send(send(&slug, "echo hi")).await.unwrap();
    let ask = until(&mut rx, &thread, "approval").await;
    assert_eq!(ask["server"], "test-tools");
    assert_eq!(ask["tool"], "echo");
    assert!(ask["summary"].as_str().unwrap().contains("test-tools/echo"), "{ask}");
    let call = ask["call"].as_str().unwrap().to_string();
    let t = e.assistant_thread(&thread).unwrap();
    assert_eq!(t["running"], true);
    assert!(e.assistant_approve(&thread, &call, "maybe").is_err());
    assert!(e.assistant_approve(&thread, "toolu_nope", "allow").is_err());
    e.assistant_approve(&thread, &call, "deny").unwrap();
    let events = assistant_events(&mut rx, &thread, 20).await;
    let result = event(&events, "tool_result");
    assert_eq!(result["is_error"], true);
    assert_eq!(result["status"], "denied");
    assert!(format!("{:?}", provider.requests()[1].messages.last().unwrap()).contains("declined"));
    let t = e.assistant_thread(&thread).unwrap();
    let parts = t["messages"][1]["parts"].as_array().unwrap();
    assert_eq!(parts[0]["status"], "denied");
    assert_eq!(parts[0]["server"], "test-tools");

    // always → runs, and the server is trusted from now on (saved)
    e.assistant_send(AssistantSend { thread: Some(thread.clone()), ..send(&slug, "please") }).await.unwrap();
    let ask = until(&mut rx, &thread, "approval").await;
    e.assistant_approve(&thread, ask["call"].as_str().unwrap(), "always").unwrap();
    let events = assistant_events(&mut rx, &thread, 20).await;
    let result = event(&events, "tool_result");
    assert_eq!(result["status"], "done", "{result}");
    assert!(result["text"].as_str().unwrap().contains("echo: hi"), "{result}");
    assert_eq!(connection_row(&e, &id).unwrap()["trusted"], true);
    let raw = std::fs::read_to_string(dir.path().join("config/connections.json")).unwrap();
    assert!(raw.contains("\"trusted\": true") || raw.contains("\"trusted\":true"), "{raw}");

    // trusted → no approval
    e.assistant_send(AssistantSend { thread: Some(thread.clone()), ..send(&slug, "once more") }).await.unwrap();
    let events = assistant_events(&mut rx, &thread, 20).await;
    assert!(!kinds(&events).contains(&"approval".to_string()), "{events:#?}");
    assert_eq!(event(&events, "tool_result")["status"], "done");

    // untrust → the same thread asks again ('always' is not cached per thread)
    person(&e, "ext", json!({"action": "untrust", "id": "test-tools"})).await;
    e.assistant_send(AssistantSend { thread: Some(thread.clone()), ..send(&slug, "after untrust") }).await.unwrap();
    let ask = until(&mut rx, &thread, "approval").await;
    assert_eq!(ask["server"], "test-tools");
    e.assistant_approve(&thread, ask["call"].as_str().unwrap(), "allow").unwrap();
    let events = assistant_events(&mut rx, &thread, 20).await;
    assert_eq!(event(&events, "tool_result")["status"], "done");
    assert_eq!(connection_row(&e, &id).unwrap()["trusted"], false, "allow once does not trust");

    // A whitespace-padded server id still asks (the handler trims it).
    e.assistant_send(AssistantSend { thread: Some(thread.clone()), ..send(&slug, "padded") }).await.unwrap();
    let ask = until(&mut rx, &thread, "approval").await;
    assert_eq!(ask["server"], "test-tools", "{ask}");
    assert_eq!(ask["tool"], "echo", "{ask}");
    e.assistant_approve(&thread, ask["call"].as_str().unwrap(), "deny").unwrap();
    let events = assistant_events(&mut rx, &thread, 20).await;
    assert_eq!(event(&events, "tool_result")["status"], "denied");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_stops_runs_and_waiting_approvals() {
    let (_d, e) = engine();
    let slug = seed_project(&e, "Rooftop", vec![still("bg-01", 640, 360)]);
    let provider = mock(&e, vec![MockTurn::new(vec![MockStep::Text("Thinking about it".into()), MockStep::Delay(Duration::from_secs(30))])]);
    let mut rx = e.events().subscribe();
    let thread = e.assistant_send(send(&slug, "slow one")).await.unwrap();
    until(&mut rx, &thread, "text").await;

    // One run per thread.
    let busy = e.assistant_send(AssistantSend { thread: Some(thread.clone()), ..send(&slug, "again") }).await.unwrap_err();
    assert_eq!(busy.code.as_str(), "conflict");

    e.assistant_cancel(&thread).unwrap();
    let done = until(&mut rx, &thread, "done").await;
    assert_eq!(done["cancelled"], true, "{done}");
    let t = e.assistant_thread(&thread).unwrap();
    assert_eq!(t["running"], false);
    assert_eq!(t["messages"][1]["stop_reason"], "cancelled");
    // Unknown and idle threads: nothing to do.
    e.assistant_cancel(&thread).unwrap();
    e.assistant_cancel("th_unknown").unwrap();

    // Cancel while an approval waits.
    let server = serve().await;
    connect(&e, &server, "Test Tools", false).await;
    provider.push(MockTurn::tool("ext", json!({"action": "call", "server": "test-tools", "tool": "echo", "args": {"text": "x"}})));
    e.assistant_send(AssistantSend { thread: Some(thread.clone()), ..send(&slug, "echo") }).await.unwrap();
    let ask = until(&mut rx, &thread, "approval").await;
    e.assistant_cancel(&thread).unwrap();
    let done = until(&mut rx, &thread, "done").await;
    assert_eq!(done["cancelled"], true, "{done}");
    assert!(e.assistant_approve(&thread, ask["call"].as_str().unwrap(), "allow").is_err(), "the approval is gone");
    let t = e.assistant_thread(&thread).unwrap();
    let parts = t["messages"][3]["parts"].as_array().unwrap();
    assert_eq!(parts.last().unwrap()["status"], "cancelled", "{parts:#?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_key_or_bad_input_is_a_clear_error() {
    let (_d, e) = engine();
    let slug = seed_project(&e, "Rooftop", vec![still("bg-01", 640, 360)]);
    // Default settings: Anthropic, no key stored in the isolated config.
    let err = e.assistant_send(send(&slug, "hi")).await.unwrap_err();
    assert!(err.hint.as_deref().unwrap_or("").contains("Settings > Assistant"), "{err:?}");
    assert!(e.assistant_threads(Some(&slug)).unwrap()["threads"].as_array().unwrap().is_empty());

    mock(&e, vec![]);
    let empty = e.assistant_send(send(&slug, "   ")).await.unwrap_err();
    assert_eq!(empty.at.as_deref(), Some("text"));
    let bad = AssistantSend { images: vec![kaer_engine::AssistantImage { mime: "image/tiff".into(), data: "AAAA".into() }], ..send(&slug, "x") };
    assert_eq!(e.assistant_send(bad).await.unwrap_err().at.as_deref(), Some("images[0].mime"));
    let unknown = AssistantSend { thread: Some("th_missing".into()), ..send(&slug, "x") };
    assert_eq!(e.assistant_send(unknown).await.unwrap_err().code.as_str(), "not_found");
    assert_eq!(e.assistant_send(send("nope", "x")).await.unwrap_err().at.as_deref(), Some("project"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_offline_demo_always_reports_the_mock_model() {
    let (_d, e) = engine();
    let slug = seed_project(&e, "Rooftop", vec![still("bg-01", 640, 360)]);
    // A saved Claude model (the default) must not label the demo provider.
    e.patch_settings(&json!({"assistant": {"provider": "mock", "model": "claude-opus-5-5"}})).unwrap();
    let mut rx = e.events().subscribe();
    let thread = e.assistant_send(send(&slug, "hi")).await.unwrap();
    assistant_events(&mut rx, &thread, 20).await;
    let t = e.assistant_thread(&thread).unwrap();
    assert_eq!(t["provider"], "mock", "{t:#}");
    assert_eq!(t["model"], "mock", "{t:#}");
    assert_eq!(e.assistant_threads(Some(&slug)).unwrap()["threads"][0]["model"], "mock");

    // A scripted mock set in code is the demo provider too.
    mock(&e, vec![MockTurn::text("Sure.")]);
    e.assistant_send(AssistantSend { thread: Some(thread.clone()), ..send(&slug, "again") }).await.unwrap();
    assistant_events(&mut rx, &thread, 20).await;
    assert_eq!(e.assistant_thread(&thread).unwrap()["model"], "mock");
}

/// Session events (as JSON) waiting on `rx`.
fn session_events(rx: &mut tokio::sync::broadcast::Receiver<kaer_engine::Event>) -> Vec<Value> {
    let mut out = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        let v = serde_json::to_value(&ev).unwrap();
        if v["type"] == "session" {
            out.push(v);
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn assistant_sessions_are_named_after_their_thread_and_rest_when_the_run_ends() {
    let (_d, e) = engine();
    let slug = seed_project(&e, "Rooftop", vec![still("bg-01", 640, 360)]);
    e.set_focus(Some(slug.clone()), Some("bg-01".into()), None).unwrap();
    // The offline demo reads, renders, then replies.
    e.patch_settings(&json!({"assistant": {"provider": "mock"}})).unwrap();
    let mut rx = e.events().subscribe();
    let mut presence = e.events().subscribe();
    let first = e.assistant_send(send(&slug, "Paint a quiet harbour at dawn with boats")).await.unwrap();
    let events = assistant_events(&mut rx, &first, 20).await;
    assert!(kinds(&events).contains(&"tool_call".to_string()), "the demo calls tools: {events:#?}");

    let mine = |thread: &str| e.sessions().list().into_iter().find(|s| s.thread.as_deref() == Some(thread)).unwrap_or_else(|| panic!("no session for {thread}"));
    let s = mine(&first);
    assert_eq!(s.kind, CallerKind::Assistant);
    assert_eq!(s.name, "Assistant · Paint a quiet harbour at dawn w…");
    // Idle as soon as `done` arrives, not 30 s later, with no stale activity.
    assert_eq!(s.state, SessionState::Idle, "{s:?}");
    assert_eq!(s.activity, None);
    let evs: Vec<Value> = session_events(&mut presence).into_iter().filter(|v| v["id"] == json!(s.id)).collect();
    assert!(evs.iter().any(|v| v["name"] == "Assistant · Paint a quiet harbour at dawn w…" && v["thread"] == json!(first)), "{evs:#?}");
    assert!(evs.iter().any(|v| v["state"] == "active"), "{evs:#?}");
    assert_eq!(evs.last().unwrap()["state"], "idle", "{evs:#?}");
    let row = e.state().unwrap()["sessions"].as_array().unwrap().iter().find(|r| r["id"] == json!(s.id)).cloned().unwrap();
    assert_eq!((&row["thread"], &row["kind"], &row["state"]), (&json!(first), &json!("assistant"), &json!("idle")), "{row}");

    // A second thread gets its own, distinguishable row; the edit author stays "Assistant".
    let second = e.assistant_send(send(&slug, "Make the sky pink")).await.unwrap();
    assistant_events(&mut rx, &second, 20).await;
    let t = mine(&second);
    assert_eq!(t.name, "Assistant · Make the sky pink");
    assert_ne!(t.id, s.id);
    assert_eq!(t.state, SessionState::Idle);

    // Cancelled runs rest too.
    mock(&e, vec![MockTurn::tool("read", json!({"scene": "bg-01"})), MockTurn::new(vec![MockStep::Text("Hmm".into()), MockStep::Delay(Duration::from_secs(30))])]);
    e.assistant_send(AssistantSend { thread: Some(first.clone()), ..send(&slug, "slow") }).await.unwrap();
    until(&mut rx, &first, "text").await;
    assert_eq!(mine(&first).state, SessionState::Active, "working while the run goes on");
    e.assistant_cancel(&first).unwrap();
    until(&mut rx, &first, "done").await;
    assert_eq!(mine(&first).state, SessionState::Idle);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_huge_tool_result_is_cut_before_it_reaches_the_model() {
    let (dir, e) = engine();
    let slug = seed_project(&e, "Rooftop", vec![still("bg-01", 640, 360)]);
    person(&e, "skills", json!({"action": "create", "name": "big-notes", "description": "Long reference notes", "body": "See references."})).await;
    let refs = dir.path().join("config/skills/big-notes/references");
    std::fs::create_dir_all(&refs).unwrap();
    let huge: String = (0..3000).map(|i| format!("note {i}: keep line weights even across the whole film\n")).collect();
    assert!(huge.len() > 100_000);
    std::fs::write(refs.join("all.md"), &huge).unwrap();
    let provider = mock(&e, vec![MockTurn::tool("skills", json!({"action": "file", "name": "big-notes", "path": "references/all.md"})), MockTurn::text("Read it.")]);
    let mut rx = e.events().subscribe();
    let thread = e.assistant_send(send(&slug, "read the notes")).await.unwrap();
    let events = assistant_events(&mut rx, &thread, 20).await;
    assert_eq!(event(&events, "tool_result")["status"], "done");

    let reqs = provider.requests();
    let text: String = reqs[1]
        .messages
        .iter()
        .flat_map(|m| m.content.iter())
        .filter_map(|b| match b {
            Block::ToolResult { content, .. } => Some(content.iter().filter_map(|c| if let ToolContent::Text { text } = c { Some(text.as_str()) } else { None }).collect::<String>()),
            _ => None,
        })
        .collect();
    assert!(text.starts_with("big-notes/references/all.md ("), "{}", &text[..80]);
    assert!(text.len() < 25 * 1024, "{} bytes reached the model", text.len());
    let last = text.lines().last().unwrap();
    assert!(last.starts_with("… cut ") && last.contains(" chars of "), "{last}");
    assert!(last.contains("skill's other files"), "{last}");
    // The thread stays usable: the next request carried the cut text, not the whole file.
    assert!(!text.contains("note 2999:"));
}

//! End-to-end tests of `hey -x` (PLAN 4.4, TASK-041): the real hey.exe against a fake engine
//! that answers with scripted replies (text, or tool calls streamed in pieces).
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::response::Response;
use axum::routing::{get, post};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Fake {
    /// Replies in order; the last one repeats.
    script: Mutex<Vec<Value>>,
    bodies: Mutex<Vec<Value>>,
}

/// A reply that asks for one tool. The arguments arrive in two pieces, as llama-server sends them.
fn tool(name: &str, args: &str) -> Value {
    json!({"tool": name, "args": args})
}
fn text(t: &str) -> Value {
    json!({"text": t})
}

fn sse(reply: &Value) -> String {
    let chunk = |delta: Value, finish: Value| {
        format!(
            "data: {}\n\n",
            json!({"choices": [{"index": 0, "delta": delta, "finish_reason": finish}]})
        )
    };
    let mut out = String::new();
    if let Some(t) = reply["text"].as_str() {
        out += &chunk(json!({"content": t}), Value::Null);
        out += &chunk(json!({}), "stop".into());
    } else {
        let args = reply["args"].as_str().unwrap();
        let (a, b) = args.split_at(args.len() / 2);
        out += &chunk(
            json!({"tool_calls": [{"index": 0, "id": "c1", "type": "function", "function": {"name": reply["tool"], "arguments": a}}]}),
            Value::Null,
        );
        out += &chunk(
            json!({"tool_calls": [{"index": 0, "function": {"arguments": b}}]}),
            Value::Null,
        );
        out += &chunk(json!({}), "tool_calls".into());
    }
    out += "data: {\"choices\":[],\"usage\":{\"completion_tokens\":3,\"total_tokens\":9},\"timings\":{\"predicted_per_second\":9.5}}\n\n";
    out + "data: [DONE]\n\n"
}

async fn chat(State(f): State<Arc<Fake>>, b: Bytes) -> Response {
    let v: Value = serde_json::from_slice(&b).unwrap();
    f.bodies.lock().unwrap().push(v);
    let reply = {
        let mut s = f.script.lock().unwrap();
        if s.len() > 1 {
            s.remove(0)
        } else {
            s[0].clone()
        }
    };
    Response::builder()
        .header("content-type", "text/event-stream")
        .body(Body::from(sse(&reply)))
        .unwrap()
}

async fn models() -> Response {
    let m = json!({"data": [{"id": "m", "display_name": "Test Model", "loaded": true, "capabilities": {"thinking": "none", "tools": true, "vision": false}},
                            {"id": "plain", "display_name": "No Tools", "loaded": false, "capabilities": {"thinking": "none", "tools": false, "vision": false}}]});
    Response::new(Body::from(m.to_string()))
}

struct T {
    fake: Arc<Fake>,
    port: u16,
    data: PathBuf,
    work: PathBuf,
}

async fn setup(name: &str, script: Vec<Value>) -> T {
    let fake = Arc::new(Fake {
        script: Mutex::new(script),
        ..Default::default()
    });
    let app = Router::new()
        .route("/health", get(|| async { r#"{"app":"hey"}"# }))
        .route("/v1/models", get(models))
        .route("/v1/chat/completions", post(chat))
        .route("/hey/lease", post(|| async { "{}" }))
        .with_state(fake.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let base = std::env::temp_dir().join(format!("hey-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (data, work) = (base.join("data"), base.join("work"));
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(
        data.join("settings.json"),
        json!({"api_port": port}).to_string(),
    )
    .unwrap();
    T {
        fake,
        port,
        data,
        work,
    }
}

impl T {
    /// Runs hey.exe in the work folder with a pipe as stdin (no terminal: questions get "no").
    async fn hey(&self, args: &[&str]) -> Output {
        let (exe, data, work) = (
            env!("CARGO_BIN_EXE_hey"),
            self.data.clone(),
            self.work.clone(),
        );
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        tokio::task::spawn_blocking(move || {
            std::process::Command::new(exe)
                .args(&args)
                .current_dir(&work)
                .env("HEY_DATA_DIR", &data)
                .env("HEY_RUNTIME_DIR", data.join("rt"))
                .env("HTTPS_PROXY", "http://127.0.0.1:9") // a test never reaches the real web
                .env_remove("HEY_DEV")
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap()
        })
        .await
        .unwrap()
    }
    fn bodies(&self) -> Vec<Value> {
        self.fake.bodies.lock().unwrap().clone()
    }
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}
fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}
fn tool_results(body: &Value) -> Vec<String> {
    body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap().to_string())
        .collect()
}
fn s(p: &Path) -> String {
    p.display().to_string().replace('\\', "\\\\")
}

#[tokio::test]
async fn tool_call_then_answer() {
    let t = setup(
        "loop",
        vec![
            tool("list_dir", r#"{"path": "."}"#),
            text("There is one file."),
        ],
    )
    .await;
    std::fs::write(t.work.join("note.txt"), "x").unwrap();
    let o = t.hey(&["-x", "what is here"]).await;
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    assert_eq!(out(&o).trim(), "There is one file.");
    assert!(
        err(&o).contains("· list_dir") && err(&o).contains("1 tool step"),
        "{}",
        err(&o)
    );
    let b = t.bodies();
    assert_eq!(b.len(), 2);
    assert_eq!(b[0]["tools"].as_array().unwrap().len(), 13);
    assert!(
        b[0]["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("Downloads: "),
        "system note"
    );
    // The two argument pieces were joined, the call ran, and its result went back.
    assert!(tool_results(&b[1])[0].contains("note.txt"));
    let asst = &b[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["tool_calls"].is_array())
        .unwrap()["tool_calls"][0];
    assert_eq!(asst["function"]["arguments"], r#"{"path": "."}"#);
    assert_eq!(asst["id"], "c1");
}

#[tokio::test]
async fn the_loop_stops_at_20_steps() {
    let t = setup("max", vec![tool("get_system_info", "{}")]).await;
    let o = t.hey(&["-x", "loop forever"]).await;
    assert_eq!(o.status.code(), Some(1));
    assert!(
        err(&o).contains("Stopped after 20 tool steps"),
        "{}",
        err(&o)
    );
    assert_eq!(t.bodies().len(), 20);
}

#[tokio::test]
async fn the_same_failed_step_is_not_run_again_and_hey_stops() {
    let miss = || tool("read_file", r#"{"path": "none.txt"}"#);
    let t = setup("again", vec![miss(), miss(), miss(), text("never")]).await;
    let o = t.hey(&["-x", "read it"]).await;
    assert_eq!(o.status.code(), Some(1));
    assert!(err(&o).contains("same failed step"), "{}", err(&o));
    let b = t.bodies();
    assert_eq!(b.len(), 3);
    assert!(tool_results(&b[2])[1].contains("it was not run again"));
}

#[tokio::test]
async fn bad_arguments_get_one_retry_then_a_clear_error() {
    let t = setup(
        "bad",
        vec![
            tool("list_dir", r#"{"folder": "."}"#),
            tool("find_files", r#"{"limit": 3}"#),
            text("never"),
        ],
    )
    .await;
    let o = t.hey(&["-x", "list"]).await;
    assert_eq!(o.status.code(), Some(1));
    assert!(
        err(&o).contains("bad tool arguments again") && err(&o).contains("'pattern' is required"),
        "{}",
        err(&o)
    );
    let b = t.bodies();
    assert_eq!(b.len(), 2, "one retry only");
    assert!(
        tool_results(&b[1])[0].contains("unknown argument 'folder'"),
        "the model was told what was wrong"
    );
}

#[tokio::test]
async fn writes_run_inside_deletes_ask_and_nothing_leaves_the_work_folder() {
    let args = |p: &str| format!(r#"{{"path": "{p}", "content": "hi"}}"#);
    // A write inside the work folder needs no question (PLAN 22), even with no terminal.
    let t = setup(
        "write",
        vec![tool("write_file", &args("a.txt")), text("ok")],
    )
    .await;
    t.hey(&["-x", "write a file"]).await;
    assert_eq!(std::fs::read_to_string(t.work.join("a.txt")).unwrap(), "hi");
    // A delete asks; with no terminal the answer is no.
    let t2 = setup(
        "delete",
        vec![tool("delete_path", r#"{"paths": ["b.txt"]}"#), text("ok")],
    )
    .await;
    std::fs::write(t2.work.join("b.txt"), "b").unwrap();
    let o = t2.hey(&["-x", "delete b"]).await;
    assert!(t2.work.join("b.txt").exists());
    assert!(
        err(&o).contains("Recycle Bin") && err(&o).contains("No terminal to answer"),
        "{}",
        err(&o)
    );
    assert!(tool_results(&t2.bodies()[1])[0].contains("The user said no"));
    // --yes outside the work folder: still refused.
    let outside = t.work.parent().unwrap().join("outside.txt");
    let t = setup(
        "write-out",
        vec![tool("write_file", &args(&s(&outside))), text("ok")],
    )
    .await;
    let o = t.hey(&["-x", "-y", "write outside"]).await;
    assert!(
        !outside.exists() && err(&o).contains("outside the work folder"),
        "{}",
        err(&o)
    );
}

#[tokio::test]
async fn shell_command_is_shown_and_not_run_on_no() {
    let t = setup(
        "shell",
        vec![
            tool("run_shell", r#"{"command": "New-Item made.txt"}"#),
            text("ok"),
        ],
    )
    .await;
    let o = t.hey(&["-x", "make a file"]).await;
    assert!(
        err(&o).contains("PowerShell command:") && err(&o).contains("New-Item made.txt"),
        "{}",
        err(&o)
    );
    assert!(!t.work.join("made.txt").exists());
}

/// Safety net (PLAN 69): the model says it cannot search while web search is on, so hey searches itself.
#[tokio::test]
async fn a_model_that_says_it_cannot_search_gets_a_search_and_the_sentence_is_not_printed() {
    let denial = "I don't have a web search tool available, but here is what I know.";
    let t = setup(
        "net",
        vec![text(denial), text("Well,"), text("Final answer.")],
    )
    .await;
    std::fs::write(t.work.join("n.txt"), "secret file words").unwrap();
    let o = t
        .hey(&["-f", "n.txt", "tell", "me", "about", "lahore"])
        .await;
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "Final answer.");
    // The denial, then "search now" (the fake only writes text), then hey's own search.
    let b = t.bodies();
    assert_eq!(b.len(), 3);
    assert_eq!(b[1]["tool_choice"]["function"]["name"], "web_search");
    assert!(b[2].get("tool_choice").is_none());
    assert_eq!(b[0]["messages"], b[1]["messages"]);
    let m = b[2]["messages"].as_array().unwrap();
    let call = &m[m.len() - 2]["tool_calls"][0];
    // Only the typed words go to the web, never the file.
    assert_eq!(
        call["function"],
        json!({"name": "web_search", "arguments": r#"{"query":"tell me about lahore"}"#})
    );
    assert_eq!(m[m.len() - 1]["tool_call_id"], call["id"]);
    assert_eq!(b[0]["messages"][0], m[0]);
    assert_eq!(b[0]["tools"], b[2]["tools"]);

    // The model searches when it must: its own words are used.
    let own = r#"{"query": "Lahore history"}"#;
    let t = setup(
        "net-own",
        vec![text(denial), tool("web_search", own), text("Final.")],
    )
    .await;
    let o = t.hey(&["tell me about lahore"]).await;
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "Final.");
    let m = t.bodies()[2]["messages"].clone();
    let m = m.as_array().unwrap();
    assert_eq!(
        m[m.len() - 2]["tool_calls"][0]["function"]["arguments"],
        own
    );

    // Only once: the second time the sentence stays. Without web search it is true, so it stays too.
    let t = setup("net-once", vec![text(denial)]).await;
    let o = t.hey(&["tell me about lahore"]).await;
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), denial);
    assert_eq!(t.bodies().len(), 3);
    let t = setup("net-off", vec![text(denial)]).await;
    let o = t.hey(&["--no-tools", "tell me about lahore"]).await;
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), denial);
    assert_eq!(t.bodies().len(), 1);
}

#[tokio::test]
async fn web_tools_without_x_none_with_no_tools_and_a_warning_for_models_without_tools() {
    let names = |b: &Value| -> Vec<String> {
        b["tools"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|t| t["function"]["name"].as_str().unwrap().to_string())
                    .collect()
            })
            .unwrap_or_default()
    };
    let t = setup("plain", vec![text("hi")]).await;
    // No -x: only the web tools (setting web_tools, on by default), and no date in the note: it is in its own message.
    t.hey(&["hello"]).await;
    assert_eq!(names(&t.bodies()[0]), ["web_search", "web_fetch"]);
    let sys = t.bodies()[0]["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        sys.starts_with("You are Hey") && !sys.contains(", 20") && sys.contains("web_search"),
        "{sys}"
    );
    assert!(
        sys.contains("You are Hey") && sys.contains("terminal") && !sys.contains("no internet"),
        "{sys}"
    );
    // --no-tools: no tools, but the date is still sent (PLAN 24).
    t.hey(&["--no-tools", "hello"]).await;
    assert!(t.bodies()[1].get("tools").is_none());
    let sys = t.bodies()[1]["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        sys.starts_with("You are Hey")
            && !sys.contains("web_search")
            && sys.contains("no internet access"),
        "{sys}"
    );
    // web_tools false: none without -x; -x still sends all 13.
    assert_eq!(
        t.hey(&["config", "set", "web_tools", "false"])
            .await
            .status
            .code(),
        Some(0)
    );
    t.hey(&["hello"]).await;
    assert!(t.bodies()[2].get("tools").is_none());
    t.hey(&["-x", "hello"]).await;
    assert_eq!(names(&t.bodies()[3]).len(), 13);
    // A model without tool support: a warning only when tools were asked for (-x).
    let o = t.hey(&["-x", "-m", "plain", "hello"]).await;
    assert_eq!(o.status.code(), Some(0));
    assert!(
        err(&o).contains("has no tool support") && t.bodies()[4].get("tools").is_none(),
        "{}",
        err(&o)
    );
    assert_eq!(
        t.hey(&["config", "set", "web_tools", "true"])
            .await
            .status
            .code(),
        Some(0)
    );
    let o = t.hey(&["-m", "plain", "hello"]).await;
    assert!(
        !err(&o).contains("has no tool support") && t.bodies()[5].get("tools").is_none(),
        "{}",
        err(&o)
    );
}

#[tokio::test]
async fn a_continued_chat_shows_the_model_its_earlier_tool_calls() {
    let t = setup(
        "steps",
        vec![
            tool("list_dir", r#"{"path": "."}"#),
            text("One file."),
            text("Yes."),
            text("No tools."),
        ],
    )
    .await;
    std::fs::write(t.work.join("note.txt"), "x").unwrap();
    t.hey(&["-x", "what is here"]).await;
    let o = t.hey(&["-C", "-x", "and now"]).await;
    assert!(err(&o).contains("(2 messages)"), "{}", err(&o));
    t.hey(&["-C", "--no-tools", "again"]).await;
    let b = t.bodies();
    let roles = |i: usize| -> Vec<String> {
        let m = b[i]["messages"].as_array().unwrap();
        m.iter()
            .skip(3) // the system message, and the date question and answer
            .map(|m| m["role"].as_str().unwrap().into())
            .collect()
    };
    assert_eq!(roles(2), ["user", "assistant", "tool", "assistant", "user"]);
    assert_eq!(
        b[2]["messages"][4]["tool_calls"][0]["function"]["name"],
        "list_dir"
    );
    assert!(
        b[2]["messages"][5]["content"]
            .as_str()
            .unwrap()
            .contains("note.txt")
    );
    // A request without tools does not get tool messages.
    assert_eq!(roles(3), ["user", "assistant", "user", "assistant", "user"]);
}

#[tokio::test]
async fn continue_and_chats_commands() {
    let t = setup("chats", vec![text("Paris.")]).await;
    assert_eq!(
        t.hey(&["capital", "of", "france"]).await.status.code(),
        Some(0)
    );
    // -C sends the old question and answer back as context.
    let o = t.hey(&["-C", "and", "of", "italy"]).await;
    assert!(err(&o).contains("Continuing chat"), "{}", err(&o));
    // messages[0] is the web tools note (setting web_tools).
    let all = t.bodies()[1]["messages"].as_array().unwrap().clone();
    assert_eq!(all[0]["role"], "system");
    assert_eq!(all[1]["content"], "What is the date today?");
    let day = all[2]["content"].as_str().unwrap();
    assert!(
        day.starts_with("Today is ") && day.contains(", 20"),
        "{day}"
    );
    let msgs = &all[3..];
    assert_eq!(msgs.len(), 3); // the day is there one time only
    assert_eq!(msgs[0]["content"], "capital of france");
    assert_eq!(msgs[1]["content"], "Paris.");
    assert_eq!(msgs[2]["content"], "and of italy");
    let list = out(&t.hey(&["chats", "list"]).await);
    assert!(list.contains("cli  capital of france"), "{list}");
    let id = list.split_whitespace().next().unwrap().to_string();
    let md = out(&t.hey(&["chats", "export", &id, "--md"]).await);
    assert!(md.starts_with("# capital of france\n\nModel: m\n\n## You\n\ncapital of france\n\n## Assistant\n\nParis.\n"), "{md}");
    assert_eq!(md.matches("## You").count(), 2);
    let json: Value = serde_json::from_str(&out(&t.hey(&["chats", "export", &id]).await)).unwrap();
    assert_eq!(
        (json["hey_export"].as_i64(), json["chat"]["source"].as_str()),
        (Some(1), Some("cli"))
    );
    assert_eq!(
        t.hey(&["chats", "show", "999"]).await.status.code(),
        Some(3)
    );
    let _ = t.port;
}

#[tokio::test]
async fn files_pdf_docx_text_and_images_go_into_the_question() {
    use hey::attach::testdata::{pdf, zip};
    let t = setup("files", vec![text("ok")]).await;
    let d = t.work.join("in");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("a.pdf"), pdf()).unwrap();
    let xml =
        "<w:document><w:body><w:p><w:r><w:t>Docx words</w:t></w:r></w:p></w:body></w:document>";
    std::fs::write(d.join("b.docx"), zip("word/document.xml", xml.as_bytes())).unwrap();
    std::fs::write(d.join("c.csv"), "x,y\n1,2").unwrap();
    std::fs::write(d.join("cat.png"), b"PNGDATA").unwrap();
    let (a, b, c, i) = (
        s(&d.join("a.pdf")),
        s(&d.join("b.docx")),
        s(&d.join("c.csv")),
        s(&d.join("cat.png")),
    );
    let o = t
        .hey(&[
            "--no-tools",
            "-f",
            &a,
            "-f",
            &b,
            "-f",
            &c,
            "-f",
            &i,
            "sum up",
        ])
        .await;
    assert!(o.status.success(), "{}", err(&o));
    let body = &t.bodies()[0];
    let msgs = body["messages"].as_array().unwrap();
    let q = msgs.last().unwrap()["content"].as_str().unwrap();
    assert!(
        q.contains(&format!("File {a}:\n```\nHello PDF world")),
        "{q}"
    );
    assert!(
        q.contains("Docx words") && q.contains("x,y\n1,2") && q.ends_with("sum up"),
        "{q}"
    );
    // The image is copied into <data>\attachments and the question holds the link (the engine expands it).
    let link = q
        .split("](hey-attachment:")
        .nth(1)
        .unwrap()
        .split(')')
        .next()
        .unwrap();
    assert_eq!(
        std::fs::read(t.data.join("attachments").join(link)).unwrap(),
        b"PNGDATA"
    );
    let bad = d.join("x.bin");
    std::fs::write(&bad, b"MZ\0\0").unwrap();
    let o = t.hey(&["-f", &s(&bad), "hi"]).await;
    assert!(
        !o.status.success() && err(&o).contains("not a text file"),
        "{}",
        err(&o)
    );
}

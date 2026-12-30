//! OpenAI-shaped errors (PLAN 5.4) and request checks before anything reaches llama-server.
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hey_core::gguf::Thinking;
use hey_core::models::Model;
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    pub param: Option<String>,
    /// "Prompt too long": its size in tokens. The gateway then tries once more with a bigger context.
    pub tokens: Option<u64>,
}

impl ApiError {
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> ApiError {
        ApiError {
            status,
            code,
            message: message.into(),
            param: None,
            tokens: None,
        }
    }
    pub fn param(mut self, p: impl Into<String>) -> ApiError {
        self.param = Some(p.into());
        self
    }
    pub fn kind(&self) -> &'static str {
        match self.status {
            401 => "authentication_error",
            500.. => "server_error",
            _ => "invalid_request_error",
        }
    }
    pub fn body(&self) -> Value {
        json!({"error": {"message": self.message, "type": self.kind(), "code": self.code, "param": self.param}})
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, axum::Json(self.body())).into_response()
    }
}

pub fn bad_param(name: &str, msg: String) -> ApiError {
    ApiError::new(400, "invalid_parameter", msg).param(name)
}

/// (API name, min, max, must be whole number). PLAN 7.3.
const RANGES: &[(&str, f64, f64, bool)] = &[
    ("temperature", 0.0, 2.0, false),
    ("top_p", 0.0, 1.0, false),
    ("top_k", 0.0, 200.0, true),
    ("min_p", 0.0, 1.0, false),
    ("repeat_penalty", 1.0, 2.0, false),
    ("presence_penalty", -2.0, 2.0, false),
    ("frequency_penalty", -2.0, 2.0, false),
    ("max_tokens", 1.0, 1e9, true),
    ("max_completion_tokens", 1.0, 1e9, true),
    ("top_logprobs", 0.0, 20.0, true),
];

fn fmt(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}

/// Checks a chat/completions/messages body against the model. Returns warnings for `X-Hey-Warning`.
pub fn check(
    body: &Value,
    model: &Model,
    strict: bool,
    chat: bool,
) -> Result<Vec<String>, ApiError> {
    for &(name, min, max, whole) in RANGES {
        let Some(v) = body.get(name) else { continue };
        if v.is_null() {
            continue;
        }
        let Some(x) = v.as_f64() else {
            return Err(bad_param(
                name,
                format!("{name} must be a number, got {v}."),
            ));
        };
        if whole && x.fract() != 0.0 {
            return Err(bad_param(
                name,
                format!("{name} must be a whole number, got {v}."),
            ));
        }
        if x < min || x > max {
            let range = if max >= 1e9 {
                format!("at least {}", fmt(min))
            } else {
                format!("{}–{}", fmt(min), fmt(max))
            };
            return Err(bad_param(
                name,
                format!("{name} must be {range}, got {}.", fmt(x)),
            ));
        }
    }
    if let Some(n) = body.get("n").filter(|n| !n.is_null())
        && n.as_u64() != Some(1)
    {
        return Err(bad_param(
            "n",
            format!("n must be 1, got {n}. Hey makes one answer per request."),
        ));
    }
    let mut warnings = Vec::new();
    if chat {
        let Some(messages) = body.get("messages").and_then(Value::as_array) else {
            return Err(ApiError::new(
                400,
                "invalid_request_error",
                "messages must be a list of messages.",
            )
            .param("messages"));
        };
        if model.mmproj.is_none() {
            for (i, m) in messages.iter().enumerate() {
                for (j, part) in m
                    .get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    let t = part.get("type").and_then(Value::as_str).unwrap_or("");
                    if matches!(t, "image_url" | "input_image" | "image") {
                        return Err(ApiError::new(
                            400,
                            "unsupported_input",
                            format!(
                                "Model '{}' cannot read images. Use a vision model.",
                                model.id
                            ),
                        )
                        .param(format!("messages[{i}].content[{j}]")));
                    }
                }
            }
        }
    }
    let thinking = model.meta.as_ref().map_or(Thinking::None, |m| m.thinking);
    if thinking == Thinking::None && wants_thinking(body) {
        let msg = format!("Model '{}' has no thinking mode.", model.id);
        if strict {
            return Err(ApiError::new(400, "unsupported_parameter", msg).param("reasoning_effort"));
        }
        warnings.push(format!("{msg} Thinking was ignored."));
    }
    Ok(warnings)
}

/// The warning for a slow model that is not MoE. `tps` = its measured speed on this PC, which counts more than a guess
/// from the size (a graphics card makes big ones fast). 10 tokens per second is good (user rule).
pub fn slow_note(model: &Model, tps: Option<f64>) -> Option<String> {
    let slow = !model.moe() && model.size_bytes > SLOW_DENSE && tps.is_none_or(|t| t < 10.0);
    slow.then(|| {
        format!(
            "Model '{}' is not a MoE model. It can be slow on this CPU.",
            model.id
        )
    })
}

/// A model that is not MoE reads its whole file for each word. Up to this size it is still fast (the window: `slowDense`).
pub const SLOW_DENSE: u64 = 3_000_000_000;

fn wants_thinking(body: &Value) -> bool {
    body.pointer("/chat_template_kwargs/enable_thinking") == Some(&Value::Bool(true))
        || body
            .get("reasoning_effort")
            .and_then(Value::as_str)
            .is_some_and(|e| e != "none")
}

/// From this many parameters on (all of them, not only the active ones) a model gets the longer Low thinking.
const BIG: u64 = 5_000_000_000;

/// The most tokens a model may think for `reasoning_effort` (user choice). None = no limit. Models with levels of
/// their own (gpt-oss) learned them, so they get no limit from Hey.
fn think_budget(effort: &str, big: bool) -> Option<u32> {
    match effort {
        "minimal" | "low" => Some(if big { 512 } else { 256 }),
        "medium" => Some(1024),
        _ => None,
    }
}

/// Ends the thinking after `tokens`. `message` is the last thought, so the model does not stop in the middle.
fn limit_thinking(body: &mut Value, tokens: u32, message: &str) {
    if body
        .get("thinking_budget_tokens")
        .is_none_or(Value::is_null)
    {
        body["thinking_budget_tokens"] = tokens.into();
        body["reasoning_budget_message"] = message.into();
    }
}

/// Maps OpenAI-style thinking fields to what llama.cpp templates read (PLAN 5.1).
pub fn map_thinking(body: &mut Value, model: &Model) {
    let thinking = model.meta.as_ref().map_or(Thinking::None, |m| m.thinking);
    let Some(effort) = body
        .get("reasoning_effort")
        .and_then(Value::as_str)
        .map(String::from)
    else {
        return;
    };
    let kwargs = body
        .as_object_mut()
        .unwrap()
        .entry("chat_template_kwargs")
        .or_insert_with(|| json!({}));
    let Some(kw) = kwargs.as_object_mut() else {
        return;
    };
    match (thinking, effort.as_str()) {
        (_, "none") => {
            kw.insert("enable_thinking".into(), false.into());
        }
        (Thinking::Toggle, _) => {
            kw.insert("enable_thinking".into(), true.into());
        }
        (Thinking::Effort, e) => {
            kw.insert("reasoning_effort".into(), e.into());
        }
        _ => {}
    }
    if effort == "none" || thinking != Thinking::Effort {
        body.as_object_mut().unwrap().remove("reasoning_effort");
    }
    let big = (model.meta.as_ref()).is_some_and(|m| m.total_params >= BIG);
    if matches!(thinking, Thinking::Toggle | Thinking::AlwaysOn)
        && let Some(n) = think_budget(&effort, big)
    {
        limit_thinking(
            body,
            n,
            "\n\nI have thought enough. Now I write the answer.",
        );
    }
}

/// Nemotron decides about tools in its thinking: with thinking off it called web_search for 0 of 5 web questions,
/// with thinking on for 5 of 5, but then normal answers took 4 times longer. So a request with tools and thinking
/// off gets a short thinking (measured: 32 tokens 5 of 5, 20 tokens 5 of 6, 12 tokens 3 of 6). Other models
/// (Qwen3, Ling) call tools without thinking.
pub fn short_thinking(body: &mut Value, model: &Model) {
    let off = body.pointer("/chat_template_kwargs/enable_thinking") == Some(&Value::Bool(false));
    let tools = body["tools"].as_array().is_some_and(|t| !t.is_empty());
    if off && tools && is_nemotron(model) {
        body["chat_template_kwargs"]["enable_thinking"] = true.into();
        limit_thinking(body, 32, "... If a tool can get this, I call it now.");
    }
}

/// Hey's own chats send the old thoughts along. Nemotron keeps them in its text, and it cannot go back: without them it
/// reads its last answer again. Other models do not need them.
pub fn drop_thoughts(body: &mut Value, model: &Model) {
    if is_nemotron(model) {
        return;
    }
    let msgs = body.get_mut("messages").and_then(Value::as_array_mut);
    for m in msgs.into_iter().flatten().filter_map(Value::as_object_mut) {
        m.remove("reasoning_content");
    }
}

fn is_nemotron(model: &Model) -> bool {
    model
        .meta
        .as_ref()
        .is_some_and(|m| m.arch.starts_with("nemotron"))
}

/// Nemotron ends at once (an empty answer) when it should think but an old answer in the chat shows no
/// thinking, so such an answer gets a short filler (measured: 8 of 8 empty without it, 0 of 16 with it). It copies
/// the filler too: with "Okay." it searched for 5 of 10 web questions, with a sentence for 8 of 10.
pub fn old_thoughts(body: &mut Value, model: &Model) {
    let off = body.pointer("/chat_template_kwargs/enable_thinking") == Some(&Value::Bool(false));
    if !is_nemotron(model) || off {
        return;
    }
    let msgs = body.get_mut("messages").and_then(Value::as_array_mut);
    for m in msgs
        .into_iter()
        .flatten()
        .filter(|m| m["role"] == "assistant")
    {
        if m["reasoning_content"]
            .as_str()
            .unwrap_or("")
            .trim()
            .is_empty()
        {
            m["reasoning_content"] = "I know this, so I answer directly.".into();
        }
    }
}

/// Qwen3 with thinking off starts each answer with an empty think block, but its template leaves that
/// block out of old answers. The text then differs from what the model has in its cache, and it reads
/// the whole last answer again. This puts the block back, so only the new text is read.
pub fn keep_empty_think(body: &mut Value, model: &Model) {
    let off = body.pointer("/chat_template_kwargs/enable_thinking") == Some(&Value::Bool(false));
    if !off || !model.meta.as_ref().is_some_and(|m| m.drops_empty_think) {
        return;
    }
    let Some(msgs) = body.get_mut("messages").and_then(Value::as_array_mut) else {
        return;
    };
    let last_user = msgs.iter().rposition(|m| m["role"] == "user").unwrap_or(0);
    for (i, m) in msgs.iter_mut().enumerate() {
        let text = match &m["content"] {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            _ => continue,
        };
        let has = m["reasoning_content"]
            .as_str()
            .is_some_and(|r| !r.trim().is_empty());
        if m["role"] != "assistant" || has || text.contains("</think>") {
            continue;
        }
        // Not empty, so the template does not cut the text at </think>; it strips the line break.
        m["reasoning_content"] = "\n".into();
        // After the last question (tool steps) the template writes the block itself.
        if i < last_user {
            // Before a tool call without text, the template adds the second line break.
            let end = if text.is_empty() { "\n" } else { "\n\n" };
            m["content"] = format!("<think>\n\n</think>{end}{text}").into();
        }
    }
}

/// Tool calls in the history whose arguments are not valid JSON (the model wrote them wrong, or the
/// token limit cut them) become `{}`: llama-server refuses the whole request otherwise, so the model
/// could never read the tool error and try again.
pub fn fix_tool_args(body: &mut Value) {
    let msgs = body.get_mut("messages").and_then(Value::as_array_mut);
    for call in msgs
        .into_iter()
        .flatten()
        .filter_map(|m| m.get_mut("tool_calls").and_then(Value::as_array_mut))
        .flatten()
    {
        if let Some(a) = call.pointer_mut("/function/arguments")
            && a.as_str()
                .is_some_and(|s| serde_json::from_str::<Value>(s).is_err())
        {
            *a = "{}".into();
        }
    }
}

/// llama-server's "prompt too long" error -> PLAN 5.4 shape. Other upstream errors keep their text.
pub fn map_upstream_error(status: u16, body: &[u8], ctx: u32) -> ApiError {
    let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let msg = v
        .pointer("/error/message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let etype = v
        .pointer("/error/type")
        .and_then(Value::as_str)
        .unwrap_or("");
    if etype.contains("exceed_context") || msg.contains("exceeds the available context") {
        let n = v.pointer("/error/n_prompt_tokens").and_then(Value::as_u64);
        let c = v
            .pointer("/error/n_ctx")
            .and_then(Value::as_u64)
            .unwrap_or(ctx as u64);
        let head = n.map_or("The prompt is too long".to_string(), |n| {
            format!("Prompt is {n} tokens")
        });
        let mut err = ApiError::new(
            400,
            "context_length_exceeded",
            format!("{head}. Context is {c}. Raise the context in Settings (or hey -c) or shorten the chat."),
        )
        .param("messages");
        err.tokens = n;
        return err;
    }
    let text = if msg.is_empty() {
        String::from_utf8_lossy(body).chars().take(500).collect()
    } else {
        msg
    };
    ApiError::new(
        if status >= 400 { status } else { 502 },
        "engine_error",
        format!("llama-server: {text}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use hey_core::gguf::Gguf;

    fn model(experts: u32, template: &str, vision: bool) -> Model {
        let bytes = hey_core::gguf::testutil::model("x", experts, template);
        let meta = Gguf::parse(std::io::Cursor::new(bytes)).unwrap().meta();
        Model {
            id: "m".into(),
            path: "m.gguf".into(),
            size_bytes: 1,
            mmproj: vision.then(|| "mmproj.gguf".into()),
            meta: Some(meta),
            error: None,
            from: None,
        }
    }

    #[test]
    fn ranges() {
        let m = model(8, "", false);
        let e = check(&json!({"messages":[], "temperature": 5}), &m, false, true).unwrap_err();
        assert_eq!(
            (e.status, e.code, e.param.as_deref()),
            (400, "invalid_parameter", Some("temperature"))
        );
        assert_eq!(e.message, "temperature must be 0–2, got 5.");
        assert!(check(&json!({"messages":[], "top_k": 2.5}), &m, false, true).is_err());
        assert!(check(&json!({"messages":[], "max_tokens": 0}), &m, false, true).is_err());
        assert!(
            check(
                &json!({"messages":[], "temperature": "hot"}),
                &m,
                false,
                true
            )
            .is_err()
        );
        assert!(
            check(
                &json!({"messages":[], "temperature": 0.7, "top_p": 1, "seed": 4, "stop": ["x"]}),
                &m,
                false,
                true
            )
            .is_ok()
        );
    }

    #[test]
    fn n_must_be_one() {
        let m = model(8, "", false);
        let e = check(&json!({"messages":[], "n": 2}), &m, false, true).unwrap_err();
        assert_eq!((e.status, e.code), (400, "invalid_parameter"));
        assert!(check(&json!({"messages":[], "n": 1}), &m, false, true).is_ok());
    }

    #[test]
    fn image_to_text_model() {
        let msgs = json!({"messages":[{"role":"user","content":"hi"},{"role":"assistant","content":"yo"},
            {"role":"user","content":[{"type":"text","text":"what"},{"type":"image_url","image_url":{"url":"data:,"}}]}]});
        let e = check(&msgs, &model(8, "", false), false, true).unwrap_err();
        assert_eq!(
            (e.status, e.code, e.param.as_deref()),
            (400, "unsupported_input", Some("messages[2].content[1]"))
        );
        assert!(e.message.contains("cannot read images"));
        assert!(check(&msgs, &model(8, "", true), false, true).is_ok());
    }

    #[test]
    fn nemotron_old_answers_get_a_thinking_filler() {
        let run = |arch: &str, on: bool| {
            let mut m = model(8, "enable_thinking", false);
            m.meta.as_mut().unwrap().arch = arch.into();
            let mut b = json!({"chat_template_kwargs": {"enable_thinking": on}, "messages": [{"role": "user", "content": "a"},
                {"role": "assistant", "content": "b"}, {"role": "assistant", "content": "c", "reasoning_content": "mine"}]});
            old_thoughts(&mut b, &m);
            [0, 1, 2].map(|i| b["messages"][i].get("reasoning_content").cloned())
        };
        assert_eq!(
            run("nemotron_h_moe", true),
            [
                None,
                Some("I know this, so I answer directly.".into()),
                Some("mine".into())
            ]
        );
        assert_eq!(run("nemotron_h_moe", false)[1], None);
        assert_eq!(run("qwen3moe", true)[1], None);
    }

    #[test]
    fn only_nemotron_gets_the_old_thoughts() {
        let run = |arch: &str| {
            let mut m = model(8, "enable_thinking", false);
            m.meta.as_mut().unwrap().arch = arch.into();
            let mut b = json!({"messages": [{"role": "assistant", "content": "a", "reasoning_content": "t"}]});
            drop_thoughts(&mut b, &m);
            b["messages"][0].get("reasoning_content").is_some()
        };
        assert!(run("nemotron_h_moe") && !run("qwen3moe"));
    }

    #[test]
    fn qwen_old_answers_keep_the_empty_think_block() {
        let run = |drops: bool, on: bool| {
            let mut m = model(8, "enable_thinking", false);
            m.meta.as_mut().unwrap().drops_empty_think = drops;
            let mut b = json!({"chat_template_kwargs": {"enable_thinking": on}, "messages": [{"role": "user", "content": "a"},
                {"role": "assistant", "content": "b"}, {"role": "assistant", "content": null, "tool_calls": []},
                {"role": "user", "content": "c"}, {"role": "assistant", "content": "step", "tool_calls": []}]});
            let before = b.clone();
            keep_empty_think(&mut b, &m);
            (b != before, b)
        };
        let (changed, b) = run(true, false);
        assert!(changed);
        assert_eq!(b["messages"][1]["content"], "<think>\n\n</think>\n\nb");
        assert_eq!(b["messages"][2]["content"], "<think>\n\n</think>\n");
        assert_eq!(b["messages"][3]["content"], "c");
        assert_eq!(b["messages"][4]["content"], "step");
        assert_eq!(b["messages"][4]["reasoning_content"], "\n");
        assert!(!run(true, true).0 && !run(false, false).0);
    }

    #[test]
    fn nemotron_gets_a_short_thinking_only_with_tools_and_thinking_off() {
        let run = |arch: &str, on: bool, tools: Value| {
            let mut m = model(8, "enable_thinking", false);
            m.meta.as_mut().unwrap().arch = arch.into();
            let mut b = json!({"chat_template_kwargs": {"enable_thinking": on}, "tools": tools});
            short_thinking(&mut b, &m);
            (
                b["chat_template_kwargs"]["enable_thinking"] == true,
                b["thinking_budget_tokens"].as_u64(),
            )
        };
        let t = json!([{"type": "function"}]);
        assert_eq!(run("nemotron_h_moe", false, t.clone()), (true, Some(32)));
        assert_eq!(run("nemotron_h_moe", true, t.clone()), (true, None));
        assert_eq!(run("nemotron_h_moe", false, json!([])), (false, None));
        assert_eq!(run("nemotron_h_moe", false, Value::Null), (false, None));
        assert_eq!(run("qwen3moe", false, t), (false, None));
    }

    #[test]
    fn broken_tool_arguments_in_the_history_become_empty() {
        let call = |a: Value| json!({"function": {"name": "f", "arguments": a}});
        let mut b = json!({"messages": [{"role": "user", "content": "x"}, {"role": "assistant", "tool_calls":
            [call("{\"q\": \"la".into()), call("{\"q\": 1}".into()), call(json!({"q": 1}))]}]});
        fix_tool_args(&mut b);
        let args = |i: usize| b["messages"][1]["tool_calls"][i]["function"]["arguments"].clone();
        assert_eq!(args(0), "{}");
        assert_eq!(args(1), "{\"q\": 1}");
        assert_eq!(args(2), json!({"q": 1}));
        let mut raw = json!({"prompt": "x"});
        fix_tool_args(&mut raw);
        assert_eq!(raw, json!({"prompt": "x"}));
    }

    #[test]
    fn thinking_on_model_without_it() {
        let body = json!({"messages":[], "reasoning_effort":"high"});
        let w = check(&body, &model(8, "plain", false), false, true).unwrap();
        assert!(w[0].contains("no thinking"));
        let e = check(&body, &model(8, "plain", false), true, true).unwrap_err();
        assert!(!e.message.contains("ignored"));
        assert_eq!((e.status, e.code), (400, "unsupported_parameter"));
        assert!(
            check(&body, &model(8, "enable_thinking", false), true, true)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn non_moe_warns() {
        let mut m = model(0, "", false);
        m.size_bytes = SLOW_DENSE + 1;
        assert!(slow_note(&m, None).unwrap().contains("not a MoE"));
        assert!(slow_note(&m, Some(9.9)).is_some());
        assert!(slow_note(&m, Some(10.0)).is_none()); // measured: fast on this PC
        // Small: fast enough without MoE.
        m.size_bytes = SLOW_DENSE;
        assert!(slow_note(&m, None).is_none());
        assert!(slow_note(&m, Some(1.8)).is_none()); // one slow answer right after the load
    }

    #[test]
    fn reasoning_effort_none_turns_thinking_off() {
        let m = model(8, "enable_thinking", false);
        let mut b = json!({"reasoning_effort":"none"});
        map_thinking(&mut b, &m);
        assert_eq!(b, json!({"chat_template_kwargs":{"enable_thinking":false}}));
        let mut b = json!({"reasoning_effort":"high"});
        map_thinking(&mut b, &m);
        assert_eq!(b, json!({"chat_template_kwargs":{"enable_thinking":true}}));
        let budget = |template: &str, effort: &str| {
            let mut b = json!({"reasoning_effort": effort});
            map_thinking(&mut b, &model(8, template, false));
            b["thinking_budget_tokens"].as_u64()
        };
        let low = |params: u64| {
            let mut m = model(8, "enable_thinking", false);
            m.meta.as_mut().unwrap().total_params = params;
            let mut b = json!({"reasoning_effort": "low"});
            map_thinking(&mut b, &m);
            b["thinking_budget_tokens"].as_u64()
        };
        assert_eq!(low(2_000_000_000), Some(256));
        assert_eq!(low(BIG - 1), Some(256));
        assert_eq!(low(BIG), Some(512));
        assert_eq!(budget("enable_thinking", "medium"), Some(1024));
        assert_eq!(budget("<think>", "medium"), Some(1024));
        assert_eq!(budget("enable_thinking", "none"), None);
        assert_eq!(budget("reasoning_effort", "low"), None);
        // An app that sets its own limit keeps it.
        let mut b = json!({"reasoning_effort":"low", "thinking_budget_tokens": 50});
        map_thinking(&mut b, &m);
        assert_eq!(b["thinking_budget_tokens"], 50);
        let mut b = json!({"reasoning_effort":"low"});
        map_thinking(&mut b, &model(8, "reasoning_effort", false));
        assert_eq!(
            b,
            json!({"reasoning_effort":"low","chat_template_kwargs":{"reasoning_effort":"low"}})
        );
    }

    #[test]
    fn upstream_context_error_is_mapped() {
        let up = br#"{"error":{"code":400,"message":"request (9120 tokens) exceeds the available context size (8192 tokens)","type":"exceed_context_size_error","n_prompt_tokens":9120,"n_ctx":8192}}"#;
        let e = map_upstream_error(400, up, 8192);
        assert_eq!((e.status, e.code), (400, "context_length_exceeded"));
        assert!(
            e.message
                .starts_with("Prompt is 9120 tokens. Context is 8192.")
        );
    }
}

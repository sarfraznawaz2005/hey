//! Think tags at the start of an answer. After Hey's limit ended the real thought, some models (Qwen3.5) start their
//! answer with an empty `<think></think>`: their template writes one before each answer without thinking.
//! Others write their thought in tags of their own (`<thought>`, `<answer>`), which the engine does not know.
//! Every chat answer goes through here, so the app, the CLI and other apps never see it.
use axum::body::Bytes;
use serde_json::{Value, json};
use std::collections::HashMap;

/// Each tag that starts a thought, and the tag that ends it. Liquid 8B Coder sometimes writes `<thought>`.
const THOUGHTS: [(&str, &str); 2] = [("<think>", "</think>"), ("<thought>", "</thought>")];
const ANSWER: (&str, &str) = ("<answer>", "</answer>");
/// Between a thought and the next tag.
const LABELS: [&str; 2] = ["**Answer:**", "**Final Answer:**"];

/// Takes think blocks off the start of one answer. Words in them are a thought. After such a thought, an `<answer>`
/// around the real answer goes away too. Later tags stay, and so does a sentence that starts with the word "<think>".
#[derive(Default)]
struct Filter {
    held: String,
    at: At,
    /// Only an empty block goes away: `/v1/messages` has no place for a thought after the text started.
    empty_only: bool,
    /// The tag that ends the thought we are in.
    close: &'static str,
    /// A thought with words was there.
    thought: bool,
    /// `<answer>` was taken off, so an `</answer>` at the very end goes too.
    wrapped: bool,
}

#[derive(Default, PartialEq)]
enum At {
    #[default]
    Start,
    Think,
    After,
    Text,
}

/// What a text starts with.
enum Head<'a> {
    /// It may still become a tag.
    Wait,
    /// The tag that ends the thought, and the words after the opening tag.
    Thought(&'static str, &'a str),
    Answer(&'a str),
    Text,
}

/// How many bytes at the end of `s` may be the start of `tag`.
fn piece(s: &str, tag: &str) -> usize {
    let n = (1..tag.len()).rev().find(|n| s.ends_with(&tag[..*n]));
    n.unwrap_or(0)
}

fn starts_with_thought(s: &str) -> bool {
    let s = s.trim_start();
    THOUGHTS.iter().any(|(open, _)| s.starts_with(open))
}

/// `s` without a label in front, or None when it may still become one.
fn skip_label(s: &str) -> Option<&str> {
    if let Some(rest) = LABELS.iter().find_map(|l| s.strip_prefix(l)) {
        return Some(rest.trim_start());
    }
    (!LABELS.iter().any(|l| l.starts_with(s))).then_some(s)
}

impl Filter {
    fn head<'a>(&self, s: &'a str) -> Head<'a> {
        let mut s = s.trim_start();
        if self.thought {
            match skip_label(s) {
                Some(rest) => s = rest,
                None => return Head::Wait,
            }
        }
        for (open, close) in THOUGHTS {
            if open.starts_with(s) {
                return Head::Wait;
            }
            if let Some(inside) = s.strip_prefix(open) {
                let words = inside.trim_start();
                if close.starts_with(words) && words != close {
                    return Head::Wait;
                }
                let space = &inside[..inside.len() - words.len()];
                let real = space.contains('\n') && !self.empty_only;
                return if words.starts_with(close) || real {
                    Head::Thought(close, words)
                } else {
                    Head::Text
                };
            }
        }
        if self.thought {
            if ANSWER.0.starts_with(s) {
                return Head::Wait;
            }
            if let Some(inside) = s.strip_prefix(ANSWER.0) {
                let words = inside.trim_start();
                let space = &inside[..inside.len() - words.len()];
                if space.is_empty() && !words.is_empty() || space.contains('\n') {
                    return Head::Answer(words);
                }
                // "<answer> is a tag" is a sentence.
                return if words.is_empty() {
                    Head::Wait
                } else {
                    Head::Text
                };
            }
        }
        Head::Text
    }

    /// (answer, thought)
    fn push(&mut self, t: &str) -> (String, String) {
        let mut thought = String::new();
        self.held.push_str(t);
        loop {
            match self.at {
                At::Start | At::After => {
                    if self.at == At::After {
                        self.held = self.held.trim_start().to_string();
                    }
                    match self.head(&self.held) {
                        Head::Wait => break,
                        Head::Thought(close, words) => {
                            let words = words.to_string();
                            if !words.starts_with(close) {
                                if self.thought {
                                    thought += "\n\n";
                                }
                                self.thought = true;
                            }
                            (self.held, self.close, self.at) = (words, close, At::Think);
                        }
                        Head::Answer(words) => {
                            self.held = words.to_string();
                            self.wrapped = true;
                            self.at = At::Text;
                        }
                        Head::Text => self.at = At::Text,
                    }
                }
                At::Think => {
                    let Some(end) = self.held.find(self.close) else {
                        // The tag may come in pieces.
                        let upto = self.held.len() - piece(&self.held, self.close);
                        thought.extend(self.held.drain(..upto));
                        break;
                    };
                    thought += &self.held[..end];
                    self.held.drain(..end + self.close.len());
                    self.at = At::After;
                }
                At::Text => {
                    let mut upto = self.held.len();
                    if self.wrapped {
                        // `</answer>` may be the end of the answer.
                        let s = self.held.trim_end();
                        upto = match s.strip_suffix(ANSWER.1) {
                            Some(s) => s.len(),
                            None => upto - piece(&self.held, ANSWER.1),
                        };
                    }
                    return (self.held.drain(..upto).collect(), thought);
                }
            }
        }
        (String::new(), thought)
    }

    /// The answer is over, or a tool call comes: what was held back.
    fn end(&mut self) -> (String, String) {
        let s = std::mem::take(&mut self.held);
        let text = match std::mem::replace(&mut self.at, At::Text) {
            At::Think => return (String::new(), s),
            At::Text => s.trim_end() != ANSWER.1,
            At::Start => !starts_with_thought(&s),
            At::After => {
                let rest = skip_label(&s).unwrap_or(&s);
                !starts_with_thought(rest) && !(self.thought && rest.starts_with(ANSWER.0))
            }
        };
        (if text { s } else { String::new() }, String::new())
    }
}

/// The items of a list. (`v[key]` would write a missing key into the answer as null.)
fn list<'a>(v: &'a mut Value, key: &str) -> impl Iterator<Item = &'a mut Value> {
    let all = v.get_mut(key).and_then(Value::as_array_mut);
    all.into_iter().flatten()
}

fn add(v: &mut Value, key: &str, more: &str) {
    if !more.is_empty() {
        v[key] = (v[key].as_str().unwrap_or("").to_string() + more).into();
    }
}

/// A whole answer (no stream). Not changed when no answer starts with the tag.
pub fn whole(b: Bytes) -> Bytes {
    let Ok(mut v) = serde_json::from_slice::<Value>(&b) else {
        return b;
    };
    let mut changed = false;
    let mut clean = |v: &mut Value, key: &str, empty_only: bool| {
        let Some(old) = v[key].as_str().filter(|t| starts_with_thought(t)) else {
            return;
        };
        let mut f = Filter {
            empty_only,
            ..Default::default()
        };
        let (mut text, mut thought) = f.push(old);
        let (a, b) = f.end();
        text += &a;
        thought += &b;
        if text != old {
            v[key] = text.into();
            add(v, "reasoning_content", &thought);
            changed = true;
        }
    };
    for c in list(&mut v, "choices") {
        clean(&mut c["message"], "content", false);
    }
    for c in list(&mut v, "content") {
        if c["type"] == "text" {
            clean(c, "text", true);
        }
    }
    if changed { v.to_string().into() } else { b }
}

/// A streamed answer. Lines without a change go on byte for byte.
#[derive(Default)]
pub struct Stream {
    line: Vec<u8>,
    /// Per answer (`n` > 1) or per content block of `/v1/messages`.
    filters: HashMap<u64, Filter>,
}

impl Stream {
    pub fn push(&mut self, b: &[u8]) -> Bytes {
        let mut out = vec![];
        for part in b.split_inclusive(|c| *c == b'\n') {
            self.line.extend_from_slice(part);
            if part.ends_with(b"\n") {
                let line = std::mem::take(&mut self.line);
                match self.change(&line) {
                    Some(new) => out.extend(new.into_bytes()),
                    None => out.extend(line),
                }
            }
        }
        out.into()
    }

    /// The stream is over: a last line without a line break.
    pub fn end(&mut self) -> Bytes {
        std::mem::take(&mut self.line).into()
    }

    /// None: the line stays as it is.
    fn change(&mut self, line: &[u8]) -> Option<String> {
        let line = std::str::from_utf8(line).ok()?;
        if line.trim_end() == "event: content_block_stop" {
            return self.block_ends(line);
        }
        let mut v: Value = serde_json::from_str(line.strip_prefix("data:")?).ok()?;
        let mut changed = false;
        if v["type"] == "content_block_delta" {
            let f = (self.filters.entry(v["index"].as_u64()?)).or_insert(Filter {
                empty_only: true,
                ..Default::default()
            });
            let old = v["delta"]["text"].as_str()?;
            let (text, _) = f.push(old);
            changed = text != old;
            if changed {
                v["delta"]["text"] = text.into();
            }
        }
        for c in list(&mut v, "choices") {
            let f = self.filters.entry(c["index"].as_u64().unwrap_or(0));
            let f = f.or_default();
            let old = c["delta"]["content"].as_str().unwrap_or("").to_string();
            let (mut text, mut thought) = f.push(&old);
            if !c["finish_reason"].is_null() || c["delta"]["tool_calls"].is_array() {
                let (a, b) = f.end();
                text += &a;
                thought += &b;
            }
            if text != old {
                c["delta"]["content"] = text.into();
                changed = true;
            }
            if !thought.is_empty() {
                add(&mut c["delta"], "reasoning_content", &thought);
                changed = true;
            }
        }
        changed.then(|| format!("data: {v}\n"))
    }

    /// `/v1/messages`: a short text like "<" was held back until its block ends.
    fn block_ends(&mut self, line: &str) -> Option<String> {
        let mut out = String::new();
        for (i, f) in &mut self.filters {
            let (text, _) = f.end();
            if !text.is_empty() {
                let d = json!({"type": "content_block_delta", "index": i, "delta": {"type": "text_delta", "text": text}});
                out += &format!("event: content_block_delta\ndata: {d}\n\n");
            }
        }
        (!out.is_empty()).then(|| out + line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn think_tags_at_the_start_are_no_answer() {
        let run = |parts: &[&str]| {
            let mut f = Filter::default();
            let mut out = (String::new(), String::new());
            for p in parts {
                let (a, b) = f.push(p);
                out.0 += &a;
                out.1 += &b;
            }
            let (a, b) = f.end();
            (out.0 + &a, out.1 + &b)
        };
        let is = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(run(&["<think>\n\n</think>\n\nHi"]), is("Hi", ""));
        let pieces = ["<th", "ink>", "\n\n", "</thi", "nk>", "\n\n", "Hi", " you"];
        assert_eq!(run(&pieces), is("Hi you", ""));
        assert_eq!(
            run(&["<think>\nI see é", ".</th", "ink>\nHi"]),
            is("Hi", "I see é.")
        );
        assert_eq!(run(&["<think>\n\n</think>"]), is("", ""));
        // Liquid 8B Coder, once.
        let liquid = "<thought>\nOkay, é.\n</thought>\n**Answer:**  \n<thought>\nMore.\n</thought>\n**Final Answer:**  \n<answer>  \nTo make <b>, you\n</answer>";
        let clean = is("To make <b>, you\n", "Okay, é.\n\n\nMore.\n");
        let t = "<thought>\nHm.</thought>\n";
        let with = |rest: &str| format!("{t}{rest}");
        for (s, want) in [
            (liquid.to_string(), clean),
            (with("<answer>42</answer>\n"), is("42", "Hm.")),
            (with("<answer>\nA </answer> b"), is("A </answer> b", "Hm.")),
            (with("<answer>\n1 </ans"), is("1 </ans", "Hm.")),
            (with("<answer> is a tag."), is("<answer> is a tag.", "Hm.")),
            (with("**Answer:** 42"), is("**Answer:** 42", "Hm.")),
            (with("**Answer:**"), is("**Answer:**", "Hm.")),
            (with("**Bold**"), is("**Bold**", "Hm.")),
            (with("**Answer:**\n<answer>"), is("", "Hm.")),
            (
                with("Hi <thought>\nx</thought>"),
                is("Hi <thought>\nx</thought>", "Hm."),
            ),
            ("<thought>\n</thought>\nHi".into(), is("Hi", "")),
        ] {
            assert_eq!(run(&[&s]), want);
            let letters: Vec<String> = s.chars().map(String::from).collect();
            let letters: Vec<&str> = letters.iter().map(String::as_str).collect();
            assert_eq!(run(&letters), want);
        }
        for s in [
            "<think> is a tag.",
            "Use <think>\n\n</think>.",
            "  <b>",
            "<thought> is a tag.",
            "<thoughts>\nx",
            "<answer>\nx\n</answer>",
            "**Final Answer:**\n<answer>\nx\n</answer>",
            "**Answer:** x",
            "<t",
            "<",
            "Hi",
        ] {
            assert_eq!(run(&[s]), is(s, ""));
            let letters: Vec<String> = s.chars().map(String::from).collect();
            let letters: Vec<&str> = letters.iter().map(String::as_str).collect();
            assert_eq!(run(&letters), is(s, ""));
        }
    }

    /// The text and the thought of answer `i`, also when the network cuts the stream anywhere.
    fn read(sse: &str, i: u64) -> (String, String) {
        let mut all = vec![];
        for size in [1, 7, sse.len()] {
            let mut s = Stream::default();
            let mut out = vec![];
            for c in sse.as_bytes().chunks(size) {
                out.extend(s.push(c));
            }
            out.extend(s.end());
            let mut r = (String::new(), String::new());
            for l in String::from_utf8(out).unwrap().lines() {
                let Some(v) = l.strip_prefix("data: {") else {
                    continue;
                };
                let v: Value = serde_json::from_str(&format!("{{{v}")).unwrap();
                for c in v["choices"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|c| c["index"] == i)
                {
                    r.0 += c["delta"]["content"].as_str().unwrap_or("");
                    r.1 += c["delta"]["reasoning_content"].as_str().unwrap_or("");
                }
                if v["index"] == i {
                    r.0 += v["delta"]["text"].as_str().unwrap_or("");
                }
            }
            all.push(r);
        }
        assert!(all.iter().all(|r| *r == all[0]), "{all:?}");
        all.remove(0)
    }

    fn chunk(i: u64, delta: Value, finish: Value) -> String {
        let c = json!({"choices": [{"index": i, "delta": delta, "finish_reason": finish}]});
        format!("data: {c}\n\n")
    }

    #[test]
    fn a_stream_loses_only_the_block() {
        let say = |i, t: &str| chunk(i, json!({"content": t}), Value::Null);
        let stop = |i| chunk(i, json!({}), "stop".into());
        // Two answers at once, each with its own state; the first thought stays in front.
        let s = chunk(
            0,
            json!({"role": "assistant", "content": null}),
            Value::Null,
        ) + &chunk(0, json!({"reasoning_content": "First."}), Value::Null)
            + &say(0, "<think>")
            + &say(1, "<think>\nHm")
            + &say(0, "\n\n</think>\n\n")
            + &say(1, ".</think>")
            + &say(0, "Hé")
            + &say(1, "Yes")
            + &say(0, "llo")
            + &stop(0)
            + &stop(1);
        assert_eq!(read(&s, 0), ("Héllo".into(), "First.".into()));
        assert_eq!(read(&s, 1), ("Yes".into(), "Hm.".into()));
        // The whole answer looked like the start of the tag.
        assert_eq!(read(&(say(0, "<") + &stop(0)), 0).0, "<");
        // Everything else goes on byte for byte.
        let tool = json!({"tool_calls": [{"index": 0, "id": "a", "function": {"name": "f", "arguments": "{\"x\":\"<think>\"}"}}]});
        let same = ": reading your message\n\n".to_string()
            + &say(0, "Hi <think>\n\n</think>")
            + &chunk(0, tool.clone(), Value::Null)
            + &stop(0)
            + "data: {\"choices\":[],  \"usage\":{\"total_tokens\":7}}\r\n\r\ndata: {broken\n\ndata: [DONE]\n\nlast";
        let mut f = Stream::default();
        let mut out = f.push(same.as_bytes()).to_vec();
        out.extend(f.end());
        assert_eq!(String::from_utf8(out).unwrap(), same);
        // An empty block and then a tool call.
        let mut f = Stream::default();
        let out = f.push(
            (say(0, "<think>\n\n</think>\n\n") + &chunk(0, tool.clone(), Value::Null)).as_bytes(),
        );
        let out = String::from_utf8(out.to_vec()).unwrap();
        assert!(
            !out.contains("</think>") && out.contains(&chunk(0, tool, Value::Null)),
            "{out}"
        );
    }

    #[test]
    fn messages_streams_too() {
        let say = |t: &str| {
            let d = json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": t}});
            format!("event: content_block_delta\ndata: {d}\n\n")
        };
        let stop =
            "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":1}\n\n";
        let r = |parts: &[&str]| {
            read(
                &(parts.iter().map(|p| say(p)).collect::<String>() + stop),
                1,
            )
            .0
        };
        assert_eq!(r(&["<think>", "\n\n</think>\n\n", "Hi"]), "Hi");
        assert_eq!(r(&["<think>\nHm.</think>\nHi"]), "<think>\nHm.</think>\nHi"); // nothing gets lost
        assert_eq!(r(&["<"]), "<");
        let mut f = Stream::default();
        let out = f.push(say("<think>\n\n</think>\n\nHi").as_bytes());
        assert_eq!(out, say("Hi")); // no other field changes
    }

    #[test]
    fn whole_answers() {
        let run =
            |v: Value| -> Value { serde_json::from_slice(&whole(v.to_string().into())).unwrap() };
        let v = run(
            json!({"choices": [{"message": {"content": "<think>\n\n</think>\n\nHi", "reasoning_content": "A"}},
            {"message": {"content": "<think>\nB</think>\nYo", "reasoning_content": "A"}}, {"message": {"content": null}}], "usage": {"n": 1}}),
        );
        assert_eq!(
            v,
            json!({"choices": [{"message": {"content": "Hi", "reasoning_content": "A"}},
            {"message": {"content": "Yo", "reasoning_content": "AB"}}, {"message": {"content": null}}], "usage": {"n": 1}})
        );
        let v = run(json!({"content": [{"type": "text", "text": "<think>\n\n</think>\n\nHi"}]}));
        assert_eq!(v, json!({"content": [{"type": "text", "text": "Hi"}]}));
        let same =
            Bytes::from("{ \"choices\": [{\"message\": {\"content\": \"<think> is a tag\"}}] }");
        assert_eq!(whole(same.clone()), same);
        let v = run(
            json!({"choices": [{"message": {"content": "<thought>\nB</thought>\n<answer>\nYo\n</answer>"}}]}),
        );
        assert_eq!(
            v,
            json!({"choices": [{"message": {"content": "Yo\n", "reasoning_content": "B"}}]})
        );
        assert_eq!(whole(Bytes::from("no json")), "no json");
    }
}

//! A long chat (PLAN 39): the oldest questions are left out, so the chat goes on instead of an error.
//! Only for Hey's own chats. Other apps get the plain error, because they manage their own history.
use super::Engine;
use crate::cli::tools::is_date;
use hey_core::models::Model;
use serde_json::{Value, json};

/// The first turn to keep. Walks the chat from its start and cuts a big piece each time `limit` is reached, so
/// the cut stays in one place for many messages: a cut that moves makes the model read the whole chat again.
fn first_kept(turns: &[usize], limit: usize, target: usize) -> usize {
    let (mut from, mut sum) = (0, 0);
    for (i, n) in turns.iter().enumerate() {
        sum += n;
        if sum > limit {
            // Turn `i` still grows (its answer comes later), so the cut must not depend on its size.
            while from < i && (sum - n > target || sum > limit) {
                sum -= turns[from];
                from += 1;
            }
        }
    }
    from
}

/// The text (with an old thought, which only Nemotron still has here) and the number of pictures of one message.
fn parts(m: &Value) -> (String, usize) {
    let mut text = m
        .get("tool_calls")
        .map(Value::to_string)
        .unwrap_or_default();
    text += m["reasoning_content"].as_str().unwrap_or("");
    let mut pictures = 0;
    match &m["content"] {
        Value::String(s) => text += s,
        Value::Array(a) => {
            for p in a {
                match p["text"].as_str() {
                    Some(t) => text += t,
                    None => pictures += 1,
                }
            }
        }
        _ => {}
    }
    (text, pictures)
}

/// About how many tokens a request has. Not exact (the model that can count may not be loaded yet): normal text
/// has 4 letters per token, code and tool lists 3 to 4.
pub fn guess(v: &Value) -> u64 {
    let mut bytes = v["prompt"].as_str().map_or(0, str::len);
    if v["tools"].is_array() {
        bytes += v["tools"].to_string().len();
    }
    let mut n = 0;
    for m in v["messages"].as_array().into_iter().flatten() {
        let (text, pictures) = parts(m);
        bytes += text.len();
        n += 8 + pictures * 1000;
    }
    (n + bytes * 2 / 7) as u64
}

/// The context for a request (PLAN 45), or None when `now` is enough. `exact` = llama-server's own count.
/// Above 3/4 full it goes to twice the request, in steps of 8192: each raise loads the model again, so a chat
/// that grows must not come back soon.
pub fn raise(v: &Value, exact: Option<u64>, now: u32) -> Option<u32> {
    let n = exact.unwrap_or_else(|| guess(v));
    (n > now as u64 * 3 / 4)
        .then(|| (n * 2).next_multiple_of(8192).min(u32::MAX as u64) as u32)
        .filter(|c| *c > now)
}

/// Hey's own words inside a web answer (`ANSWER_NOW` and `DEEPER` in the app's tools.ts). No turn starts there: a cut
/// would leave the pages without the question.
fn own_words(m: &Value) -> bool {
    m["content"].as_str().is_some_and(|t| {
        t.starts_with("Answer my question now from these results")
            || t.starts_with("Look deeper now:")
    })
}

/// Leaves out old turns of `v` when the chat fills more than 3/4 of the context (the rest is for the answer).
/// Returns the text for the user. The model must be loaded.
pub async fn fit(e: &Engine, m: &Model, v: &mut Value, ctx: u32) -> Option<String> {
    let limit = ctx as usize * 3 / 4;
    // A token is at least one byte, so most chats need no count.
    if v["messages"].to_string().len() + v["tools"].to_string().len() <= limit {
        return None;
    }
    let msgs = v["messages"].as_array()?;
    let starts: Vec<usize> = (0..msgs.len())
        .filter(|&i| msgs[i]["role"] == "user" && !own_words(&msgs[i]))
        .collect();
    if starts.len() < 2 {
        return None;
    }
    let count = async |list: &[Value], extra: &str| {
        let (mut text, mut n) = (extra.to_string(), 0);
        for x in list {
            let (t, pictures) = parts(x);
            text += &t;
            n += 8 + pictures * 1000; // the template's own words; a picture is about 1,000 tokens
        }
        let key = super::prefix::hash((&m.id, &text));
        if let Some(k) = e.turn_tokens.lock().unwrap().get(&key) {
            return Some(n + k);
        }
        let r = e
            .up_post("/tokenize", json!({"model": m.id, "content": text}))
            .await
            .ok()?;
        let k = r["tokens"].as_array()?.len();
        let mut known = e.turn_tokens.lock().unwrap();
        if known.len() > 20_000 {
            known.clear();
        }
        known.insert(key, k);
        Some(n + k)
    };
    let tools = if v["tools"].is_array() {
        v["tools"].to_string()
    } else {
        String::new()
    };
    let head = count(&msgs[..starts[0]], &tools).await?;
    let mut turns = vec![];
    for (i, &a) in starts.iter().enumerate() {
        let b = starts.get(i + 1).copied().unwrap_or(msgs.len());
        turns.push(count(&msgs[a..b], "").await?);
    }
    let from = first_kept(
        &turns,
        limit.saturating_sub(head),
        (limit / 2).saturating_sub(head),
    );
    if from == 0 {
        return None;
    }
    let mut kept = msgs[..starts[0]].to_vec();
    kept.extend_from_slice(&msgs[starts[from]..]);
    // The model must still know the day.
    let dates: Vec<usize> = (starts[..from].iter().copied())
        .filter(|&i| is_date(msgs, i))
        .collect();
    if let (Some(&d), false) = (dates.last(), is_date(msgs, starts[from])) {
        kept.splice(starts[0]..starts[0], msgs[d..d + 2].iter().cloned());
    }
    let gone = from - dates.len();
    if gone == 0 {
        return None; // only the date question would go
    }
    v["messages"] = kept.into();
    Some(format!(
        "This chat is long. The model does not see the first {gone} question{} and answer{} any more.",
        if gone == 1 { "" } else { "s" },
        if gone == 1 { "" } else { "s" },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_request_raises_the_context_in_steps() {
        let text = |n: usize| json!({"messages": [{"role": "user", "content": "x".repeat(n)}]});
        assert_eq!(raise(&text(1000), None, 8192), None);
        assert_eq!(raise(&text(1000), None, 512), None); // a small context of the user stays
        assert_eq!(raise(&text(70_000), None, 8192), Some(40960)); // about 20,000 tokens
        // The exact count wins, and the chat can grow for long before the next raise.
        assert_eq!(raise(&text(10), Some(8190), 8192), Some(16384));
        assert_eq!(raise(&text(10), Some(17_718), 8192), Some(40960));
        assert_eq!(raise(&text(10), Some(17_718 + 10_000), 40960), None);
        // A picture is not counted by its file size.
        let pic = json!({"messages": [{"role": "user", "content": [{"type": "image_url", "image_url": {"url": "x".repeat(500_000)}}]}]});
        assert_eq!(raise(&pic, None, 8192), None);
    }

    #[test]
    fn a_web_answer_is_one_turn() {
        // The app's own texts, so a change there fails here.
        let ts = include_str!("../../../../app/src/lib/tools.ts");
        let texts: Vec<&str> = (ts.split("role: \"user\"").skip(1))
            .filter_map(|p| p.split_once("content: \"")?.1.split('"').next())
            .collect();
        assert_eq!(texts.len(), 2);
        for t in texts {
            assert!(own_words(&json!({"role": "user", "content": t})), "{t}");
        }
        assert!(!own_words(
            &json!({"role": "user", "content": "Look deeper"})
        ));
    }

    #[test]
    fn an_old_thought_counts() {
        let m = json!({"role": "assistant", "content": "b", "reasoning_content": "a"});
        assert_eq!(parts(&m), ("ab".into(), 0));
    }

    #[test]
    fn the_cut_stays_in_one_place_for_many_messages() {
        let turns = vec![100; 40];
        let cuts: Vec<usize> = (1..=40)
            .map(|n| first_kept(&turns[..n], 1000, 500))
            .collect();
        assert_eq!(cuts[..10], [0; 10]);
        assert_eq!(cuts[10..15], [5; 5]); // 11 questions: the last 6 stay, and nothing moves until 1,000 again
        assert_eq!(cuts[15], 10);
        let mut moves = cuts.clone();
        moves.dedup();
        assert_eq!(moves, [0, 5, 10, 15, 20, 25, 30]);
        // The answer that comes later makes the newest turn long: the cut does not move.
        let (mut now, mut next) = (vec![100; 10], vec![100; 10]);
        now.push(20);
        next.extend([420, 20]);
        assert_eq!(first_kept(&now, 1000, 500), 5);
        assert_eq!(first_kept(&next, 1000, 500), 5);
        // The newest question always stays, also when it is too big alone.
        assert_eq!(first_kept(&[10, 10, 5000], 1000, 500), 2);
        assert_eq!(first_kept(&[5000], 1000, 500), 0);
    }
}

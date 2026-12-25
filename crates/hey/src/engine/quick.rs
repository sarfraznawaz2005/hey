//! Quick read (PLAN 48): a small PC reads 10-60 tokens per second, so a long file takes minutes. Hey sends only the
//! parts of an attached file that fit the question. Only in Hey's own chats; other apps get what they send.
//! The result depends only on the messages, so an old message never changes and is not read again.
use crate::cli::tools::is_date;
use hey_core::models::Model;
use serde_json::Value;
use std::collections::HashSet;

/// Characters per part, about a paragraph.
const PART: usize = 400;

/// Characters one question may bring: about 700 tokens, and less for a model that reads slowly (30B models).
pub fn budget(m: &Model) -> usize {
    match m.meta.as_ref().map(|x| x.active_params) {
        Some(n) if n > 2_000_000_000 => 1500,
        _ => 2500,
    }
}

/// Only files longer than this many budgets are cut: below that, a full read takes about a minute at most on a small
/// model, and half of the file would be missing for little gain.
const LIMIT: usize = 4;

/// Work on code (find the bug, change this) needs all of it.
const CODE: &[&str] = &[
    "rs", "py", "js", "mjs", "ts", "tsx", "jsx", "vue", "svelte", "html", "css", "scss", "c", "h",
    "cpp", "hpp", "cs", "java", "kt", "go", "php", "rb", "swift", "dart", "lua", "sh", "ps1",
    "psm1", "bat", "cmd", "sql", "toml", "yaml", "yml",
];

struct Text {
    name: String,
    parts: Vec<String>,
    shown: Vec<bool>,
}

/// Lines and paragraphs of up to about `PART` characters. A very long line is cut after a sentence or a word.
fn parts(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut n = 0;
    for line in text.lines() {
        let mut c: &[char] = &line.chars().collect::<Vec<_>>();
        while c.len() > 2 * PART {
            let find = |f: &dyn Fn(usize) -> bool| (PART / 2..PART).rev().find(|&i| f(i));
            let at =
                find(&|i| ".!?。؟۔।".contains(c[i])).or_else(|| find(&|i| c[i].is_whitespace()));
            let at = at.unwrap_or(PART) + 1;
            if n > 0 {
                out.push(std::mem::take(&mut cur));
                n = 0;
            }
            out.push(c[..at].iter().collect());
            c = &c[at..];
        }
        let empty = c.iter().all(|x| x.is_whitespace());
        if n > 0 && (empty || n + c.len() > PART) {
            out.push(std::mem::take(&mut cur));
            n = 0;
        }
        if !empty {
            if n > 0 {
                cur.push('\n');
            }
            cur.extend(c);
            n += c.len() + 1;
        }
    }
    if n > 0 {
        out.push(cur);
    }
    out
}

/// Words for the search. The first 5 letters, so "deleted" finds "deletes". Chinese, Japanese, Korean and Thai are
/// written without spaces: pairs of letters.
fn words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    for w in s.to_lowercase().split(|c: char| !c.is_alphanumeric()) {
        let c: Vec<char> = w.chars().collect();
        let no_spaces =
            |x: &char| matches!(*x as u32, 0x0E00..=0x0E7F | 0x3040..=0x9FFF | 0xAC00..=0xD7AF);
        if c.iter().any(no_spaces) {
            out.extend(c.windows(2).map(|p| p.iter().collect::<String>()));
        } else if !c.is_empty() {
            out.push(c.iter().take(5).collect());
        }
    }
    out
}

/// How well each part fits the question (BM25), and if any word of it says something about a place in the text.
fn scores(parts: &[String], question: &str) -> (Vec<f64>, bool) {
    let docs: Vec<Vec<String>> = parts.iter().map(|p| words(p)).collect();
    let n = docs.len() as f64;
    let avg = docs.iter().map(Vec::len).sum::<usize>() as f64 / n;
    let mut own = vec![0.0; docs.len()];
    let mut rare = false;
    for w in words(question).into_iter().collect::<HashSet<_>>() {
        let hits: Vec<f64> = (docs.iter())
            .map(|d| d.iter().filter(|x| **x == w).count() as f64)
            .collect();
        let df = hits.iter().filter(|h| **h > 0.0).count() as f64;
        rare |= df > 0.0 && df * 3.0 < n;
        let idf = (1.0 + (n - df + 0.5) / (df + 0.5)).ln();
        for (i, h) in hits.iter().enumerate() {
            let long = 0.25 + 0.75 * docs[i].len() as f64 / avg;
            own[i] += idf * h * 2.2 / (h + 1.2 * long);
        }
    }
    // A little from the parts around it: a heading says what the lines below it are about.
    let at = |i: Option<usize>| i.and_then(|i| own.get(i)).copied().unwrap_or(0.0);
    let all = (0..own.len())
        .map(|i| own[i] + 0.15 * (at(i.checked_sub(1)) + at(Some(i + 1))))
        .collect();
    (all, rare)
}

/// The scores by meaning for these parts and this question (`meaning`), when there are some; true: the last question.
pub type Find<'a> = dyn FnMut(&[String], &str, bool) -> Option<Vec<f32>> + 'a;

/// A heading or one short line.
pub fn short(part: &str) -> bool {
    part.chars().count() < 100
}

/// Words and meaning together, each from 0 to 1. Half for the words was best or near it in all tests (PLAN 66).
/// None: no scores, or the question is only small talk, then the words decide alone.
fn both(parts: &[String], words: &[f64], rare: bool, m: Option<Vec<f32>>) -> Option<Vec<f64>> {
    let m = m.filter(|m| m.len() == words.len() + 1 && m[0] > 0.0)?;
    let of = |f: fn(f32, f32) -> f32| m[1..].iter().copied().reduce(f).unwrap_or(0.0);
    let (low, high) = (of(f32::min), of(f32::max));
    let top = words.iter().copied().fold(0.0, f64::max);
    let sum = (words.iter().zip(&m[1..]).zip(parts)).map(|((w, x), p)| {
        let w = if rare && top > 0.0 { w / top } else { 0.0 };
        // Headings fit many questions and answer none.
        let less = if short(p) { 0.1 } else { 0.0 };
        w / 2.0 + ((x - low) / (high - low).max(1e-6)) as f64 - less
    });
    Some(sum.collect())
}

impl Text {
    /// Marks the parts for this question as shown, and returns them. `first`: the file comes with this question, so
    /// without a fitting word it gives parts from its start to its end. Later questions then bring nothing.
    fn take(
        &mut self,
        question: &str,
        budget: usize,
        first: bool,
        meaning: Option<Vec<f32>>,
    ) -> Option<String> {
        let (score, rare) = scores(&self.parts, question);
        let n = self.parts.len();
        let mut order: Vec<usize> = (0..n).collect();
        if let Some(b) = both(&self.parts, &score, rare, meaning) {
            order.sort_by(|x, y| b[*y].total_cmp(&b[*x]));
        } else if rare {
            order.retain(|&i| score[i] > 0.0);
            order.sort_by(|a, b| score[*b].total_cmp(&score[*a]));
        } else if first {
            let k = (budget / PART).max(1);
            order = (0..k).map(|i| i * n / k).collect();
        } else {
            return None;
        }
        let mut new = vec![false; n];
        let mut used = 0;
        for i in order {
            let len = self.parts[i].chars().count();
            if !self.shown[i] && used + len <= budget {
                (new[i], self.shown[i]) = (true, true);
                used += len;
            }
        }
        let mut out = String::new();
        for i in (0..n).filter(|&i| new[i]) {
            if i > 0 && !new[i - 1] {
                out += "[…]\n";
            }
            out += &self.parts[i];
            out.push('\n');
        }
        (used > 0).then(|| out + if new[n - 1] { "" } else { "[…]\n" })
    }
}

/// The attached files in a message: (start, end, name, text). The form is `attach::block`.
fn files(s: &str) -> Vec<(usize, usize, &str, &str)> {
    let mut out = Vec::new();
    let mut from = 0;
    let head = |from: usize| {
        let mut at = from;
        while let Some(i) = s[at..].find("File ").map(|i| i + at) {
            let line = s[i..].lines().next().unwrap_or("");
            if (i == 0 || s[..i].ends_with("\n\n"))
                && s[i + line.len()..].starts_with("\n```\n")
                && line.ends_with(':')
            {
                return Some((i, i + line.len() + 5, &line[5..line.len() - 1]));
            }
            at = i + 5;
        }
        None
    };
    while let Some((start, body, name)) = head(from) {
        let stop = head(body).map_or(s.len(), |x| x.0);
        // A file can have ``` lines itself. Its end is the first one with only little text (the question) after it.
        let Some(end) = s[body..stop]
            .match_indices("\n```")
            .map(|(i, _)| i + body)
            .find(|&i| {
                let rest = &s[i + 4..stop];
                (rest.is_empty() || rest.starts_with("\n\n"))
                    && (rest.len() <= 2000 || stop < s.len() && rest.trim().is_empty())
            })
        else {
            from = body;
            continue;
        };
        out.push((start, end + 4, name, &s[body..end]));
        from = end + 4;
    }
    out
}

const PASTED: &str = "pasted text";

/// A text typed or pasted with a question in its first or last line, in the form of `files`. Without a question
/// mark it can be "rewrite this" or "translate this", and code needs all of it: None.
fn pasted(s: &str) -> Option<(usize, usize, &str, &str)> {
    let asks = |l: &str| l.trim_end().ends_with(['?', '？', '؟']) && l.chars().count() <= PART;
    let end = s.trim_end().len();
    let last = s[..end].rfind('\n').map_or(0, |i| i + 1);
    let first = s.find('\n').map_or(end, |i| i + 1);
    let (from, to) = (
        if asks(&s[..first]) { first } else { 0 },
        if asks(&s[last..end]) { last } else { end },
    );
    if from >= to || (from, to) == (0, end) {
        return None;
    }
    let (mut n, mut code) = (0, 0);
    for l in s[from..to].lines().filter(|l| !l.trim().is_empty()) {
        n += 1;
        code += (l.trim_end().ends_with([';', '{', '}'])
            || l.starts_with("    ")
            || l.starts_with('\t')) as usize;
    }
    (code * 3 < n).then(|| (from, to, PASTED, &s[from..to]))
}

/// Shortens the long files and pasted texts in `messages`. Returns a text for the user when the last question gets only parts.
pub fn shorten(messages: &mut Value, budget: usize, find: &mut Find) -> Option<String> {
    let msgs = messages.as_array_mut()?;
    let newest = (0..msgs.len()).rfind(|&i| msgs[i]["role"] == "user" && !is_date(msgs, i));
    let mut texts: Vec<Text> = Vec::new();
    for i in 0..msgs.len() {
        if msgs[i]["role"] != "user" || is_date(msgs, i) {
            continue;
        }
        // With a picture the content is a list, and the text is one entry of it.
        let c = match &mut msgs[i]["content"] {
            Value::Array(a) => a
                .iter_mut()
                .find(|p| p["type"] == "text")
                .map(|p| &mut p["text"]),
            c => Some(c),
        };
        let Some((c, s)) = c.and_then(|c| c.as_str().map(String::from).map(|s| (c, s))) else {
            continue;
        };
        let mut found = files(&s);
        if found.is_empty() {
            found.extend(pasted(&s).filter(|p| p.3.chars().count() > LIMIT * budget));
        }
        let mut question = String::new();
        let mut from = 0;
        for f in &found {
            question += &s[from..f.0];
            from = f.1;
        }
        question += &s[from..];
        // A file with ``` lines near its end: its last lines count as typed text. All of it is sent, but only what
        // comes after them is the question.
        if let Some((_, q)) = question.rsplit_once("\n```\n\n")
            && !q.trim().is_empty()
        {
            question = q.to_string();
        }
        let long: Vec<_> = (found.iter())
            .filter(|f| {
                let ext = f.2.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
                !CODE.contains(&ext.as_str()) && f.3.chars().count() > LIMIT * budget
            })
            .collect();
        let mut out = String::new();
        // Parts of earlier files that fit the new question. They go in front, so the question stays last.
        let old = texts.len();
        for t in &mut texts {
            let m = find(&t.parts, &question, newest == Some(i));
            if let Some(p) = t.take(&question, budget / 2 / old, false, m) {
                out += &format!("More parts of the file {}:\n```\n{p}```\n\n", t.name);
            }
        }
        from = 0;
        for f in &long {
            let parts = parts(f.3);
            let shown = vec![false; parts.len()];
            let mut t = Text {
                name: f.2.into(),
                parts,
                shown,
            };
            let m = find(&t.parts, &question, newest == Some(i));
            let p = t
                .take(&question, (budget / long.len()).max(PART * 2), true, m)
                .unwrap_or_default();
            out += &s[from..f.0];
            out += &format!(
                "File {} (only the parts that fit the question, […] = left out):\n```\n{p}```{}",
                t.name,
                if f.2 == PASTED { "\n\n" } else { "" }
            );
            from = f.1;
            texts.push(t);
        }
        out += &s[from..];
        *c = out.into();
    }
    if texts.is_empty() {
        return None;
    }
    let len = |t: &Text, all: bool| -> usize {
        let p = t.parts.iter().zip(&t.shown).filter(|(_, s)| all || **s);
        p.map(|(p, _)| p.chars().count()).sum()
    };
    let what = match &texts[..] {
        [t] if t.name == PASTED => "your text",
        [_] => "your file",
        _ => "your texts",
    };
    let sum = |all| {
        texts
            .iter()
            .map(|t| len(t, all))
            .sum::<usize>()
            .div_ceil(100)
            * 100
    };
    Some(format!(
        "Quick read: Hey read the parts of {what} that fit your question ({} of {} characters), not all of it.",
        sum(false),
        sum(true)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shorten(m: &mut Value, budget: usize) -> Option<String> {
        super::shorten(m, budget, &mut |_, _, _| None)
    }

    #[test]
    fn meaning_finds_other_words_and_leaves_small_talk() {
        let ask = |talk: f32| {
            let mut m = json!([{"role": "user", "content": format!("{}\n\nWo ist die Katze?", file("a.md"))}]);
            super::shorten(&mut m, 2500, &mut |parts, q, last| {
                assert!(q.contains("Katze") && last);
                let cat = |p: &String| if p.contains("on the roof") { 0.9 } else { 0.8 };
                Some([talk].into_iter().chain(parts.iter().map(cat)).collect())
            });
            m[0]["content"].as_str().unwrap().to_string()
        };
        assert!(ask(0.05).contains("on the roof"));
        // Nearer to small talk than to the file: parts from the start to the end, as without the search.
        let mut m =
            json!([{"role": "user", "content": format!("{}\n\nWo ist die Katze?", file("a.md"))}]);
        shorten(&mut m, 2500);
        assert_eq!(ask(-0.05), m[0]["content"].as_str().unwrap());
        assert!(!ask(-0.05).contains("on the roof"));
    }

    fn file(name: &str) -> String {
        let mut t = String::new();
        for i in 0..130 {
            t += &format!(
                "Paragraph {i} is about ordinary things and it has no news for anybody at all. "
            )
            .repeat(3);
            t += "\n\n";
        }
        t = t.replace(
            "Paragraph 60 is",
            "The invoice number is 7731. Paragraph 60 is",
        );
        t = t.replace(
            "Paragraph 20 is",
            "The cat sleeps on the roof. Paragraph 20 is",
        );
        crate::attach::block(name, &(t + "```\ncode\n```\n\nlast line"))
    }

    #[test]
    fn a_long_file_gives_the_parts_that_fit() {
        let ask =
            |q: &str| json!([{"role": "user", "content": format!("{}\n\n{q}", file("a.md"))}]);
        let mut m = ask("Which invoices are named?");
        let note = shorten(&mut m, 2500).unwrap();
        let c = m[0]["content"].as_str().unwrap().to_string();
        assert!(
            c.contains("7731") && c.ends_with("Which invoices are named?"),
            "{c}"
        );
        assert!(c.chars().count() < 3000 && c.contains("[…]"));
        assert!(
            note.starts_with("Quick read:") && note.contains("your file "),
            "{note}"
        );
        // "last line" of the file is not a part of the question.
        let mut m2 = json!([{"role": "user", "content": format!("{}\n\nCat?", file("a.md").replace("last line", "invoice"))}]);
        shorten(&mut m2, 2500);
        let c2 = m2[0]["content"].as_str().unwrap();
        assert!(c2.contains("on the roof") && !c2.contains("7731"), "{c2}");
        // The next question adds what is new. The old message stays the same, or the model reads it again.
        let list = m.as_array_mut().unwrap();
        list[0] = ask("Which invoices are named?")[0].clone();
        list.push(json!({"role": "assistant", "content": "7731"}));
        list.push(json!({"role": "user", "content": "And where is the cat?"}));
        shorten(&mut m, 2500);
        assert_eq!(m[0]["content"], c);
        let c = m[2]["content"].as_str().unwrap();
        assert!(
            c.contains("on the roof") && c.ends_with("And where is the cat?"),
            "{c}"
        );
        // Nothing fits: nothing comes.
        let mut m = ask("Which invoices are named?");
        m.as_array_mut()
            .unwrap()
            .push(json!({"role": "user", "content": "Thanks!"}));
        shorten(&mut m, 2500);
        assert_eq!(m[1]["content"], "Thanks!");
        // "Sum it up" fits no part: parts from the start to the end.
        let mut m = ask("Zusammenfassen!");
        shorten(&mut m, 2500);
        let c = m[0]["content"].as_str().unwrap();
        assert!(
            c.contains("Paragraph 0 ") && c.contains("Paragraph 87 "),
            "{c}"
        );
    }

    #[test]
    fn short_files_and_other_texts_stay() {
        let long = "word ".repeat(5000);
        let mut m = json!([
            {"role": "user", "content": crate::attach::block("b.txt", "short")},
            {"role": "user", "content": file("Main.PY")},
            {"role": "user", "content": long},
            {"role": "tool", "content": file("c.txt")},
        ]);
        let before = m.clone();
        assert_eq!(shorten(&mut m, 2500), None);
        assert_eq!(m, before);
    }

    #[test]
    fn a_pasted_text_needs_a_question() {
        let text = file("x").replace("File x:\n```\n", "").replace("```", "");
        let run = |s: String| {
            let mut m = json!([{"role": "user", "content": s}]);
            let note = shorten(&mut m, 2500);
            (note, m[0]["content"].as_str().unwrap().to_string())
        };
        for s in [
            format!("{text}\n\nWhich invoice is named?"),
            format!("Which invoice is named?\n{text}"),
        ] {
            let (note, c) = run(s);
            assert!(note.unwrap().contains("your text "));
            assert!(
                c.contains("7731") && c.contains("Which invoice is named?"),
                "{c}"
            );
            assert!(c.chars().count() < 3000);
        }
        let code = "if (a) {\n    b();\n}\n".repeat(1000);
        for s in [
            format!("Rewrite this:\n{text}"),
            format!("{code}\nWhat is wrong?"),
        ] {
            assert_eq!(run(s.clone()), (None, s));
        }
    }

    #[test]
    fn two_files_a_picture_and_text_without_spaces() {
        let text = "今天天气很好我们去公园散步吧".repeat(600)
            + "发票号码是九九"
            + &"他喜欢在图书馆看书学习".repeat(600);
        let c = format!(
            "{}\n\n{}\n\n发票号码是什么",
            file("a.md"),
            crate::attach::block("z.txt", &text)
        );
        let mut m = json!([{"role": "user", "content": [{"type": "text", "text": c}, {"type": "image_url"}]}]);
        assert!(shorten(&mut m, 2500).unwrap().contains("your texts"));
        let c = m[0]["content"][0]["text"].as_str().unwrap();
        assert!(c.contains("九九") && c.contains("File a.md (only"), "{c}");
        assert!(c.chars().count() < 3500, "{}", c.chars().count());
    }

    /// How often the right part is in what the model gets. HEY_SQUAD = SQuAD-format files, separated by ";".
    #[test]
    #[ignore]
    fn recall() {
        for f in std::env::var("HEY_SQUAD").unwrap().split(';') {
            let d: Value = serde_json::from_slice(&std::fs::read(f).unwrap()).unwrap();
            let paras: Vec<&Value> = (d["data"].as_array().unwrap().iter())
                .flat_map(|a| a["paragraphs"].as_array().unwrap())
                .collect();
            for (count, budget) in [(12, 2500), (12, 1500), (40, 2500), (40, 1500)] {
                let (mut n, mut hit, mut spread, mut size) = (0, 0, 0, 0);
                for doc in paras.chunks(count).filter(|c| c.len() == count) {
                    let ctx: Vec<&str> =
                        doc.iter().map(|p| p["context"].as_str().unwrap()).collect();
                    let text = ctx.join("\n\n");
                    for (k, p) in doc.iter().enumerate().step_by(count / 6) {
                        let q = &p["qas"][0];
                        let (a, at) = (
                            &q["answers"][0]["text"],
                            q["answers"][0]["answer_start"].as_u64().unwrap(),
                        );
                        // Some letters around the answer, so a short answer does not count from another place.
                        let c: Vec<char> = ctx[k].chars().collect();
                        let at = (at as usize).min(c.len());
                        let end = (at + a.as_str().unwrap().chars().count() + 6).min(c.len());
                        let want: String = c[at.saturating_sub(6)..end].iter().collect();
                        let ask = q["question"].as_str().unwrap();
                        let mut m = json!([{"role": "user", "content": format!("{}\n\n{ask}", crate::attach::block("a.txt", &text))}]);
                        if shorten(&mut m, budget).is_none() {
                            continue;
                        }
                        n += 1;
                        size += text.chars().count();
                        spread += !scores(&parts(&text), ask).1 as usize;
                        hit += m[0]["content"].as_str().unwrap().contains(want.trim()) as usize;
                    }
                }
                let n = n.max(1);
                println!(
                    "{} budget {budget}: {hit} of {n} = {} %, {} characters, no rare word {spread}",
                    &f[f.len() - 9..],
                    100 * hit / n,
                    size / n
                );
            }
        }
    }
}

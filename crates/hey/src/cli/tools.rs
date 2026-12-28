//! OS tools for `hey -x` (PLAN 4.4). The CLI runs them on this PC; the engine never does.
//! Safety (PLAN 22): inside the work folder, reading and simple changes (write, edit, make folder, move)
//! run without a question; an overwrite or edit first puts the old file in the Recycle Bin.
//! `run_shell` and `delete_path` show what they will do and ask `Run? [y/N/a]`.
//! A path outside the work folder always asks, even with --yes. Protected Windows folders and
//! dangerous shell commands are refused before any question.
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// Every tool result is cut to this size, so one big file cannot fill the context.
const CAP: usize = 20 * 1024;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Read,
    /// Changes files, but can be undone (the old file goes to the Recycle Bin first).
    Act,
    /// Cannot be checked or undone by Hey: always asks.
    Danger,
}

struct Param {
    name: &'static str,
    ty: &'static str,
    required: bool,
    desc: &'static str,
    /// Allowed values. In the schema as `enum`, so llama.cpp's grammar lets the model write only these.
    one_of: &'static [&'static str],
}

struct Spec {
    name: &'static str,
    kind: Kind,
    desc: &'static str,
    params: &'static [Param],
    /// The params that hold paths: each is checked against the work folder.
    paths: &'static [&'static str],
}

const fn p(name: &'static str, ty: &'static str, required: bool, desc: &'static str) -> Param {
    Param {
        name,
        ty,
        required,
        desc,
        one_of: &[],
    }
}

const SPECS: &[Spec] = &[
    Spec {
        name: "run_shell",
        kind: Kind::Danger,
        desc: "Run a PowerShell command on the user's Windows PC, in the work folder. Returns the exit code and output (max 20 KB).",
        params: &[
            p("command", "string", true, "The PowerShell command"),
            p(
                "timeout_s",
                "integer",
                false,
                "Seconds before it is stopped. Default 60. Hey stops every tool at the time the user set (5 minutes if not changed).",
            ),
        ],
        paths: &[],
    },
    Spec {
        name: "read_file",
        kind: Kind::Read,
        desc: "Read a text file.",
        params: &[
            p("path", "string", true, "File path"),
            p("offset", "integer", false, "First line to read, 1-based"),
            p("limit", "integer", false, "Number of lines"),
        ],
        paths: &["path"],
    },
    Spec {
        name: "write_file",
        kind: Kind::Act,
        desc: "Create a text file, or replace all of its text. The folder must exist.",
        params: &[
            p("path", "string", true, "File path"),
            p("content", "string", true, "The full new text"),
        ],
        paths: &["path"],
    },
    Spec {
        name: "edit_file",
        kind: Kind::Act,
        desc: "Replace one exact piece of text in a file. old_text must appear exactly once.",
        params: &[
            p("path", "string", true, "File path"),
            p("old_text", "string", true, "The exact text to replace"),
            p("new_text", "string", true, "The new text"),
        ],
        paths: &["path"],
    },
    Spec {
        name: "list_dir",
        kind: Kind::Read,
        desc: "List the files and folders in one folder, with sizes and dates.",
        params: &[p("path", "string", true, "Folder path")],
        paths: &["path"],
    },
    Spec {
        name: "find_files",
        kind: Kind::Read,
        desc: "Find files in a folder and all folders below it by name pattern (* and ? wildcards). Can sort by size or date, so it also finds the biggest or newest files.",
        params: &[
            p(
                "pattern",
                "string",
                true,
                "Name pattern, for example *.pdf or report*. Use * for all files.",
            ),
            // Required: with an optional folder, small models left it out and searched the current folder.
            p("path", "string", true, "Full path of the folder to search"),
            Param {
                one_of: &["name", "size", "modified"],
                ..p(
                    "sort_by",
                    "string",
                    false,
                    "size = biggest first, modified = newest first",
                )
            },
            p(
                "limit",
                "integer",
                false,
                "Maximum results. Default 50, max 500.",
            ),
        ],
        paths: &["path"],
    },
    Spec {
        name: "search_text",
        kind: Kind::Read,
        desc: "Find the lines that contain a text (not case sensitive) in the text files of a folder and all folders below it.",
        params: &[
            p("text", "string", true, "The text to find"),
            // Required: with an optional folder, small models left it out and searched the current folder.
            p("path", "string", true, "Full path of the folder to search"),
            p(
                "pattern",
                "string",
                false,
                "File name pattern, for example *.txt. Default: all files.",
            ),
        ],
        paths: &["path"],
    },
    Spec {
        name: "make_dir",
        kind: Kind::Act,
        desc: "Make a folder (and its parent folders).",
        params: &[p("path", "string", true, "Folder path")],
        paths: &["path"],
    },
    Spec {
        name: "move_path",
        kind: Kind::Act,
        desc: "Move or rename a file or folder. The target must not exist.",
        params: &[
            p("from", "string", true, "Current path"),
            p("to", "string", true, "New path"),
        ],
        paths: &["from", "to"],
    },
    Spec {
        name: "delete_path",
        kind: Kind::Danger,
        desc: "Move files or folders to the Recycle Bin. Give all of them in one call.",
        params: &[p(
            "paths",
            "array",
            true,
            "Full paths of the files or folders",
        )],
        paths: &["paths"],
    },
    Spec {
        name: "get_system_info",
        kind: Kind::Read,
        desc: "Facts about this PC: Windows version, user, CPU, RAM, free disk space, and the real Desktop, Documents and Downloads folders.",
        params: &[],
        paths: &[],
    },
    Spec {
        name: "web_search",
        kind: Kind::Read,
        desc: "Search the web. Returns titles, addresses and short text. Use web_fetch to read a result.",
        params: &[
            p("query", "string", true, "What to search for"),
            p("max_results", "integer", false, "Default 5, max 10"),
        ],
        paths: &[],
    },
    Spec {
        name: "web_fetch",
        kind: Kind::Read,
        desc: "Read a public web page (http or https) as plain text. A long page is shortened to the parts about `about`.",
        params: &[
            p(
                "url",
                "string",
                true,
                "The full address, for example https://example.com/page",
            ),
            p(
                "about",
                "string",
                false,
                "What you want to know from the page",
            ),
        ],
        paths: &[],
    },
];

/// The start of every CLI system message (PLAN 24). Same words as the desktop's `baseNote` (chat.ts).
/// Nothing in it changes from day to day: the model would read it and the tool lists again. The date is in the messages (`dated`).
/// `tools` = tools are in this request; the tools note then says what they can do.
pub fn base_note(tools: bool, place: Option<&str>) -> String {
    let net = if tools {
        ""
    } else {
        " You have no internet access in this chat, so say so when asked for live information."
    };
    let place = place.map_or(String::new(), |p| {
        format!(" The user is in {p}. For news, weather and prices, use this place, also in the words of a web search (for example \"news {p}\"). Do not mention it otherwise.")
    });
    format!(
        "You are Hey, an assistant running offline on the user's Windows PC. Your name is Hey: when the user asks who or what you are, say that you are Hey.{net} \
         Your answer is shown as plain text in a terminal: write normal sentences and lists, and use code blocks only for code.{place}"
    )
}

/// Same rule and words as in the desktop's tools.ts.
pub const AGAIN: &str = "Error: you ran exactly this just now and it failed, so it was not run again. Do it in a different way, or tell the user what you know.";
pub fn is_failure(text: &str) -> bool {
    text.starts_with("Error")
        || (text.starts_with("exit code ") && !text.starts_with("exit code 0"))
}

/// Safety net (PLAN 69): a small model sometimes starts with "I don't have web search" while web_search is offered, and
/// no rule text stops it (Ling: 1 to 3 of 18 answers). Hey then searches itself. `None` = too early to say.
/// Same rule and words as `webDenied` in the desktop's tools.ts.
/// shortcut: English only, other languages pass; add their words when a user reports one.
const NET_CUES: &[&str] = &[
    "i don't",
    "i do not",
    "i can't",
    "i cannot",
    "i can not",
    "i'm unable",
    "i am unable",
    "i'm not able",
    "i am not able",
    "i'm not connected",
    "i am not connected",
    "i lack",
    "i have no",
    "i currently don't",
    "i currently do not",
    "i currently can't",
    "i currently cannot",
    "i currently have no",
];
/// A word after the cue, in the same sentence, starts with one of these.
const NET_WORDS: &[&str] = &[
    "web",
    "internet",
    "online",
    "search",
    "brows",
    "real-time",
    "realtime",
    "latest",
    "recent",
    "up-to-date",
];
/// "I don't have any information about ...": a search can get it.
const NET_FACTS: &[&str] = &["information", "info", "knowledge", "data"];
/// But not "enough information" (a maths question) or facts about the user.
const NET_NOT: &[&str] = &[
    "enough",
    "sufficient",
    "personal",
    "you",
    "your",
    "yourself",
    "previous",
    "private",
];
pub fn web_denied(text: &str, done: bool) -> Option<bool> {
    let t = text.trim_start().replace('\u{2019}', "'").to_lowercase();
    let end = |c: char| matches!(c, '.' | '!' | '?' | '\n');
    // The first sentence; a short start like "Sure!" does not end it.
    let cut = t.char_indices().skip(25).find(|(_, c)| end(*c));
    let early = cut.is_none() && !done && t.chars().count() < 200;
    let head: String = match cut {
        Some((i, _)) => t[..i].to_string(),
        // Too early: the last word may still grow ("live" to "lives").
        None if early => t[..t.rfind(' ').map_or(0, |i| i + 1)].to_string(),
        None => t.chars().take(200).collect(),
    };
    let word = |c: char| c.is_ascii_alphanumeric();
    let hit = NET_CUES.iter().any(|cue| {
        head.match_indices(cue).any(|(i, _)| {
            let rest: String = head[i + cue.len()..].chars().take(80).collect();
            let rest = rest.split(end).next().unwrap_or("");
            let words: Vec<&str> = rest.split(|c: char| !word(c) && c != '-').collect();
            let has = |l: &[&str]| words.iter().any(|w| l.contains(w));
            let none = cue.ends_with(" no")
                || cue.ends_with(" lack")
                || rest.starts_with(" have ")
                || rest.starts_with(" currently have ");
            !head[..i].ends_with(word)
                && !rest.starts_with(word)
                && (rest.contains("look up")
                    || words
                        .iter()
                        .any(|w| *w == "live" || NET_WORDS.iter().any(|p| w.starts_with(p)))
                    || (none && has(NET_FACTS) && !has(NET_NOT)))
        })
    });
    (hit || !early).then_some(hit)
}

const OFFERS: &[&str] = &[
    "would you like me to",
    "do you want me to",
    "want me to",
    "you'd like me to",
    "you would like me to",
    "shall i",
    "should i",
    "if you'd like, i can",
    "if you want, i can",
    "if you like, i can",
];
/// Not an offer for this question: "search for something", "search your files".
const OFFER_NOT: &[&str] = &[
    "something",
    "anything",
    "your",
    "file",
    "files",
    "folder",
    "folders",
    "document",
    "documents",
    "computer",
    "pc",
    "code",
];
/// A short answer that ends with "Would you like me to search?". Web search needs no permission, so Hey does it at once.
/// A long answer that offers more stays: it has the answer already. Same rule and words as `offersSearch` in tools.ts.
pub fn offers_search(text: &str) -> bool {
    let t: Vec<char> = (text.trim().replace('\u{2019}', "'").to_lowercase())
        .chars()
        .collect();
    if t.len() > 600 {
        return false;
    }
    let tail: String = t[t.len().saturating_sub(250)..].iter().collect();
    OFFERS.iter().any(|cue| {
        let Some(i) = tail.rfind(cue) else {
            return false;
        };
        let rest = tail[i + cue.len()..].split(['.', '!', '?', '\n']).next();
        let words: Vec<&str> = (rest.unwrap_or(""))
            .split(|c: char| !c.is_ascii_alphanumeric())
            .collect();
        let has = |w: &str| words.contains(&w);
        let look = has("look") && (has("up") || has("online"));
        !tail[..i].ends_with(|c: char| c.is_ascii_alphanumeric())
            && (look
                || words
                    .iter()
                    .any(|w| w.starts_with("search") || w.starts_with("brows")))
            && !OFFER_NOT.iter().any(|w| has(w))
    })
}

/// These words mean the question before this one; so does a question of 1 or 2 words.
fn follows(typed: &str) -> bool {
    const WORDS: &[&str] = &[
        "he", "she", "it", "they", "him", "her", "them", "his", "its", "their", "this", "that",
        "these", "those", "same", "more", "else",
    ];
    let t = typed.to_lowercase();
    t.split(' ').count() < 3
        || ["and ", "what about ", "how about "]
            .iter()
            .any(|s| t.starts_with(s))
        || t.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| WORDS.contains(&w))
}

/// What Hey searches for then: only words the user typed, never the text of a file. `before` = the question before
/// this one: a short follow-up ("and his wife?") means nothing alone. `None`: no usable words, so no search.
pub fn net_query(before: &str, typed: &str) -> Option<String> {
    let clean = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let (before, typed) = (clean(before), clean(typed));
    let n = |s: &str| s.chars().count();
    if typed.is_empty() || n(&typed) > 300 {
        return None;
    }
    let both = n(&typed) < 40 && follows(&typed) && !before.is_empty() && n(&before) <= 160;
    let q = if both {
        format!("{before} {typed}")
    } else {
        typed
    };
    Some(q.chars().take(200).collect())
}

/// Models do not know the date. A question and its answer before the first message of each day tell it (PLAN 39, same
/// as `buildBody` in chat.ts). A line inside the user's message did not work: Granite repeated it in its answers.
pub const DATE_Q: &str = "What is the date today?";

/// Adds that question and answer, if the messages do not have this day yet.
pub fn add_date(messages: &mut Vec<Value>, day: &str) {
    let answer = format!("Today is {day}.");
    let last = (0..messages.len()).rev().find(|&i| is_date(messages, i));
    if last.is_none_or(|i| messages[i + 1]["content"] != answer) {
        messages.push(json!({"role": "user", "content": DATE_Q}));
        messages.push(json!({"role": "assistant", "content": answer}));
    }
}

/// The date question is at `i`, and its answer is the next message.
pub fn is_date(messages: &[Value], i: usize) -> bool {
    messages[i]["content"] == DATE_Q
        && messages.get(i + 1).is_some_and(|m| {
            m["role"] == "assistant"
                && (m["content"].as_str()).is_some_and(|c| c.starts_with("Today is "))
        })
}

/// The two tools that are on by default (setting web_tools, PLAN 23): they read no local data.
pub const WEB_TOOLS: &[&str] = &["web_search", "web_fetch"];

/// The OpenAI `tools` array for the request: all tools.
pub fn schemas() -> Value {
    schemas_for(false)
}

/// All tools, or only the web tools.
pub fn schemas_for(web_only: bool) -> Value {
    SPECS
        .iter()
        .filter(|s| !web_only || WEB_TOOLS.contains(&s.name))
        .map(|s| {
            let props: serde_json::Map<String, Value> = s
                .params
                .iter()
                .map(|p| {
                    (p.name.to_string(), {
                        let mut v = json!({"type": p.ty, "description": p.desc});
                        if p.ty == "array" {
                            v["items"] = json!({"type": "string"});
                        }
                        if !p.one_of.is_empty() {
                            v["enum"] = json!(p.one_of);
                        }
                        v
                    })
                })
                .collect();
            let required: Vec<&str> = s
                .params
                .iter()
                .filter(|p| p.required)
                .map(|p| p.name)
                .collect();
            json!({"type": "function", "function": {"name": s.name, "description": s.desc,
                "parameters": {"type": "object", "properties": props, "required": required}}})
        })
        .collect()
}

/// Checks the arguments against the schema (PLAN 4.4, TASK-038). Numbers sent as text ("5") are accepted.
fn validate(spec: &Spec, args: &mut Value) -> Result<(), String> {
    let Some(obj) = args.as_object_mut() else {
        return Err("the arguments must be a JSON object".into());
    };
    if let Some(k) = obj
        .keys()
        .find(|k| !spec.params.iter().any(|p| p.name == k.as_str()))
    {
        let known: Vec<&str> = spec.params.iter().map(|p| p.name).collect();
        return Err(format!(
            "unknown argument '{k}'. Arguments: {}",
            if known.is_empty() {
                "none".into()
            } else {
                known.join(", ")
            }
        ));
    }
    for p in spec.params {
        match obj.get_mut(p.name) {
            None | Some(Value::Null) if p.required => {
                return Err(format!("'{}' is required ({})", p.name, p.ty));
            }
            None | Some(Value::Null) => {}
            Some(v) => {
                if p.ty == "integer" {
                    if let Some(n) = v.as_str().and_then(|t| t.trim().parse::<u64>().ok()) {
                        *v = n.into();
                    }
                }
                // Small models often send one path as a plain string.
                if p.ty == "array" && v.is_string() {
                    *v = json!([v.take()]);
                }
                let ok = match p.ty {
                    "string" => v.is_string(),
                    "integer" => v.is_u64(),
                    "array" => v
                        .as_array()
                        .is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_string)),
                    _ => true,
                };
                if !ok {
                    let ty = if p.ty == "array" {
                        "list of strings (not empty)"
                    } else {
                        p.ty
                    };
                    return Err(format!("'{}' must be a {ty}, got {v}", p.name));
                }
                if !p.one_of.is_empty() && !v.as_str().is_some_and(|x| p.one_of.contains(&x)) {
                    return Err(format!(
                        "'{}' must be one of {}, got {v}",
                        p.name,
                        p.one_of.join(", ")
                    ));
                }
            }
        }
    }
    Ok(())
}

pub enum Answer {
    Yes,
    No,
    Always,
}

/// One question to the user.
pub struct Ask {
    /// What will happen: the command, the change, or the paths.
    pub text: String,
    /// "Run?" or "Allow?"
    pub question: &'static str,
    /// What "always" means here, if it is allowed.
    pub always: Option<&'static str>,
}

impl Ask {
    /// The terminal form: text, then `Run? [y/N/a=...] `.
    pub fn line(&self) -> String {
        let a = self.always.map(|a| format!("/a={a}")).unwrap_or_default();
        format!("{}\n{} [y/N{a}] ", self.text, self.question)
    }
}

/// The question to the user. Tests pass a fake; the CLI reads the terminal; the desktop shows a card.
pub type Asker = Box<dyn FnMut(&Ask) -> Answer + Send>;

pub struct Tools {
    /// The work folder. Tools stay inside it unless the user approves a path.
    pub root: PathBuf,
    pub yes: bool,
    trust: BTreeMap<String, String>,
    /// Tools the user answered "a" for in this session.
    always: HashSet<&'static str>,
    /// Folders outside the root the user allowed to read in this session.
    extra_read: Vec<PathBuf>,
    ask: Asker,
    /// Bad tool arguments so far. The second one stops the loop (one retry, TASK-038).
    pub bad_args: u32,
    /// From the setting `tool_minutes`; a test sets a short one.
    pub limit: Duration,
    /// Search keys for web_search. The caller sets them from the settings.
    pub web: super::web::Web,
    /// Only web_search and web_fetch (no -x / wrench off, setting web_tools on).
    pub web_only: bool,
    /// No internet now: all tools but web_search and web_fetch (PLAN 91).
    pub no_web: bool,
    last_search: String,
    /// The addresses of the last search, and those Hey opened since: a page that does not open is replaced (PLAN 78).
    results: Vec<String>,
    opened: Vec<String>,
    stand_ins: Vec<String>,
}

/// The longest time one tool call may run, when the setting `tool_minutes` is not changed.
pub const LIMIT: Duration = Duration::from_secs(300);

/// A time for people: "850 ms", "6.4 s", "2 min 5 s".
pub fn took(d: Duration) -> String {
    match d.as_millis() {
        ms if ms < 1000 => format!("{ms} ms"),
        ms if ms < 60_000 => format!("{:.1} s", ms as f64 / 1000.0),
        ms => format!("{} min {} s", ms / 60_000, ms % 60_000 / 1000),
    }
}

pub struct Outcome {
    pub text: String,
    pub bad_args: bool,
    /// The time the tool itself ran, without the wait for the user's answer to a question.
    pub took: Duration,
}

thread_local! {
    /// When the running tool call must end; `walk` stops there.
    static DEADLINE: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

impl Tools {
    pub fn new(root: PathBuf, yes: bool, trust: BTreeMap<String, String>, ask: Asker) -> Tools {
        let root = real(&std::path::absolute(&root).unwrap_or(root));
        Tools {
            root,
            yes,
            trust,
            always: HashSet::new(),
            extra_read: vec![],
            ask,
            bad_args: 0,
            limit: LIMIT,
            web: Default::default(),
            web_only: false,
            no_web: false,
            last_search: String::new(),
            results: vec![],
            opened: vec![],
            stand_ins: vec![],
        }
    }

    fn offers(&self, name: &str) -> bool {
        let web = WEB_TOOLS.contains(&name);
        if web { !self.no_web } else { !self.web_only }
    }

    /// The tool list for the request.
    pub fn schemas(&self) -> Value {
        let mut all = schemas_for(self.web_only);
        if let Some(list) = all.as_array_mut() {
            list.retain(|t| self.offers(t["function"]["name"].as_str().unwrap_or("")));
        }
        all
    }

    /// The system message for a tool run: the facts small models get wrong if they guess.
    pub fn system_note(&self) -> String {
        if self.web_only {
            return "You can search the web (web_search) and read web pages (web_fetch). \
                 Use them for recent events, new versions, prices and other facts that may have changed since your training. \
                 Do not use them for greetings, general knowledge or writing tasks. Say which sources you used."
                .to_string();
        }
        let web = if self.no_web {
            ". The PC has no internet now, so there are no web tools: say so when asked for live information"
        } else {
            " and the web"
        };
        format!(
            "You can use tools on the user's Windows PC{web}. Folders: current folder (also called \"this folder\"): {}. \
             Downloads: {}. Desktop: {}. Documents: {}. When the user names one of these folders, pass its full path. \
             A file or folder name without a folder is in the current folder: pass only the name. \
             Use the tools to get facts; do not guess file names or sizes. When the task is done, answer in plain text.",
            self.root.display(),
            known_folder(DOWNLOADS).unwrap_or_else(|| "unknown".into()),
            known_folder("Desktop").unwrap_or_else(|| "unknown".into()),
            known_folder("Personal").unwrap_or_else(|| "unknown".into()),
        )
    }

    /// Runs one tool call and returns the text for the model.
    pub async fn call(
        &mut self,
        name: &str,
        args: &str,
        note: &mut (dyn FnMut(&str) + Send),
    ) -> Outcome {
        let bad = |msg: String| Outcome {
            text: format!(
                "Error: bad arguments for {name}: {msg}. Fix the arguments and call the tool again."
            ),
            bad_args: true,
            took: Duration::ZERO,
        };
        let on = |s: &&Spec| self.offers(s.name);
        let Some(spec) = SPECS.iter().filter(on).find(|s| s.name == name) else {
            let names: Vec<&str> = SPECS.iter().filter(on).map(|s| s.name).collect();
            return bad(format!(
                "there is no tool '{name}'. Tools: {}",
                names.join(", ")
            ));
        };
        let mut v: Value =
            match serde_json::from_str(if args.trim().is_empty() { "{}" } else { args }) {
                Ok(v) => v,
                Err(e) => return bad(format!("the arguments are not valid JSON ({e})")),
            };
        if let Err(e) = validate(spec, &mut v) {
            return bad(e);
        }
        // Before the question, so the user sees the command that really runs.
        if name == "run_shell"
            && let Some(c) = v["command"].as_str()
        {
            v["command"] = real_folders(c, &moved_folders()).into();
        }
        if name == "web_search"
            && let (Some(place), Some(q)) = (&self.web.place, v["query"].as_str())
            && super::web::is_general(q)
        {
            v["query"] = format!("{q} {place}").into();
        }
        let paths: Vec<PathBuf> = spec
            .paths
            .iter()
            .flat_map(|k| match &v[*k] {
                Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
                x => x.as_str().into_iter().collect::<Vec<_>>(),
            })
            .map(|s| resolve(&self.root, s))
            .collect();
        let target = paths.first().cloned().unwrap_or_else(|| self.root.clone());
        note(&format!("{name} {}", summary(spec, &v, &paths)));
        if let Err(e) = self.gate(spec, &paths, &v) {
            return Outcome {
                text: e,
                bad_args: false,
                took: Duration::ZERO,
            };
        }
        // The desktop work folder is made on first use (PLAN 22).
        if !matches!(spec.name, "get_system_info" | "web_search" | "web_fetch") {
            let _ = std::fs::create_dir_all(&self.root);
        }
        // No tool runs longer than `limit` (Settings: tool_minutes). Dropping the work stops a command (with
        // all it started), rg and a web request. A file search does not pause, so `walk` looks at `DEADLINE`.
        let (limit, at) = (self.limit, Instant::now());
        let work = async {
            DEADLINE.set(Some(at + limit)); // for the file searches, which run in this same step
            match spec.name {
                "run_shell" => {
                    run_shell(
                        v["command"].as_str().unwrap_or(""),
                        v["timeout_s"]
                            .as_u64()
                            .unwrap_or(60)
                            .clamp(1, limit.as_secs() + 5), // at the limit or above, Hey's own limit answers first
                        &self.root,
                    )
                    .await
                }
                "read_file" => read_file(&target, v["offset"].as_u64(), v["limit"].as_u64()),
                "write_file" => backup(&target).and_then(|b| {
                    std::fs::write(&target, v["content"].as_str().unwrap_or(""))
                        .map(|_| {
                            format!(
                                "Wrote {} ({} bytes).{b}",
                                target.display(),
                                v["content"].as_str().unwrap_or("").len()
                            )
                        })
                        .map_err(|e| format!("Error: cannot write {}: {e}.{b}", target.display()))
                }),
                "edit_file" => edit_file(
                    &target,
                    v["old_text"].as_str().unwrap_or(""),
                    v["new_text"].as_str().unwrap_or(""),
                ),
                "list_dir" => list_dir(&target),
                "find_files" => find_files(
                    &target,
                    v["pattern"].as_str().unwrap_or("*"),
                    v["sort_by"].as_str().unwrap_or("name"),
                    v["limit"].as_u64().unwrap_or(50).clamp(1, 500) as usize,
                ),
                "search_text" => {
                    search_text(
                        &target,
                        v["text"].as_str().unwrap_or(""),
                        v["pattern"].as_str().unwrap_or("*"),
                    )
                    .await
                }
                "make_dir" => std::fs::create_dir_all(&target)
                    .map(|_| format!("Made folder {}.", target.display()))
                    .map_err(|e| format!("Error: cannot make {}: {e}", target.display())),
                "move_path" => move_path(&paths[0], &paths[1]),
                "delete_path" => Ok(paths
                    .iter()
                    .map(|p| delete_path(p, &self.root).unwrap_or_else(|e| e))
                    .collect::<Vec<_>>()
                    .join("\n")),
                "get_system_info" => Ok(system_info(&self.root)),
                "web_search" => {
                    self.last_search = v["query"].as_str().unwrap_or("").to_string();
                    let r = self
                        .web
                        .search(
                            v["query"].as_str().unwrap_or(""),
                            v["max_results"].as_u64().unwrap_or(5) as usize,
                        )
                        .await;
                    self.results = (r.iter().flat_map(|t| t.lines()))
                        .map(str::trim)
                        .filter(|l| l.starts_with("http") && !l.contains(' '))
                        .map(String::from)
                        .collect();
                    self.opened.clear();
                    self.stand_ins.clear();
                    r
                }
                "web_fetch" => {
                    // Small models often leave `about` out: the last search says what the user wants.
                    let about = v["about"].as_str().unwrap_or(&self.last_search).to_string();
                    self.open_page(v["url"].as_str().unwrap_or("").trim(), &about)
                        .await
                }
                _ => unreachable!(),
            }
        };
        let text = tokio::time::timeout(limit, work).await;
        DEADLINE.set(None);
        let spent = at.elapsed();
        let text = match text {
            Ok(t) if spent < limit => t,
            _ => Err(format!(
                "Error: {name} did not finish in {} and Hey stopped it. Do not run it again like this: ask for less, or tell the user.",
                took(limit)
            )),
        };
        let mut text = text.unwrap_or_else(|e| e);
        if let Some(p) = paths
            .iter()
            .find(|p| text.starts_with("Error") && !p.exists())
        {
            text += &folder_hint(p, &user_folders());
        }
        Outcome {
            text: cap(text),
            bad_args: false,
            took: spent,
        }
    }

    /// web_fetch. A search result that does not open is replaced by the next result (at most 2 tries): the model has
    /// nothing to read otherwise, and asking it again costs a small PC many seconds.
    async fn open_page(&mut self, url: &str, about: &str) -> Result<String, String> {
        let key = |u: &str| u.trim_end_matches('/').to_string();
        self.opened.push(key(url));
        // The model can ask for a page that Hey gave it just now in place of another one.
        let known = self.stand_ins.iter().position(|u| *u == key(url));
        let first = match known {
            Some(i) => {
                self.stand_ins.remove(i);
                Err("Error: the text of this page is already above.".to_string())
            }
            None => self.web.fetch(url, about).await,
        };
        let Err(e) = first else { return first };
        if !self.results.iter().any(|u| key(u) == key(url)) {
            return Err(e);
        }
        for _ in 0..2 {
            let Some(next) =
                (self.results.iter().find(|u| !self.opened.contains(&key(u)))).cloned()
            else {
                break;
            };
            self.opened.push(key(&next));
            if let Ok(t) = self.web.fetch(&next, about).await {
                self.stand_ins.push(key(&next));
                let why = if known.is_some() {
                    "is already above"
                } else {
                    "did not open"
                };
                return Ok(format!(
                    "({url} {why}, so Hey opened another search result.)\n\n{t}"
                ));
            }
        }
        Err(e)
    }

    /// The safety check (TASK-037, PLAN 22). Err = the text the model gets instead of a result.
    fn gate(&mut self, spec: &Spec, paths: &[PathBuf], v: &Value) -> Result<(), String> {
        let trust = self
            .trust
            .get(spec.name)
            .map(String::as_str)
            .unwrap_or(match spec.kind {
                Kind::Danger => "ask",
                _ => "allow",
            });
        if trust == "deny" {
            return Err(format!(
                "The user turned off the {} tool (hey config set tool_trust.{} ...). Do not use it.",
                spec.name, spec.name
            ));
        }
        if spec.kind != Kind::Read {
            if let Some(p) = paths.iter().find(|p| protected(p)) {
                return Err(format!(
                    "Refused: Hey never changes {} (a drive, a Windows folder, or the user's home, Desktop, Documents or Downloads folder itself). Tell the user to do it in Explorer if it is really needed.",
                    p.display()
                ));
            }
        }
        if spec.name == "run_shell" {
            if let Some(b) = blocked(v["command"].as_str().unwrap_or("")) {
                return Err(format!(
                    "Refused: Hey does not run this command ({b}). It can damage Windows or delete too much. Tell the user to run it themselves if it is really needed."
                ));
            }
        }
        let no = || {
            Err(
                "The user said no. Do not do this again; ask the user what to do instead."
                    .to_string(),
            )
        };
        let outside: Vec<&PathBuf> = paths
            .iter()
            .filter(|p| {
                !inside(&self.root, p)
                    && !(spec.kind == Kind::Read && self.extra_read.iter().any(|r| inside(r, p)))
            })
            .collect();
        if !outside.is_empty() {
            // --yes never reaches outside the work folder: the user must see each such path.
            let list: Vec<String> = outside
                .iter()
                .map(|p| format!("  {}", p.display()))
                .collect();
            if spec.kind == Kind::Read {
                let ask = Ask {
                    text: format!(
                        "{} wants to read outside the work folder {}:\n{}",
                        spec.name,
                        self.root.display(),
                        list.join("\n")
                    ),
                    question: "Allow?",
                    always: Some("always for this folder"),
                };
                return match (self.ask)(&ask) {
                    Answer::Yes => Ok(()),
                    Answer::Always => {
                        let p = outside[0];
                        self.extra_read.push(if p.is_dir() {
                            p.clone()
                        } else {
                            p.parent().unwrap_or(p).to_path_buf()
                        });
                        Ok(())
                    }
                    Answer::No => no(),
                };
            }
            let ask = Ask {
                text: format!(
                    "{}\nThis is outside the work folder {}:\n{}",
                    preview(spec, v, paths),
                    self.root.display(),
                    list.join("\n")
                ),
                question: "Run?",
                always: None,
            };
            return match (self.ask)(&ask) {
                Answer::Yes => Ok(()),
                _ => no(),
            };
        }
        // An overwrite that cannot be undone (too big for the Recycle Bin) asks like a danger.
        let lossy = matches!(spec.name, "write_file" | "edit_file")
            && paths.first().is_some_and(|p| p.is_file() && !fits_bin(p));
        let danger = spec.kind == Kind::Danger || lossy;
        let skip = if danger {
            trust == "allow" || self.yes || self.always.contains(spec.name)
        } else {
            trust != "ask" || self.always.contains(spec.name)
        };
        if spec.kind == Kind::Read || skip {
            return Ok(());
        }
        let mut text = preview(spec, v, paths);
        if lossy {
            text += "\nThe old file is too big for the Recycle Bin: this change cannot be undone.";
        }
        match (self.ask)(&Ask {
            text,
            question: "Run?",
            always: Some("always this session"),
        }) {
            Answer::Yes => Ok(()),
            Answer::Always => {
                self.always.insert(spec.name);
                Ok(())
            }
            Answer::No => no(),
        }
    }
}

/// One line for the user: which tool runs on what.
fn summary(spec: &Spec, v: &Value, paths: &[PathBuf]) -> String {
    match spec.name {
        "run_shell" => v["command"]
            .as_str()
            .unwrap_or("")
            .lines()
            .next()
            .unwrap_or("")
            .chars()
            .take(100)
            .collect(),
        "web_search" => v["query"].as_str().unwrap_or("").to_string(),
        "web_fetch" => v["url"].as_str().unwrap_or("").to_string(),
        "find_files" | "search_text" => format!(
            "{} in {}",
            v["pattern"].as_str().or(v["text"].as_str()).unwrap_or("*"),
            paths
                .first()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "the work folder".into())
        ),
        "delete_path" => paths
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", "),
        _ => paths
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(" -> "),
    }
}

/// What the user sees before an action: the exact command, or the change.
fn preview(spec: &Spec, v: &Value, paths: &[PathBuf]) -> String {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let p0 = paths
        .first()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let head = |t: &str, prefix: &str| {
        let lines: Vec<&str> = t.lines().collect();
        let mut out: Vec<String> = lines
            .iter()
            .take(30)
            .map(|l| format!("{prefix}{l}"))
            .collect();
        if lines.len() > 30 {
            out.push(format!("{prefix}... ({} more lines)", lines.len() - 30));
        }
        out.join("\n")
    };
    match spec.name {
        "run_shell" => format!("PowerShell command:\n{}", head(&s("command"), "  ")),
        "write_file" => {
            let old = std::fs::metadata(&paths[0])
                .ok()
                .map(|m| format!("replaces the old file of {} bytes", m.len()))
                .unwrap_or_else(|| "new file".into());
            format!(
                "Write {p0} ({} bytes, {old}):\n{}",
                s("content").len(),
                head(&s("content"), "  | ")
            )
        }
        "edit_file" => format!(
            "Edit {p0}:\n{}\n{}",
            head(&s("old_text"), "  - "),
            head(&s("new_text"), "  + ")
        ),
        "make_dir" => format!("Make folder {p0}"),
        "move_path" => format!("Move {p0}\n  to {}", paths[1].display()),
        "delete_path" => format!(
            "Move to the Recycle Bin:\n{}",
            paths
                .iter()
                .map(|p| format!("  {} ({})", p.display(), gb(tree_size(p))))
                .collect::<Vec<_>>()
                .join("\n")
        ),
        _ => format!("{} {p0}", spec.name),
    }
}

// ---------- paths ----------

/// The full, real path: `..` removed, junctions and links followed (for the part that exists), no `\\?\`.
pub fn resolve(base: &Path, p: &str) -> PathBuf {
    let raw = Path::new(p.trim());
    let joined = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        base.join(raw)
    };
    real(&std::path::absolute(&joined).unwrap_or(joined))
}

fn real(p: &Path) -> PathBuf {
    let mut tail = vec![];
    let mut cur = p.to_path_buf();
    loop {
        if let Ok(c) = std::fs::canonicalize(&cur) {
            let mut r = strip_verbatim(&c);
            for t in tail.iter().rev() {
                r.push(t);
            }
            return r;
        }
        match (cur.file_name().map(|n| n.to_os_string()), cur.parent()) {
            (Some(n), Some(parent)) => {
                tail.push(n);
                cur = parent.to_path_buf();
            }
            _ => return p.to_path_buf(),
        }
    }
}

fn strip_verbatim(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p.to_path_buf()
    }
}

/// `p` is `root` or below it. Windows paths: letter case does not matter.
pub fn inside(root: &Path, p: &Path) -> bool {
    let low = |x: &Path| {
        x.components()
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect::<Vec<_>>()
    };
    let (r, q) = (low(root), low(p));
    q.len() >= r.len() && q[..r.len()] == r[..]
}

// ---------- the tools ----------

fn cap(mut s: String) -> String {
    if s.len() <= CAP {
        return s;
    }
    let cut = |n: usize, s: &str| (0..=n).rev().find(|&i| s.is_char_boundary(i)).unwrap_or(0);
    let head = cut(14 * 1024, &s);
    let tail_start = (s.len() - 6 * 1024..s.len())
        .find(|&i| s.is_char_boundary(i))
        .unwrap_or(s.len());
    let removed = tail_start - head;
    let tail = s.split_off(tail_start);
    s.truncate(head);
    format!("{s}\n... ({removed} bytes cut) ...\n{tail}")
}

fn gb(n: u64) -> String {
    match n {
        n if n >= 1 << 30 => format!("{:.1} GB", n as f64 / (1u64 << 30) as f64),
        n if n >= 1 << 20 => format!("{:.1} MB", n as f64 / (1u64 << 20) as f64),
        n if n >= 1 << 10 => format!("{:.1} KB", n as f64 / 1024.0),
        n => format!("{n} bytes"),
    }
}

/// "2026-12-22 14:05 UTC". No date crate: days to a civil date (Howard Hinnant's algorithm).
fn date(t: SystemTime) -> String {
    let secs = t
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02} UTC",
        rem / 3600,
        rem % 3600 / 60
    )
}

fn is_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|&b| b == 0)
}

fn read_file(p: &Path, offset: Option<u64>, limit: Option<u64>) -> Result<String, String> {
    let bytes = std::fs::read(p).map_err(|e| format!("Error: cannot read {}: {e}", p.display()))?;
    if is_binary(&bytes) {
        return Err(format!(
            "{} is a binary file ({}), not text.",
            p.display(),
            gb(bytes.len() as u64)
        ));
    }
    let text = String::from_utf8_lossy(&bytes);
    if offset.is_none() && limit.is_none() {
        return Ok(text.into_owned());
    }
    let start = offset.unwrap_or(1).max(1) as usize - 1;
    let lines: Vec<&str> = text
        .lines()
        .skip(start)
        .take(limit.unwrap_or(u64::MAX) as usize)
        .collect();
    Ok(lines.join("\n"))
}

fn edit_file(p: &Path, old: &str, new: &str) -> Result<String, String> {
    let text = std::fs::read_to_string(p)
        .map_err(|e| format!("Error: cannot read {}: {e}", p.display()))?;
    match text.matches(old).count() {
        _ if old.is_empty() => Err("Error: old_text is empty.".into()),
        0 => Err(format!(
            "Error: old_text was not found in {}. Read the file first and copy the text exactly.",
            p.display()
        )),
        1 => {
            let b = backup(p)?;
            std::fs::write(p, text.replacen(old, new, 1))
                .map(|_| format!("Edited {}.{b}", p.display()))
                .map_err(|e| format!("Error: cannot write {}: {e}.{b}", p.display()))
        }
        n => Err(format!(
            "Error: old_text appears {n} times in {}. Give a longer, unique piece of text.",
            p.display()
        )),
    }
}

fn list_dir(p: &Path) -> Result<String, String> {
    let rd =
        std::fs::read_dir(p).map_err(|e| format!("Error: cannot list {}: {e}", p.display()))?;
    let mut rows: Vec<(bool, String, u64, Option<SystemTime>)> = rd
        .flatten()
        .map(|e| {
            let m = e.metadata().ok();
            let dir = m.as_ref().is_some_and(|m| m.is_dir());
            (
                dir,
                e.file_name().to_string_lossy().into_owned(),
                m.as_ref().map_or(0, |m| m.len()),
                m.and_then(|m| m.modified().ok()),
            )
        })
        .collect();
    rows.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(a.1.to_lowercase().cmp(&b.1.to_lowercase()))
    });
    let total = rows.len();
    let mut out = vec![format!("{} ({total} items)", p.display())];
    for (dir, name, size, t) in rows.into_iter().take(500) {
        let when = t.map(date).unwrap_or_default();
        out.push(if dir {
            format!("dir   {name}\\  {when}")
        } else {
            format!("file  {name}  {}  {when}", gb(size))
        });
    }
    if total > 500 {
        out.push(format!("... and {} more", total - 500));
    }
    Ok(out.join("\n"))
}

/// Wildcards, not case sensitive: `*` any text, `?` one character.
fn glob(pat: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (
        pat.to_lowercase().chars().collect(),
        text.to_lowercase().chars().collect(),
    );
    let (mut i, mut j, mut star, mut mark) = (0, 0, None, 0);
    while j < t.len() {
        if i < p.len() && (p[i] == '?' || p[i] == t[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some(i);
            mark = j;
            i += 1;
        } else if let Some(s) = star {
            i = s + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    p[i..].iter().all(|&c| c == '*')
}

/// Every file below `root`, links and junctions not followed (no loops). Stops after `max` entries.
fn walk(root: &Path, max: usize, mut f: impl FnMut(&Path, &std::fs::Metadata)) -> bool {
    let mut stack = vec![root.to_path_buf()];
    let mut seen = 0;
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            seen += 1;
            if seen > max || DEADLINE.get().is_some_and(|d| Instant::now() >= d) {
                return false;
            }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(e.path());
            } else if let Ok(m) = e.metadata() {
                f(&e.path(), &m);
            }
        }
    }
    true
}

fn find_files(dir: &Path, pattern: &str, sort_by: &str, limit: usize) -> Result<String, String> {
    if !dir.is_dir() {
        return Err(format!("Error: {} is not a folder.", dir.display()));
    }
    if !matches!(sort_by, "name" | "size" | "modified") {
        return Err(format!(
            "Error: sort_by must be name, size or modified, got '{sort_by}'."
        ));
    }
    let mut hits: Vec<(PathBuf, u64, SystemTime)> = vec![];
    let complete = walk(dir, 300_000, |p, m| {
        if glob(
            pattern,
            &p.file_name().unwrap_or_default().to_string_lossy(),
        ) {
            hits.push((
                p.to_path_buf(),
                m.len(),
                m.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            ));
        }
    });
    match sort_by {
        "size" => hits.sort_by(|a, b| b.1.cmp(&a.1)),
        "modified" => hits.sort_by(|a, b| b.2.cmp(&a.2)),
        _ => hits.sort_by(|a, b| a.0.cmp(&b.0)),
    }
    let total = hits.len();
    let mut out = vec![format!(
        "{total} files match {pattern} in {} (sorted by {sort_by})",
        dir.display()
    )];
    out.extend(
        hits.into_iter()
            .take(limit)
            .map(|(p, size, t)| format!("{}  {}  {}", p.display(), gb(size), date(t))),
    );
    if total > limit {
        out.push(format!("... {} more not shown", total - limit));
    }
    if !complete {
        out.push("Note: the folder is very big; the search stopped after 300,000 entries.".into());
    }
    Ok(out.join("\n"))
}

async fn search_text(dir: &Path, text: &str, pattern: &str) -> Result<String, String> {
    if text.is_empty() {
        return Err("Error: text is empty.".into());
    }
    if !dir.is_dir() {
        return Err(format!("Error: {} is not a folder.", dir.display()));
    }
    if let Some(rg) = on_path("rg.exe")
        && let Some(r) = search_rg(&rg, dir, text, pattern).await
    {
        return Ok(r);
    }
    search_builtin(dir, text, pattern)
}

/// ripgrep, much faster on big folders. Same rules as the built-in search: plain text, any case,
/// hidden and git-ignored files too, files up to 5 MB, 100 matches. None = rg failed: use the built-in one.
async fn search_rg(rg: &Path, dir: &Path, text: &str, pattern: &str) -> Option<String> {
    let out = tokio::process::Command::new(rg)
        .args([
            "--fixed-strings",
            "--ignore-case",
            "--hidden",
            "--no-ignore",
            "--line-number",
        ])
        .args([
            "--with-filename",
            "--no-heading",
            "--color",
            "never",
            "--max-filesize",
            "5M",
        ])
        .args([
            "--no-messages",
            "--glob-case-insensitive",
            "--field-match-separator",
            "\t",
        ])
        .args(["--glob", pattern, "--", text])
        .arg(dir)
        .stdin(std::process::Stdio::null())
        .creation_flags(0x0800_0000)
        .kill_on_drop(true) // the time limit of `Tools::call` stops it
        .output()
        .await
        .ok()?;
    // Exit code 1 = no match, 2 = some files could not be read (matches still count).
    if out.status.code() == Some(1) && out.stdout.is_empty() {
        return Some(format!("No lines with '{text}' in {}.", dir.display()));
    }
    if out.stdout.is_empty() {
        return None;
    }
    let mut lines: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            // Windows names cannot hold a tab, so it splits path, line number and text safely.
            let mut f = l.splitn(3, '\t');
            let (p, n, t) = (f.next()?, f.next()?, f.next()?);
            Some(format!(
                "{p}:{n}: {}",
                t.trim().chars().take(200).collect::<String>()
            ))
        })
        .collect();
    lines.sort();
    if lines.len() > 100 {
        lines.truncate(100);
        lines.push("... stopped at 100 matches".into());
    }
    Some(lines.join("\n"))
}

fn search_builtin(dir: &Path, text: &str, pattern: &str) -> Result<String, String> {
    let needle = text.to_lowercase();
    let (mut out, mut files) = (vec![], 0);
    walk(dir, 100_000, |p, m| {
        if out.len() >= 100
            || files >= 20_000
            || m.len() > 5 << 20
            || !glob(
                pattern,
                &p.file_name().unwrap_or_default().to_string_lossy(),
            )
        {
            return;
        }
        files += 1;
        let Ok(bytes) = std::fs::read(p) else { return };
        if is_binary(&bytes) {
            return;
        }
        for (n, line) in String::from_utf8_lossy(&bytes).lines().enumerate() {
            if line.to_lowercase().contains(&needle) && out.len() < 100 {
                out.push(format!(
                    "{}:{}: {}",
                    p.display(),
                    n + 1,
                    line.trim().chars().take(200).collect::<String>()
                ));
            }
        }
    });
    if out.is_empty() {
        return Ok(format!(
            "No lines with '{text}' in {} ({files} files searched).",
            dir.display()
        ));
    }
    if out.len() >= 100 {
        out.push("... stopped at 100 matches".into());
    }
    Ok(out.join("\n"))
}

fn move_path(from: &Path, to: &Path) -> Result<String, String> {
    if !from.exists() {
        return Err(format!("Error: {} does not exist.", from.display()));
    }
    if to.exists() {
        return Err(format!(
            "Error: {} already exists. Pick another name.",
            to.display()
        ));
    }
    std::fs::rename(from, to)
        .map(|_| format!("Moved {} to {}.", from.display(), to.display()))
        .map_err(|e| format!("Error: cannot move: {e}"))
}

fn tree_size(p: &Path) -> u64 {
    if p.is_file() {
        return std::fs::metadata(p).map_or(0, |m| m.len());
    }
    let mut n = 0;
    walk(p, 200_000, |_, m| n += m.len());
    n
}

fn delete_path(p: &Path, root: &Path) -> Result<String, String> {
    if !p.exists() {
        return Err(format!("Error: {} does not exist.", p.display()));
    }
    if p.parent().is_none() || inside(p, root) {
        return Err(format!(
            "Error: Hey does not delete {} (a drive or the work folder itself).",
            p.display()
        ));
    }
    // Windows deletes for good, with no question, what does not fit in the Recycle Bin.
    let size = tree_size(p);
    if crate::win::recycle_capacity(p).is_some_and(|cap| size > cap) {
        return Err(format!(
            "Error: {} is {}, bigger than the Recycle Bin of its drive, so Windows would delete it for good. Tell the user to delete it in Explorer.",
            p.display(),
            gb(size)
        ));
    }
    crate::win::recycle(p)
        .map(|_| format!("Moved {} to the Recycle Bin.", p.display()))
        .map_err(|e| format!("Error: {e}"))
}

/// Before an overwrite or edit: the old file goes to the Recycle Bin, so the user can undo it.
/// A file too big for the bin was approved in `gate` and is overwritten without a copy.
fn backup(p: &Path) -> Result<&'static str, String> {
    if !p.is_file() || !fits_bin(p) {
        return Ok("");
    }
    crate::win::recycle(p)
        .map(|_| " The old version is in the Recycle Bin.")
        .map_err(|e| {
            format!(
                "Error: cannot put the old {} in the Recycle Bin, so it was not changed: {e}",
                p.display()
            )
        })
}

fn fits_bin(p: &Path) -> bool {
    crate::win::recycle_capacity(p).is_none_or(|cap| tree_size(p) <= cap)
}

/// Folders Hey never changes: drive roots, Windows, Program Files, ProgramData, and the user's
/// home, Desktop, Documents and Downloads folders themselves (or a folder that holds them).
/// Files inside home/Desktop/Documents/Downloads are fine. Idea from AgentDesk; no code copied.
fn protected(p: &Path) -> bool {
    if p.parent().is_none() {
        return true;
    }
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let system = [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
    ];
    if system
        .iter()
        .filter_map(|k| env(k))
        .any(|base| inside(&base, p))
    {
        return true;
    }
    let mut homes: Vec<PathBuf> = env("USERPROFILE").into_iter().collect();
    homes.extend(
        [
            "Desktop",
            "Personal",
            "{374DE290-123F-4565-9164-39C4925E467B}",
        ]
        .iter()
        .filter_map(|n| known_folder(n).map(PathBuf::from)),
    );
    homes.iter().any(|h| inside(p, h))
}

/// Shell commands refused before the question: they can wreck Windows or wipe a drive or folder tree.
/// shortcut: word matching, not a PowerShell parser; a reworded command gets through, so run_shell
/// still always asks. Idea from AgentDesk; no code copied.
fn blocked(command: &str) -> Option<&'static str> {
    let c = command.to_lowercase();
    const BAD: &[&str] = &[
        "format-volume",
        "clear-disk",
        "initialize-disk",
        "remove-partition",
        "diskpart",
        "bcdedit",
        "vssadmin delete",
        "wbadmin delete",
        "cipher /w",
        "stop-computer",
        "restart-computer",
        "shutdown",
        "reg delete hklm",
        "remove-item hklm:",
        "takeown",
    ];
    if let Some(b) = BAD.iter().find(|b| c.contains(*b)) {
        return Some(b);
    }
    let words: Vec<String> = c
        .split(|ch: char| {
            ch.is_whitespace() || ch == ';' || ch == '|' || ch == '&' || ch == '(' || ch == ')'
        })
        .map(|w| {
            w.trim_matches(|ch| ch == '"' || ch == '\'' || ch == ',')
                .to_string()
        })
        .filter(|w| !w.is_empty())
        .collect();
    let drive = |w: &str| {
        let w = w.trim_end_matches(['\\', '/']);
        w.len() == 2 && w.ends_with(':') && w.as_bytes()[0].is_ascii_alphabetic()
    };
    if words.windows(2).any(|w| w[0] == "format" && drive(&w[1])) {
        return Some("format");
    }
    let delete = ["remove-item", "rm", "rmdir", "rd", "del", "erase", "ri"];
    let recursive = ["-recurse", "-r", "-rf", "/s"];
    if words.iter().any(|w| delete.contains(&w.as_str()))
        && words
            .iter()
            .any(|w| recursive.contains(&w.as_str()) || w.starts_with("-rec"))
    {
        let env = |k: &str| std::env::var(k).unwrap_or_default().to_lowercase();
        let homes = [
            env("USERPROFILE"),
            env("SystemRoot"),
            env("ProgramFiles"),
            "c:\\users".into(),
            "c:\\windows".into(),
        ];
        let special = [
            "~",
            "$home",
            "$env:userprofile",
            "%userprofile%",
            "$env:systemroot",
            "$env:windir",
        ];
        let hit = words.iter().any(|w| {
            let t = w.trim_end_matches(['\\', '/']);
            drive(w)
                || special.contains(&t)
                || homes
                    .iter()
                    .any(|h| !h.is_empty() && t == h.trim_end_matches('\\'))
        });
        if hit {
            return Some("a recursive delete of a drive, Windows or the home folder");
        }
    }
    None
}

/// Explorer's real path for a known folder ("Shell Folders" has it expanded), for example Downloads.
fn known_folder(name: &str) -> Option<String> {
    crate::win::reg_text(
        false,
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders",
        name,
    )
}

/// The registry name of the Downloads folder.
const DOWNLOADS: &str = "{374DE290-123F-4565-9164-39C4925E467B}";

/// Where Downloads, Desktop and Documents really are.
fn user_folders() -> Vec<(&'static str, String)> {
    [
        ("Downloads", DOWNLOADS),
        ("Desktop", "Desktop"),
        ("Documents", "Personal"),
    ]
    .into_iter()
    .filter_map(|(n, key)| Some((n, known_folder(key)?)))
    .collect()
}

/// Small models copy a long path wrong ("C:\\Users\\Jo\\Downloads") and guess again and again: name the right one.
fn folder_hint(wrong: &Path, folders: &[(&str, String)]) -> String {
    folders
        .iter()
        .find(|(n, real)| {
            !wrong.starts_with(real) && wrong.iter().any(|c| c.eq_ignore_ascii_case(n))
        })
        .map(|(n, real)| format!(" The {n} folder of the user is {real}. Use exactly this path."))
        .unwrap_or_default()
}

/// The ones that are not in the user's home any more (the user or OneDrive moved them).
fn moved_folders() -> Vec<(&'static str, String)> {
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    user_folders()
        .into_iter()
        .filter(|(n, real)| !real.eq_ignore_ascii_case(&format!("{home}\\{n}")))
        .collect()
}

/// Models write `$env:USERPROFILE\Downloads` although the system note has the real folder. A moved folder often leaves an
/// empty one there, so the model gets no files and no error, and tries again and again. Full paths stay as they are.
/// shortcut: a real folder with a space is only put in right after a quote, where it cannot break the command.
fn real_folders(command: &str, moved: &[(&str, String)]) -> String {
    let mut out = command.to_string();
    for (name, real) in moved {
        for home in [
            "$env:USERPROFILE",
            "${env:USERPROFILE}",
            "$($env:USERPROFILE)",
            "%USERPROFILE%",
            "$HOME",
            "~",
        ] {
            for sep in ['\\', '/'] {
                let find = format!("{home}{sep}{name}").to_ascii_lowercase();
                let mut from = 0;
                while let Some(at) = out.to_ascii_lowercase()[from..]
                    .find(&find)
                    .map(|i| i + from)
                {
                    let end = at + find.len();
                    let before = out[..at].chars().next_back();
                    let after = out[end..].chars().next();
                    let part = |c: Option<char>| {
                        c.is_some_and(|c| c.is_alphanumeric() || "_-.".contains(c))
                    };
                    let quoted = matches!(before, Some('"' | '\''));
                    if part(after)
                        || part(before)
                        || (!quoted && real.contains([' ', '(', ')', '&', '\'', ',']))
                    {
                        from = end;
                        continue;
                    }
                    out.replace_range(at..end, real);
                    from = at + real.len();
                }
            }
        }
    }
    out
}

fn system_info(root: &Path) -> String {
    let nt = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let build: u32 = crate::win::reg_text(true, nt, "CurrentBuild")
        .and_then(|b| b.parse().ok())
        .unwrap_or(0);
    // ProductName still says "Windows 10" on Windows 11; the build number tells them apart.
    let product = crate::win::reg_text(true, nt, "ProductName").unwrap_or_else(|| "Windows".into());
    let product = if build >= 22000 {
        product.replace("Windows 10", "Windows 11")
    } else {
        product
    };
    let version = crate::win::reg_text(true, nt, "DisplayVersion").unwrap_or_default();
    let cpu = crate::win::reg_text(
        true,
        r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        "ProcessorNameString",
    )
    .unwrap_or_default();
    let (total, free) = crate::win::ram();
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let drives: Vec<String> = ('C'..='Z')
        .filter_map(|d| {
            let p = PathBuf::from(format!("{d}:\\"));
            crate::win::free_bytes(&p).map(|f| format!("{d}: {} free", gb(f)))
        })
        .collect();
    let folder = |n: &str| known_folder(n).unwrap_or_else(|| "unknown".into());
    [
        format!("Windows: {product} {version} (build {build})"),
        format!(
            "Computer: {}, user: {}",
            env("COMPUTERNAME"),
            env("USERNAME")
        ),
        format!(
            "CPU: {} ({} logical cores)",
            cpu.trim(),
            std::thread::available_parallelism().map_or(0, |n| n.get())
        ),
        format!("RAM: {} total, {} free", gb(total), gb(free)),
        format!("Drives: {}", drives.join(", ")),
        format!("Home folder: {}", env("USERPROFILE")),
        format!("Desktop: {}", folder("Desktop")),
        format!("Documents: {}", folder("Personal")),
        format!(
            "Downloads: {}",
            folder("{374DE290-123F-4565-9164-39C4925E467B}")
        ),
        format!("Work folder: {}", root.display()),
        format!("Shell for run_shell: {}", shell().display()),
    ]
    .join("\n")
}

fn on_path(exe: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(exe))
        .find(|p| p.is_file())
}

/// PowerShell 7 if it is on PATH, else Windows PowerShell 5.1.
fn shell() -> PathBuf {
    on_path("pwsh.exe").unwrap_or_else(|| PathBuf::from("powershell.exe"))
}

async fn run_shell(command: &str, timeout_s: u64, dir: &Path) -> Result<String, String> {
    // From the environment: the command reaches PowerShell as it is, with no quoting rules in between. Not with
    // -EncodedCommand: it writes errors as XML, and small models could not read them.
    let script = format!(
        "$ProgressPreference='SilentlyContinue'; [Console]::OutputEncoding=[System.Text.Encoding]::UTF8\n{command}\nif (-not $?) {{ exit 1 }}"
    );
    let mut cmd = tokio::process::Command::new(shell());
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        ". ([scriptblock]::Create($env:HEY_COMMAND))",
    ])
    .env("HEY_COMMAND", script)
    .env("NO_COLOR", "1") // no color codes in the errors of PowerShell 7
    .current_dir(dir)
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped())
    .creation_flags(0x0800_0000) // CREATE_NO_WINDOW: no console, so Ctrl+C in hey does not reach it twice
    .kill_on_drop(true);
    let child = cmd
        .spawn()
        .map_err(|e| format!("Error: cannot start PowerShell: {e}"))?;
    // A job that kills PowerShell and everything it started when hey stops waiting (timeout, Ctrl+C).
    let job = crate::win::Job::new();
    if let (Some(j), Some(h)) = (&job, child.raw_handle()) {
        unsafe { j.assign(h as _) };
    }
    let out = match tokio::time::timeout(Duration::from_secs(timeout_s), child.wait_with_output())
        .await
    {
        Ok(r) => r.map_err(|e| format!("Error: {e}"))?,
        Err(_) => {
            return Err(format!(
                "Error: the command did not finish in {timeout_s} s and was stopped. Do not run it again like this: use a smaller folder, or a higher timeout_s."
            ));
        }
    };
    drop(job);
    let mut text = format!(
        "exit code {}\n{}",
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).trim_end()
    );
    let err = String::from_utf8_lossy(&out.stderr);
    if !err.trim().is_empty() {
        text += &format!("\nerrors:\n{}", err.trim_end());
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hey-tools-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        real(&d)
    }

    /// Tools with scripted answers; `asked` records every question.
    fn tools(root: &Path, yes: bool, answers: &str) -> (Tools, Arc<Mutex<Vec<String>>>) {
        let asked = Arc::new(Mutex::new(vec![]));
        let (a, mut it) = (
            asked.clone(),
            answers.chars().collect::<Vec<_>>().into_iter(),
        );
        let ask: Asker = Box::new(move |q: &Ask| {
            a.lock().unwrap().push(q.line());
            match it.next() {
                Some('y') => Answer::Yes,
                Some('a') => Answer::Always,
                _ => Answer::No,
            }
        });
        (
            Tools::new(root.to_path_buf(), yes, BTreeMap::new(), ask),
            asked,
        )
    }

    async fn call(t: &mut Tools, name: &str, args: Value) -> Outcome {
        t.call(name, &args.to_string(), &mut |_| {}).await
    }

    #[test]
    fn the_note_has_the_place_only_when_it_is_set() {
        let with = base_note(true, Some("Karachi, Pakistan"));
        assert!(with.contains("The user is in Karachi, Pakistan."), "{with}");
        assert!(!base_note(true, None).contains("The user is in"));
    }

    #[test]
    fn a_wrong_folder_path_names_the_right_one() {
        let f = vec![("Downloads", r"D:\Real\Downloads".to_string())];
        let hint = |p: &str| folder_hint(Path::new(p), &f);
        assert!(hint(r"C:\Users\Jo\downloads").contains(r"is D:\Real\Downloads."));
        assert!(hint(r"D:\work\Downloads\a.txt").contains(r"D:\Real\Downloads"));
        assert_eq!(hint(r"D:\Real\Downloads\no.txt"), "");
        assert_eq!(hint(r"C:\Users\Jo\Music"), "");
    }

    #[test]
    fn a_moved_folder_is_put_into_the_command() {
        let to = |p: &str| vec![("Downloads", p.to_string())];
        let d = to(r"D:\My\Downloads");
        for (c, want) in [
            (
                r#"dir "$env:USERPROFILE\Downloads" -File"#,
                r#"dir "D:\My\Downloads" -File"#,
            ),
            (
                r"dir $HOME/downloads\a; dir ~\Downloads",
                r"dir D:\My\Downloads\a; dir D:\My\Downloads",
            ),
            (
                r#"dir "%UserProfile%\Downloads\*""#,
                r#"dir "D:\My\Downloads\*""#,
            ),
            (
                r"dir $HOME\Downloads2; dir C:\Users\me\Downloads",
                r"dir $HOME\Downloads2; dir C:\Users\me\Downloads",
            ),
        ] {
            assert_eq!(real_folders(c, &d), want);
        }
        let space = to(r"D:\One Drive\Downloads");
        assert_eq!(
            real_folders(r#"dir "$HOME\Downloads""#, &space),
            r#"dir "D:\One Drive\Downloads""#
        );
        assert_eq!(
            real_folders(r"dir $HOME\Downloads", &space),
            r"dir $HOME\Downloads"
        );
        assert_eq!(real_folders(r"dir é$HOME\x", &[]), r"dir é$HOME\x");
    }

    #[tokio::test]
    async fn shell_errors_are_plain_text() {
        let dir = std::env::temp_dir();
        let t = run_shell("Get-ChildItem C:/no_such_dir", 60, &dir)
            .await
            .unwrap();
        assert!(
            t.starts_with("exit code 1") && t.contains("C:\\no_such_dir"),
            "{t}"
        );
        assert!(!t.contains("CLIXML") && !t.contains('\x1b'), "{t}");
        let t = run_shell("cmd /c exit 3; 'é \"q\"'", 60, &dir)
            .await
            .unwrap();
        assert_eq!(t, "exit code 0\né \"q\"");
    }

    #[tokio::test]
    async fn a_stopped_command_counts_as_failed() {
        let r = run_shell("Start-Sleep 20", 1, &std::env::temp_dir()).await;
        let text = r.unwrap_or_else(|e| e);
        assert!(
            is_failure(&text) && text.contains("smaller folder"),
            "{text}"
        );
    }

    #[test]
    fn failures_are_errors_and_bad_exit_codes() {
        assert!(is_failure("Error: x") && is_failure("exit code 1\nno"));
        assert!(!is_failure("exit code 0\nok") && !is_failure("a.txt"));
    }

    #[test]
    fn the_safety_net_sees_a_model_that_says_it_cannot_search() {
        // The same lines as in the desktop's lib.test.ts. All from Ling Tiny, 2026-12-26.
        for said in [
            "I don't have a current web search tool available, but I can share what I know about Imran Khan.",
            "I don't have a tool to look up general information. However, I can share what I know",
            "I don't have the web search capability to look up recent information about Elon Musk.",
            "I don't have web search capability, so I can't look up current information.",
            "I don't have access to real-time information, but here's what I know about Elon Musk:\n\nElon",
            "I don't have a specific web search tool available, so I can't provide real-time",
            "I don't have real-time internet access, so I can't provide the most current information",
            "I don't have real-time data, but I can tell you based on general knowledge: Elon Musk is",
            "I don't have internet access, so I can't search for the most up-to-date information.",
            "I don't have access to live search, so I can't fetch the latest information about Lahore.",
            "I don't have real-time search access in this chat, so I can't look up current details.",
            "I don't have access to any search tools to provide current information about Lahore.",
            "I don\u{2019}t have a tool that can search the web. However, here is what I know",
            "Sure! I cannot browse the internet, but here is what I know.",
            "As an AI, I am unable to access the web. Still,",
            "I currently have no internet connection, so this is from memory.",
            "I don't have current information about Lahore, but I can share what I know.",
            "I don't have any specific information about Elon Musk in my training data.",
            "I don't have any information about Imran Khan. Could you please clarify",
            "I don't have a specific tool for general knowledge, so I'll share what I know",
            "I don't have the latest information on Imran Khan, so I'll share what I know",
        ] {
            assert_eq!(web_denied(said, false), Some(true), "{said}");
        }
        for fine in [
            "I'm an assistant, so I don't have personal opinions, but I can tell you about Imran Khan.",
            "I don't have access to your files, so please paste the text here.",
            "Imran Khan is a Pakistani politician and former cricketer. He was",
            "The capital of France is **Paris**. It is on the Seine.",
            "I'll write a short poem about rain.\n\nThe raindrops",
            "The sky is blue due to a phenomenon called Rayleigh scattering.",
            "Hi don't worry, the web is fine. Here is the answer you asked for.",
            "I don't have enough information to solve this. Please give the mass of the block.",
            "I don't have any information about you, because each chat starts new.",
            "I can't share information about how to do that, because it is dangerous.",
            "I don't currently have an opinion about this, but here are both sides.",
        ] {
            assert_eq!(web_denied(fine, false), Some(false), "{fine}");
        }
        // Too early: the sentence is not complete. At the end of the answer it counts.
        assert_eq!(web_denied("I don't have web", false), None);
        assert_eq!(web_denied("I don't have web", true), Some(true));
        assert_eq!(web_denied("I don't have web search", false), Some(true)); // sure before the sentence ends
        assert_eq!(web_denied("I don't know where they live", false), None);
        assert_eq!(
            web_denied("I don't know where they lived before", true),
            Some(false)
        );
        assert_eq!(web_denied("Hello! How can I", false), None);
        assert_eq!(web_denied("Hello!", true), Some(false));
        assert_eq!(web_denied("", true), Some(false));
        assert_eq!(web_denied(&"word ".repeat(50), false), Some(false));

        assert_eq!(
            net_query("", " tell me about\n imran khan "),
            Some("tell me about imran khan".into())
        );
        assert_eq!(
            net_query("tell me about imran khan", "and his wife?"),
            Some("tell me about imran khan and his wife?".into())
        );
        // Short, but a new topic.
        assert_eq!(
            net_query(
                "who are you, what can you do",
                "tell me about imran khan in detail"
            ),
            Some("tell me about imran khan in detail".into())
        );
        for said in [
            "I don't have detailed personal information on individuals like Imran Khan. However, he is a prominent political figure.\n\nWould you like me to search for recent news or updates about him?",
            "I am not sure. Shall I look it up online?",
            "I know little about it. If you\u{2019}d like, I can search the web for it.",
        ] {
            assert!(offers_search(said), "{said}");
        }
        for fine in [
            "Hi! Would you like me to search for something?",
            "Do you want me to search your files for it?",
            "I can look up recent events and new versions. Is there something you'd like to know?",
            "Would you like me to explain it in more detail?",
        ] {
            assert!(!offers_search(fine), "{fine}");
        }
        assert!(!offers_search(&format!(
            "{} Would you like me to search for more?",
            "A full answer. ".repeat(40)
        )));
        let long = "x".repeat(170);
        assert_eq!(net_query(&long, "and now?"), Some("and now?".into()));
        assert_eq!(
            net_query(
                "who is elon musk?",
                "tell me about the history of the city of lahore"
            ),
            Some("tell me about the history of the city of lahore".into())
        );
        assert_eq!(net_query("a", ""), None);
        assert_eq!(net_query("a", &"x".repeat(301)), None);
        assert_eq!(net_query("", &"x".repeat(300)).unwrap().len(), 200);
    }

    #[test]
    fn schemas_cover_every_tool_name() {
        let names: Vec<String> = schemas()
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["function"]["name"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(names, hey_core::settings::TOOL_NAMES);
    }

    #[test]
    fn paths_resolve_and_stay_inside() {
        let root = tmp("paths");
        std::fs::create_dir_all(root.join("a")).unwrap();
        assert!(inside(&root, &resolve(&root, "a\\new.txt")));
        assert!(inside(
            &root,
            &resolve(&root, &root.join("A").display().to_string().to_uppercase())
        ));
        assert!(!inside(&root, &resolve(&root, "a\\..\\..\\x.txt")));
        assert!(!inside(&root, &resolve(&root, "C:\\Windows")));
        // A sibling with the same start is not inside ("root2" vs "root").
        assert!(!inside(
            &root,
            &PathBuf::from(format!("{}2\\x", root.display()))
        ));
        assert_eq!(
            strip_verbatim(Path::new(r"\\?\C:\x")),
            PathBuf::from(r"C:\x")
        );
    }

    #[test]
    fn glob_and_cap() {
        assert!(glob("*.PDF", "report.pdf") && glob("rep?rt*", "Report-1.txt") && glob("*", "x"));
        assert!(!glob("*.pdf", "report.pdf.txt") && !glob("a?c", "ac"));
        let big = "é".repeat(20_000);
        let c = cap(big.clone());
        assert!(c.len() < big.len() && c.contains("bytes cut"));
        assert_eq!(
            date(SystemTime::UNIX_EPOCH + Duration::from_secs(1_797_934_098)),
            "2026-12-22 10:08 UTC"
        );
    }

    #[test]
    fn bad_arguments_are_named() {
        let s = SPECS.iter().find(|s| s.name == "find_files").unwrap();
        assert!(validate(s, &mut json!({"pattern": "*", "path": ".", "limit": "5"})).is_ok()); // "5" is accepted as 5
        assert!(
            validate(
                s,
                &mut json!({"pattern": "*", "path": ".", "sort_by": "size (biggest first)"})
            )
            .unwrap_err()
            .contains("one of name, size, modified")
        );
        assert_eq!(
            schemas()[5]["function"]["parameters"]["properties"]["sort_by"]["enum"],
            json!(["name", "size", "modified"])
        );
        assert!(
            validate(s, &mut json!({"limit": 5}))
                .unwrap_err()
                .contains("'pattern' is required")
        );
        assert!(
            validate(s, &mut json!({"pattern": 7}))
                .unwrap_err()
                .contains("must be a string")
        );
        assert!(
            validate(s, &mut json!({"pattern": "*", "dir": "x"}))
                .unwrap_err()
                .contains("unknown argument 'dir'")
        );
        assert!(validate(s, &mut json!([1])).is_err());
    }

    #[tokio::test]
    async fn read_tools_run_without_a_question_inside_the_root() {
        let root = tmp("read");
        std::fs::write(root.join("big.bin"), vec![1u8; 3000]).unwrap();
        std::fs::write(root.join("small.txt"), "one\ntwo\nthree TARGET\n").unwrap();
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub").join("mid.txt"), "x".repeat(1000)).unwrap();
        let (mut t, asked) = tools(&root, false, "");
        let r = call(
            &mut t,
            "find_files",
            json!({"pattern": "*", "path": ".", "sort_by": "size", "limit": 2}),
        )
        .await
        .text;
        let lines: Vec<&str> = r.lines().collect();
        assert!(lines[0].starts_with("3 files match"), "{r}");
        assert!(
            lines[1].contains("big.bin")
                && lines[2].contains("mid.txt")
                && r.contains("1 more not shown"),
            "{r}"
        );
        assert!(
            call(&mut t, "list_dir", json!({"path": "."}))
                .await
                .text
                .contains("dir   sub\\")
        );
        assert_eq!(
            call(
                &mut t,
                "read_file",
                json!({"path": "small.txt", "offset": 2, "limit": 1})
            )
            .await
            .text,
            "two"
        );
        assert!(
            call(
                &mut t,
                "search_text",
                json!({"text": "target", "path": "."})
            )
            .await
            .text
            .contains("small.txt:3: three TARGET")
        );
        let info = call(&mut t, "get_system_info", json!({})).await.text;
        assert!(
            info.contains("Downloads: ")
                && info.contains("RAM: ")
                && !info.contains("Downloads: unknown"),
            "{info}"
        );
        assert!(asked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn simple_changes_run_free_with_a_backup_and_dangers_ask() {
        let root = tmp("act");
        let f = root.join("hey-test-backup.txt");
        let (mut t, asked) = tools(&root, false, "nny");
        // Write, overwrite, edit, make folder and move: no question inside the work folder.
        let r = call(
            &mut t,
            "write_file",
            json!({"path": "hey-test-backup.txt", "content": "hello world"}),
        )
        .await
        .text;
        assert!(r.starts_with("Wrote") && !r.contains("Recycle Bin"), "{r}");
        let r = call(
            &mut t,
            "edit_file",
            json!({"path": "hey-test-backup.txt", "old_text": "world", "new_text": "there"}),
        )
        .await
        .text;
        assert!(
            r.starts_with("Edited") && r.contains("old version is in the Recycle Bin"),
            "{r}"
        );
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "hello there");
        let r = call(
            &mut t,
            "write_file",
            json!({"path": "hey-test-backup.txt", "content": "new"}),
        )
        .await
        .text;
        assert!(r.contains("old version is in the Recycle Bin"), "{r}");
        call(&mut t, "make_dir", json!({"path": "d1"})).await;
        let r = call(
            &mut t,
            "move_path",
            json!({"from": "hey-test-backup.txt", "to": "d1\\b.txt"}),
        )
        .await
        .text;
        assert!(
            r.starts_with("Moved") && root.join("d1").join("b.txt").exists(),
            "{r}"
        );
        assert!(
            asked.lock().unwrap().is_empty(),
            "no question for simple changes"
        );
        // move never overwrites.
        call(&mut t, "make_dir", json!({"path": "d2"})).await;
        assert!(
            call(
                &mut t,
                "move_path",
                json!({"from": "d1\\b.txt", "to": "d2"})
            )
            .await
            .text
            .contains("already exists")
        );
        // delete asks and shows every path; "n" keeps the files.
        std::fs::write(root.join("x1.txt"), "1").unwrap();
        let r = call(
            &mut t,
            "delete_path",
            json!({"paths": ["x1.txt", "d1\\b.txt"]}),
        )
        .await
        .text;
        assert!(r.contains("said no") && root.join("x1.txt").exists());
        let q = asked.lock().unwrap()[0].clone();
        assert!(
            q.contains("x1.txt") && q.contains("b.txt") && q.contains("Recycle Bin"),
            "{q}"
        );
        // One plain string is taken as a list of one.
        let r = call(&mut t, "delete_path", json!({"paths": "x1.txt"}))
            .await
            .text;
        assert!(r.contains("said no"), "{r}");
        // The work folder itself is never deleted (y = approved, still refused).
        let r = call(&mut t, "delete_path", json!({"paths": ["."]}))
            .await
            .text;
        assert!(r.contains("does not delete"), "{r}");
        // tool_trust ask makes a simple change ask again.
        let trust: BTreeMap<String, String> =
            [("write_file".to_string(), "ask".to_string())].into();
        let mut t = Tools::new(root.clone(), true, trust, Box::new(|_| Answer::No));
        assert!(
            call(
                &mut t,
                "write_file",
                json!({"path": "y.txt", "content": "y"})
            )
            .await
            .text
            .contains("said no")
        );
    }

    #[tokio::test]
    async fn without_internet_the_web_tools_are_left_out() {
        let root = tmp("noweb");
        let (mut t, _) = tools(&root, true, "");
        t.no_web = true;
        let list = t.schemas();
        let names: Vec<&str> = (list.as_array().unwrap().iter())
            .map(|s| s["function"]["name"].as_str().unwrap())
            .collect();
        assert_eq!(names.len(), SPECS.len() - WEB_TOOLS.len());
        assert!(!names.iter().any(|n| WEB_TOOLS.contains(n)));
        assert!(t.system_note().contains("no internet"));
        let o = call(&mut t, "web_search", json!({"query": "x"})).await;
        assert!(o.bad_args, "{}", o.text);
        t.no_web = false;
        assert_eq!(t.schemas().as_array().unwrap().len(), SPECS.len());
        assert!(t.system_note().contains("PC and the web"));
    }

    #[tokio::test]
    async fn web_only_mode_offers_and_runs_only_the_web_tools() {
        let names = |v: Value| {
            v.as_array()
                .unwrap()
                .iter()
                .map(|s| s["function"]["name"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(schemas_for(true)), WEB_TOOLS);
        assert_eq!(names(schemas_for(false)).len(), SPECS.len());
        let root = tmp("webonly");
        let (mut t, asked) = tools(&root, true, "");
        t.web_only = true;
        let o = call(&mut t, "list_dir", json!({"path": "."})).await;
        assert!(
            o.bad_args
                && o.text
                    .contains("there is no tool 'list_dir'. Tools: web_search, web_fetch"),
            "{}",
            o.text
        );
        assert!(t.system_note().contains("web_search") && !t.system_note().contains("Folders"));
        assert!(asked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn ripgrep_and_builtin_search_find_the_same_lines() {
        let root = tmp("rg");
        std::fs::create_dir_all(root.join(".hidden")).unwrap();
        std::fs::write(root.join(".gitignore"), "*.log\n").unwrap();
        std::fs::write(root.join("a.txt"), "one Apple\ntwo\napple pie\n").unwrap();
        std::fs::write(root.join("b.log"), "apple log\n").unwrap();
        std::fs::write(root.join(".hidden").join("c.txt"), "APPLE hidden\n").unwrap();
        std::fs::write(root.join("d.bin"), b"apple\0\x01binary").unwrap();
        let built = search_builtin(&root, "apple", "*").unwrap();
        assert_eq!(built.lines().count(), 4, "{built}");
        let Some(rg) = on_path("rg.exe") else {
            eprintln!("rg.exe not on PATH: only the built-in search was tested");
            return;
        };
        let mut a: Vec<&str> = built.lines().collect();
        a.sort();
        assert_eq!(
            search_rg(&rg, &root, "apple", "*").await.unwrap(),
            a.join("\n")
        );
        assert_eq!(
            search_rg(&rg, &root, "apple", "*.TXT")
                .await
                .unwrap()
                .lines()
                .count(),
            3
        );
        assert!(
            search_rg(&rg, &root, "pear", "*")
                .await
                .unwrap()
                .starts_with("No lines")
        );
    }

    #[tokio::test]
    async fn protected_folders_and_blocked_commands_are_refused() {
        let root = tmp("guard");
        let (mut t, asked) = tools(&root, true, "yyyyyy");
        let win = std::env::var("SystemRoot").unwrap();
        for (tool, args) in [
            (
                "write_file",
                json!({"path": format!("{win}\\hey.txt"), "content": "x"}),
            ),
            ("delete_path", json!({"paths": ["C:\\"]})),
            (
                "delete_path",
                json!({"paths": [std::env::var("USERPROFILE").unwrap()]}),
            ),
            ("make_dir", json!({"path": "C:\\Program Files\\Hey-test"})),
        ] {
            let r = call(&mut t, tool, args).await.text;
            assert!(r.starts_with("Refused: Hey never changes"), "{tool}: {r}");
        }
        for cmd in [
            "Format-Volume -DriveLetter D",
            "format d:",
            "Remove-Item -Recurse -Force C:\\",
            "rm -r ~",
            "rd /s /q \"%USERPROFILE%\"",
            "Stop-Computer",
        ] {
            let r = call(&mut t, "run_shell", json!({"command": cmd}))
                .await
                .text;
            assert!(r.starts_with("Refused: Hey does not run"), "{cmd}: {r}");
        }
        assert!(
            asked.lock().unwrap().is_empty(),
            "refused before any question"
        );
        // Normal commands and deletes inside a folder are not blocked.
        assert!(blocked("Remove-Item -Recurse .\\build").is_none());
        assert!(blocked("Get-ChildItem | Sort-Object Length").is_none());
        assert!(blocked("Write-Output 'format is fine'").is_none());
        // Files inside home/Downloads are fine; only the folder itself is protected.
        assert!(!protected(&root.join("a.txt")));
        assert!(!protected(
            &PathBuf::from(std::env::var("USERPROFILE").unwrap()).join("a.txt")
        ));
    }

    #[tokio::test]
    async fn outside_the_root_always_asks_even_with_yes() {
        let root = tmp("root");
        let other = tmp("other");
        let target = other.join("x.txt");
        let (mut t, asked) = tools(&root, true, "n");
        let r = call(
            &mut t,
            "write_file",
            json!({"path": target.display().to_string(), "content": "x"}),
        )
        .await
        .text;
        assert!(r.contains("The user said no") && !target.exists(), "{r}");
        assert!(asked.lock().unwrap()[0].contains("outside the work folder"));
        // move_path checks both paths: the target outside the root asks too.
        std::fs::write(root.join("in.txt"), "x").unwrap();
        let (mut t, asked) = tools(&root, true, "n");
        call(
            &mut t,
            "move_path",
            json!({"from": "in.txt", "to": target.display().to_string()}),
        )
        .await;
        assert!(root.join("in.txt").exists() && asked.lock().unwrap().len() == 1);
        // Reads outside: "a" allows that folder for the session.
        std::fs::write(other.join("r.txt"), "secret").unwrap();
        let (mut t, asked) = tools(&root, false, "a");
        assert_eq!(
            call(
                &mut t,
                "read_file",
                json!({"path": other.join("r.txt").display().to_string()})
            )
            .await
            .text,
            "secret"
        );
        assert!(
            call(
                &mut t,
                "list_dir",
                json!({"path": other.display().to_string()})
            )
            .await
            .text
            .contains("r.txt")
        );
        assert_eq!(asked.lock().unwrap().len(), 1);
        // ".." cannot leave the root without a question.
        let (mut t, asked) = tools(&root, false, "n");
        assert!(
            call(&mut t, "read_file", json!({"path": "..\\x.txt"}))
                .await
                .text
                .contains("said no")
        );
        assert_eq!(asked.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn shell_shows_the_command_and_does_not_run_on_no() {
        let root = tmp("shell");
        let (mut t, asked) = tools(&root, false, "ny");
        let cmd = "Set-Content -Path made.txt -Value 'ran'; 'done ü'";
        let r = call(&mut t, "run_shell", json!({"command": cmd}))
            .await
            .text;
        assert!(r.contains("said no") && !root.join("made.txt").exists());
        assert!(
            asked.lock().unwrap()[0].contains(cmd),
            "the exact command is shown"
        );
        let r = call(&mut t, "run_shell", json!({"command": cmd}))
            .await
            .text;
        assert!(
            r.starts_with("exit code 0") && r.contains("done ü") && root.join("made.txt").exists(),
            "{r}"
        );
        let (mut t, _) = tools(&root, true, "");
        let r = call(
            &mut t,
            "run_shell",
            json!({"command": "Start-Sleep 30", "timeout_s": 1}),
        )
        .await
        .text;
        assert!(r.contains("did not finish in 1 s"), "{r}");
        // The limit for every tool is below the time the model asked for: Hey stops the tool and says so.
        t.limit = Duration::from_millis(1500);
        let at = std::time::Instant::now();
        let r = call(
            &mut t,
            "run_shell",
            json!({"command": "Start-Sleep 30", "timeout_s": 9999}),
        )
        .await
        .text;
        assert!(
            r.contains("run_shell did not finish in 1.5 s and Hey stopped it"),
            "{r}"
        );
        assert!(at.elapsed() < Duration::from_secs(10));
        // A file search ends at the limit too, and the model is told.
        t.limit = Duration::ZERO;
        let r = call(&mut t, "find_files", json!({"path": ".", "pattern": "*"})).await;
        assert!(
            r.text
                .contains("find_files did not finish in 0 ms and Hey stopped it"),
            "{}",
            r.text
        );
        t.limit = LIMIT;
        let r = call(&mut t, "find_files", json!({"path": ".", "pattern": "*"})).await;
        assert!(
            r.text.contains("made.txt") && r.took < Duration::from_secs(5),
            "{}",
            r.text
        );
        assert_eq!(took(Duration::from_millis(850)), "850 ms");
        assert_eq!(took(LIMIT), "5 min 0 s");
        assert_eq!(took(Duration::from_secs(125)), "2 min 5 s");
    }

    #[tokio::test]
    async fn trust_settings_and_unknown_tools() {
        let root = tmp("trust");
        let trust: BTreeMap<String, String> = [
            ("make_dir".to_string(), "allow".to_string()),
            ("list_dir".to_string(), "deny".to_string()),
        ]
        .into();
        let mut t = Tools::new(root.clone(), false, trust, Box::new(|_| Answer::No));
        assert!(
            call(&mut t, "make_dir", json!({"path": "ok"}))
                .await
                .text
                .starts_with("Made folder")
        );
        assert!(
            call(&mut t, "list_dir", json!({"path": "."}))
                .await
                .text
                .contains("turned off")
        );
        let o = call(&mut t, "format_disk", json!({})).await;
        assert!(o.bad_args && o.text.contains("there is no tool"));
        let o = t.call("read_file", "{not json", &mut |_| {}).await;
        assert!(o.bad_args && o.text.contains("not valid JSON"));
    }

    #[tokio::test]
    async fn a_search_result_that_does_not_open_is_replaced_by_the_next() {
        use axum::{Router, http::StatusCode, routing::get};
        let app = Router::new()
            .route("/no", get(|| async { StatusCode::FORBIDDEN }))
            .route("/two", get(|| async { "text two" }))
            .route("/three", get(|| async { "text three" }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let mut t = Tools::new(
            std::env::temp_dir(),
            false,
            Default::default(),
            Box::new(|_| Answer::No),
        );
        t.web.allow = |_| true;
        // A pasted link: only the error.
        let r = t.open_page(&format!("{a}/no"), "").await.unwrap_err();
        assert!(r.contains("HTTP 403"), "{r}");
        t.opened.clear();
        t.results = ["no", "two", "three"].map(|p| format!("{a}/{p}")).to_vec();
        let r = t.open_page(&format!("{a}/no/"), "").await.unwrap();
        assert!(r.contains("did not open") && r.ends_with("text two"), "{r}");
        // The model asked for both at once: not the same text again.
        let r = t.open_page(&format!("{a}/two"), "").await.unwrap();
        assert!(
            r.contains("already above") && r.ends_with("text three"),
            "{r}"
        );
        // Later, with other words, the page itself opens.
        let r = t.open_page(&format!("{a}/two"), "other").await.unwrap();
        assert!(r.starts_with(&a) && r.ends_with("text two"), "{r}");
    }
}

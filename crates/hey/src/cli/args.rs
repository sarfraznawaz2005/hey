//! Command line rules (PLAN 4.1, 4.2). Options come first; the first other word starts the prompt.
//! Commands are recognized from the first word only. Pure code: no I/O.
use serde_json::{Map, Value};

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Opts {
    pub model: Option<String>,
    pub system: Option<String>,
    pub think: Option<bool>,
    pub effort: Option<String>,
    /// Sampler values, already range-checked, with their API names (temperature, top_p, ...).
    pub params: Map<String, Value>,
    pub max_tokens: Option<u64>,
    pub ctx: Option<u32>,
    pub files: Vec<String>,
    pub continue_last: bool,
    pub chat: Option<String>,
    pub tools: Option<bool>,
    /// Read long files completely, not only the parts that fit the question.
    pub full: bool,
    /// Run the model on the processor, also when a graphics card is in use.
    pub no_gpu: bool,
    pub yes: bool,
    pub json: bool,
    pub no_stream: bool,
    pub quiet: bool,
    pub show_thinking: bool,
    pub verbose: bool,
    pub prompt: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    Prompt(Opts),
    /// `auto` = started by the CLI; exits when idle (PLAN 3).
    Serve {
        auto: bool,
    },
    Status,
    Stop,
    Unload,
    Models,
    ConfigGet(String),
    ConfigSet(String, String),
    ConfigList,
    /// Before deleting Hey. true = delete chats and settings too, without a question.
    Cleanup(bool),
    Pull(Vec<String>),
    Chats(Vec<String>),
    Image(Vec<String>),
    Help,
    Version,
}

/// Wrong usage. The CLI prints it and exits with code 2.
#[derive(Debug, PartialEq)]
pub struct Usage(pub String);

pub const AUTO_SERVE_FLAG: &str = "--engine-auto";

fn command(words: &[String]) -> Option<Cmd> {
    let w: Vec<&str> = words.iter().map(String::as_str).collect();
    let is_key = |k: &str| {
        !k.is_empty()
            && k.chars()
                .all(|c| c.is_ascii_lowercase() || c == '_' || c == '.')
    };
    let is_id = |k: &str| {
        !k.is_empty()
            && k.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    };
    Some(match w.as_slice() {
        ["serve"] => Cmd::Serve { auto: false },
        ["serve", AUTO_SERVE_FLAG] => Cmd::Serve { auto: true },
        ["status"] => Cmd::Status,
        ["stop"] => Cmd::Stop,
        ["unload"] => Cmd::Unload,
        ["cleanup"] => Cmd::Cleanup(false),
        ["cleanup", "--delete-data"] => Cmd::Cleanup(true),
        ["models"] => Cmd::Models,
        ["config"] | ["config", "list"] => Cmd::ConfigList,
        ["config", "get", k] if is_key(k) => Cmd::ConfigGet(k.to_string()),
        ["config", "set", k, rest @ ..] if is_key(k) && !rest.is_empty() => {
            Cmd::ConfigSet(k.to_string(), rest.join(" "))
        }
        ["pull", src, rest @ ..]
            if rest.len() <= 1 && (src.contains('/') || src.starts_with("http")) =>
        {
            Cmd::Pull(words[1..].to_vec())
        }
        ["chats", "list"] => Cmd::Chats(words[1..].to_vec()),
        ["chats", "show" | "delete", id] if is_id(id) => Cmd::Chats(words[1..].to_vec()),
        ["chats", "export", id] | ["chats", "export", id, "--md"] if is_id(id) => {
            Cmd::Chats(words[1..].to_vec())
        }
        ["image", _, ..] => Cmd::Image(words[1..].to_vec()),
        _ => return None,
    })
}

fn num(name: &str, v: &str, min: f64, max: f64) -> Result<f64, Usage> {
    let x: f64 = v
        .parse()
        .map_err(|_| Usage(format!("{name} must be a number, got '{v}'.")))?;
    if !(min..=max).contains(&x) {
        return Err(Usage(format!("{name} must be {min}-{max}, got {v}.")));
    }
    Ok(x)
}

fn int(name: &str, v: &str, min: i64, max: i64) -> Result<i64, Usage> {
    let x: i64 = v
        .parse()
        .map_err(|_| Usage(format!("{name} must be a whole number, got '{v}'.")))?;
    if !(min..=max).contains(&x) {
        return Err(Usage(format!("{name} must be {min}-{max}, got {v}.")));
    }
    Ok(x)
}

pub fn parse(args: &[String]) -> Result<Cmd, Usage> {
    if let Some(first) = args.first() {
        if let Some(c) = first.strip_prefix(':') {
            let mut words = vec![c.to_string()];
            words.extend_from_slice(&args[1..]);
            return command(&words).ok_or_else(|| {
                Usage(format!(
                    "'{c}' is not a command, or its words are wrong. See hey --help."
                ))
            });
        }
        if let Some(c) = command(args) {
            return Ok(c);
        }
    }
    let mut o = Opts::default();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if !a.starts_with('-') || a == "-" {
            break;
        }
        i += 1;
        if a == "--" || a == "-p" {
            break;
        }
        let (name, inline) = match a.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (a, None),
        };
        let value = |i: &mut usize| -> Result<String, Usage> {
            if let Some(v) = inline.clone() {
                return Ok(v);
            }
            let v = args
                .get(*i)
                .cloned()
                .ok_or_else(|| Usage(format!("{name} needs a value.")))?;
            *i += 1;
            Ok(v)
        };
        let mut set = |key: &str, v: Value| {
            o.params.insert(key.into(), v);
        };
        match name {
            "-h" | "--help" => return Ok(Cmd::Help),
            "--version" => return Ok(Cmd::Version),
            "-m" | "--model" => o.model = Some(value(&mut i)?),
            "-s" | "--system" => o.system = Some(value(&mut i)?),
            "--think" => o.think = Some(true),
            "--no-think" => o.think = Some(false),
            "--effort" => {
                let v = value(&mut i)?;
                if !["low", "medium", "high"].contains(&v.as_str()) {
                    return Err(Usage(format!(
                        "--effort must be low, medium or high, got '{v}'."
                    )));
                }
                o.effort = Some(v);
            }
            "-t" | "--temperature" => set(
                "temperature",
                num("temperature", &value(&mut i)?, 0.0, 2.0)?.into(),
            ),
            "--top-p" => set("top_p", num("top-p", &value(&mut i)?, 0.0, 1.0)?.into()),
            "--top-k" => set("top_k", int("top-k", &value(&mut i)?, 0, 200)?.into()),
            "--min-p" => set("min_p", num("min-p", &value(&mut i)?, 0.0, 1.0)?.into()),
            "--repeat-penalty" => set(
                "repeat_penalty",
                num("repeat-penalty", &value(&mut i)?, 1.0, 2.0)?.into(),
            ),
            "--presence-penalty" => set(
                "presence_penalty",
                num("presence-penalty", &value(&mut i)?, -2.0, 2.0)?.into(),
            ),
            "--frequency-penalty" => set(
                "frequency_penalty",
                num("frequency-penalty", &value(&mut i)?, -2.0, 2.0)?.into(),
            ),
            "--seed" => set(
                "seed",
                int("seed", &value(&mut i)?, i64::MIN, i64::MAX)?.into(),
            ),
            "-n" | "--max-tokens" => {
                o.max_tokens = Some(int("max-tokens", &value(&mut i)?, 1, 1_000_000)? as u64)
            }
            "-c" | "--ctx" => o.ctx = Some(int("ctx", &value(&mut i)?, 512, 1_048_576)? as u32),
            "-f" | "--file" => o.files.push(value(&mut i)?),
            "-C" | "--continue" => o.continue_last = true,
            "--chat" => o.chat = Some(value(&mut i)?),
            "--full" => o.full = true,
            "--no-gpu" => o.no_gpu = true,
            "-x" | "--tools" => o.tools = Some(true),
            "--no-tools" => o.tools = Some(false),
            "-y" | "--yes" => o.yes = true,
            "--json" => o.json = true,
            "--no-stream" => o.no_stream = true,
            "-q" | "--quiet" => o.quiet = true,
            "--show-thinking" => o.show_thinking = true,
            "-v" | "--verbose" => o.verbose = true,
            _ => {
                return Err(Usage(format!(
                    "Unknown option '{name}'. To ask about it, type: hey -- {a} ..."
                )));
            }
        }
    }
    o.prompt = args[i..].join(" ");
    Ok(Cmd::Prompt(o))
}

pub const HELP: &str = r#"hey - ask a local AI model from the terminal

USAGE
  hey [options] <your question, no quotes needed>
  type notes.txt | hey summarize this       piped text is added above the question
  hey                                        chat in the terminal (REPL); /help lists its commands

COMMANDS (only when the command is the whole line, or with its exact words)
  hey models                      list models (size, MoE, loaded, features)
  hey status                      engine, loaded model, RAM
  hey serve                       run the engine in this window (Ctrl+C stops it)
  hey stop                        stop the engine
  hey unload                      unload the model from RAM
  hey cleanup                     before you delete Hey: stop it, remove it from PATH and from
                                  login; asks before it deletes chats and settings
  hey config                      list settings
  hey config get <key>            show one setting
  hey config set <key> <value>    change one setting (tool trust: tool_trust.run_shell allow|ask|deny)
  hey pull <owner/repo> [file]    list or download GGUF files (Ctrl+C pauses, run again to continue)
  hey image [options] <prompt>    make a picture, saved in this folder (-o file.png,
                                  --size 512x768, --steps n, --seed n, -n count)
  hey chats list                  your CLI chats (newest first)
  hey chats show <id>             print one chat
  hey chats export <id> [--md]    the chat as Hey JSON, or as markdown with --md
  hey chats delete <id>           delete a chat (asks first)
  hey -p <text>                   always a question, even if it looks like a command
  hey :<command> ...              always a command (example: hey :models)
  "hey models are cool" is a question; "hey models" is the command.

OPTIONS (put them before the question)
  -m, --model <name>        model id, name, or a unique start of it (nemotron)
  -s, --system <text>       system prompt
  --think / --no-think      thinking on or off (warning if the model has none)
  --effort low|medium|high  how long the model thinks (medium; low = 256 tokens,
                            512 for models from 5B on, medium = 1,024, high = no limit)
  -t, --temperature 0-2     --top-p 0-1     --top-k 0-200     --min-p 0-1
  --repeat-penalty 1-2      --presence-penalty -2-2           --frequency-penalty -2-2
  --seed <n>                -n, --max-tokens <n>
  -c, --ctx <n>             context size; larger than loaded = reload; capped at the model max
  -f, --file <path>         attach a file (repeat for more): text, code, csv, json, pdf, docx;
                            images (png, jpg, webp) for vision models
  --no-gpu                  run this model on the processor, also when a graphics card is in use
  --full                    read long files completely. Without it, and without a graphics
                            card, the model gets only the parts that fit the question,
                            because reading is slow. -q and --json always read all
  -C, --continue            continue your last CLI chat     --chat <id>  continue that chat
  -x, --tools               let the model use tools on this PC: run PowerShell, read, write,
                            edit, find, move and delete files (to the Recycle Bin), search
                            and read the web. Off by default (setting cli_tools). Inside the
                            current folder, reading and changes run without a question (an
                            overwritten or edited file goes to the Recycle Bin first).
                            PowerShell commands and deletes show what they do and ask
                            Run? [y/N/a]. Paths outside the current folder always ask.
  --no-tools                all tools off for this run, also web search. Without -x the
                            model can still search and read the web (setting web_tools,
                            on by default; hey config set web_tools false turns it off)
  -y, --yes                 DANGEROUS: run PowerShell commands and deletes without asking
                            (inside the current folder only). The model can make mistakes.
                            Use it only in a folder you can lose.
  --json                    print {text, reasoning, usage, timings}
  --no-stream               print the answer at the end
  -q, --quiet               answer only, no stats
  --show-thinking           print the thinking (dim, on stderr)
  -v, --verbose             more details on stderr
  --                        end of options: hey -- --what is this
  -h, --help                --version

OUTPUT
  The answer goes to stdout. Status, thinking and stats go to stderr,
  so "hey why is the sky blue > out.txt" saves only the answer.
  Exit codes: 0 ok, 1 error, 2 bad usage, 3 model not found, 4 engine could not start, 130 Ctrl+C.

SHELL LIMITS (rules of cmd and PowerShell, not of hey)
  & | > < are special characters. Put the question in quotes:  hey "is 2 > 1"
  or put it in a file and pipe it:  type question.txt | hey
  With a typed question, piped text must start within 2 s (else hey asks without it).
  PowerShell: an apostrophe starts a string. hey what's up  breaks; type  hey "what's up"
  PowerShell passes ? and * as they are.
  cmd: %WORD% is replaced by the variable value (hey what is %PATH% shows your PATH).
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Result<Cmd, Usage> {
        parse(&s.split_whitespace().map(String::from).collect::<Vec<_>>())
    }
    fn prompt(s: &str) -> Opts {
        match p(s).unwrap() {
            Cmd::Prompt(o) => o,
            c => panic!("expected prompt for '{s}', got {c:?}"),
        }
    }

    #[test]
    fn prompt_words_are_joined() {
        assert_eq!(prompt("how does rain form").prompt, "how does rain form");
    }

    #[test]
    fn single_word_commands_only_alone() {
        assert_eq!(p("models").unwrap(), Cmd::Models);
        assert_eq!(p("status").unwrap(), Cmd::Status);
        assert_eq!(p("stop").unwrap(), Cmd::Stop);
        assert_eq!(p("unload").unwrap(), Cmd::Unload);
        assert_eq!(p("cleanup").unwrap(), Cmd::Cleanup(false));
        assert_eq!(p("cleanup --delete-data").unwrap(), Cmd::Cleanup(true));
        assert_eq!(prompt("cleanup my desk").prompt, "cleanup my desk");
        assert_eq!(p("serve").unwrap(), Cmd::Serve { auto: false });
        assert_eq!(prompt("models are cool").prompt, "models are cool");
        assert_eq!(prompt("stop the war").prompt, "stop the war");
    }

    #[test]
    fn grammar_commands() {
        assert_eq!(p("pull x/y").unwrap(), Cmd::Pull(vec!["x/y".into()]));
        assert_eq!(
            p("pull org/repo file.gguf").unwrap(),
            Cmd::Pull(vec!["org/repo".into(), "file.gguf".into()])
        );
        assert_eq!(prompt("pull x").prompt, "pull x", "no repo slash: a prompt");
        assert_eq!(
            prompt("pull the door open now").prompt,
            "pull the door open now"
        );
        assert_eq!(
            p("config get api_port").unwrap(),
            Cmd::ConfigGet("api_port".into())
        );
        assert_eq!(
            p("config set api_port 5000").unwrap(),
            Cmd::ConfigSet("api_port".into(), "5000".into())
        );
        assert_eq!(p("config").unwrap(), Cmd::ConfigList);
        assert_eq!(
            prompt("config files in linux are where").prompt,
            "config files in linux are where"
        );
        assert!(matches!(p("chats list").unwrap(), Cmd::Chats(_)));
        assert!(matches!(p("chats delete 12").unwrap(), Cmd::Chats(_)));
        assert_eq!(
            prompt("chats delete all of them").prompt,
            "chats delete all of them"
        );
        assert!(matches!(p("chats export 12 --md").unwrap(), Cmd::Chats(_)));
        assert_eq!(prompt("chats are fun").prompt, "chats are fun");
        assert!(matches!(p("image a red cat").unwrap(), Cmd::Image(_)));
        // `image` + any words is the image command (its grammar is "[options] <prompt>");
        // alone it is a prompt, and -p forces a prompt.
        assert!(matches!(p("image are nice").unwrap(), Cmd::Image(_)));
        assert_eq!(prompt("image").prompt, "image");
        assert_eq!(prompt("-p image are nice").prompt, "image are nice");
    }

    #[test]
    fn double_dash_and_force_flags() {
        assert_eq!(prompt("-- --what is this").prompt, "--what is this");
        assert_eq!(prompt("-p models").prompt, "models");
        assert_eq!(
            prompt("-m granite -p stop").model.as_deref(),
            Some("granite")
        );
        assert_eq!(p(":models").unwrap(), Cmd::Models);
        assert_eq!(
            p(":pull org/repo").unwrap(),
            Cmd::Pull(vec!["org/repo".into()])
        );
        assert!(p(":pull").is_err());
        assert!(p(":nothing here").is_err());
    }

    #[test]
    fn options_before_prompt_then_everything_is_prompt() {
        let o = prompt("-m nemotron --think -t 0.5 why is -t here --no-think");
        assert_eq!(o.model.as_deref(), Some("nemotron"));
        assert_eq!(o.think, Some(true));
        assert_eq!(o.params["temperature"], 0.5);
        assert_eq!(o.prompt, "why is -t here --no-think");
        let o = prompt("--ctx=16384 -n 50 -f a.txt -f b.txt hi");
        assert_eq!(
            (o.ctx, o.max_tokens, o.files.len()),
            (Some(16384), Some(50), 2)
        );
        assert_eq!(
            prompt("-m granite models").prompt,
            "models",
            "first word decides; options came first"
        );
        assert_eq!(prompt("-q -").prompt, "-");
    }

    #[test]
    fn ranges_and_bad_usage() {
        assert!(
            p("-t 5 hi")
                .unwrap_err()
                .0
                .contains("temperature must be 0-2")
        );
        assert!(p("--top-p 1.5 hi").is_err());
        assert!(p("--top-k 500 hi").is_err());
        assert!(p("--repeat-penalty 0.5 hi").is_err());
        assert!(p("-c 100 hi").is_err());
        assert!(p("-n 0 hi").is_err());
        assert!(p("--effort huge hi").is_err());
        assert!(p("-t abc hi").is_err());
        assert!(p("-m").unwrap_err().0.contains("needs a value"));
        assert!(p("--bogus hi").unwrap_err().0.contains("Unknown option"));
        assert_eq!(p("--help").unwrap(), Cmd::Help);
        assert_eq!(p("--version").unwrap(), Cmd::Version);
    }

    #[test]
    fn empty_is_empty_prompt() {
        assert_eq!(prompt("").prompt, "");
        assert_eq!(prompt("-q").prompt, "");
    }

    #[test]
    fn help_lists_shell_limits() {
        for s in ["& | > <", "apostrophe", "%WORD%", "pipe"] {
            assert!(HELP.contains(s), "help is missing {s}");
        }
    }
}

//! web_search and web_fetch (PLAN 22). They run without a question (user decision 2026-12-22).
//! web_fetch never reaches this PC or the local network: every address of every hop is checked.
use serde_json::{Value, json};
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

/// Search keys and the service addresses (tests point them at a fake server).
#[derive(Clone)]
pub struct Web {
    /// Where the user is (setting `location`): goes into searches that name nothing else.
    pub place: Option<String>,
    pub exa_key: Option<String>,
    pub tavily_key: Option<String>,
    pub exa_url: String,
    pub tavily_url: String,
    pub ddg_url: String,
    /// Which addresses web_fetch may open. Real use: public addresses only.
    pub allow: fn(SocketAddr) -> bool,
}

impl Default for Web {
    fn default() -> Self {
        Web {
            place: None,
            exa_key: None,
            tavily_key: None,
            exa_url: "https://api.exa.ai/search".into(),
            tavily_url: "https://api.tavily.com/search".into(),
            ddg_url: "https://html.duckduckgo.com/html/".into(),
            allow: |a| public(a.ip()),
        }
    }
}

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36";
/// Pages are asked for with an honest name first (PLAN 78): many sites notice a program that says it is Chrome.
const NAME: &str = "DesktopAssistant/1.0";
const ACCEPT: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";
/// The Chrome version of the second try. Real Chrome gets a new number every 2 weeks; a fixed one gets too old, so
/// it counts up every 3 weeks from a known release (159 on 2026-12-08) and stays at or behind the real one.
fn chrome_major(unix_secs: u64) -> u64 {
    159 + unix_secs.saturating_sub(1_796_688_000) / (3 * 7 * 86_400)
}
/// A page with less text than this can be a "turn on JavaScript" page.
const THIN: usize = 400;
/// Pages bigger than this are cut while reading (the tool result is cut to 20 KB later).
const MAX_BODY: usize = 2 << 20;

/// Not this PC, not the local network, not cloud metadata addresses.
pub fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            !(v.is_loopback()
                || v.is_private()
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_broadcast()
                || v.is_multicast()
                || v.is_documentation()
                || o[0] == 0
                || (o[0] == 100 && (64..128).contains(&o[1]))) // carrier-grade NAT
        }
        IpAddr::V6(v) => match v.to_ipv4_mapped() {
            Some(v4) => public(IpAddr::V4(v4)),
            None => {
                let s = v.segments()[0];
                !(v.is_loopback()
                    || v.is_unspecified()
                    || v.is_multicast()
                    || (s & 0xfe00) == 0xfc00 // unique local
                    || (s & 0xffc0) == 0xfe80) // link local
            }
        },
    }
}

impl Web {
    pub async fn search(&self, query: &str, max: usize) -> Result<String, String> {
        if query.trim().is_empty() {
            return Err("Error: query is empty.".into());
        }
        let max = max.clamp(1, 10);
        let mut errors = vec![];
        if let Some(k) = &self.exa_key {
            match self.exa(query, k, max).await {
                Ok(r) => return Ok(r),
                Err(e) => errors.push(format!("Exa: {e}")),
            }
        }
        if let Some(k) = &self.tavily_key {
            match self.tavily(query, k, max).await {
                Ok(r) => return Ok(r),
                Err(e) => errors.push(format!("Tavily: {e}")),
            }
        }
        match self.ddg(query, max).await {
            Ok(r) => Ok(r),
            Err(e) => {
                errors.push(format!("DuckDuckGo: {e}"));
                Err(format!(
                    "Error: the web search failed. {}",
                    errors.join(" ")
                ))
            }
        }
    }

    async fn exa(&self, query: &str, key: &str, max: usize) -> Result<String, String> {
        let body = json!({"query": query, "type": "auto", "numResults": max,
            "contents": {"text": {"maxCharacters": 1000}}});
        let v = post_json(
            reqwest::Client::new()
                .post(&self.exa_url)
                .header("x-api-key", key),
            body,
        )
        .await?;
        Ok(list(query, &v["results"], "text"))
    }

    async fn tavily(&self, query: &str, key: &str, max: usize) -> Result<String, String> {
        let body =
            json!({"api_key": key, "query": query, "max_results": max, "include_answer": false});
        let v = post_json(reqwest::Client::new().post(&self.tavily_url), body).await?;
        Ok(list(query, &v["results"], "content"))
    }

    /// DuckDuckGo's no-JavaScript page. No key; it may answer with a bot check now and then.
    async fn ddg(&self, query: &str, max: usize) -> Result<String, String> {
        let r = reqwest::Client::new()
            .post(&self.ddg_url)
            .header("User-Agent", UA)
            .header("Referer", "https://html.duckduckgo.com/")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(format!("q={}&kl=us-en", percent_encode(query)))
            .timeout(Duration::from_secs(15))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !r.status().is_success() {
            return Err(format!("HTTP {}", r.status().as_u16()));
        }
        let html = r.text().await.map_err(|e| e.to_string())?;
        if html.contains("anomaly-modal") || html.contains("challenge-form") {
            return Err("it asked for a bot check. Try again later, or set exa_api_key or tavily_api_key (hey config set ...).".into());
        }
        let mut items = vec![];
        for block in html.split("class=\"result__a\"").skip(1) {
            let href = attr(block, "href=\"").unwrap_or_default();
            let url = ddg_target(&href);
            let title = text_between(block, ">", "</a>");
            let snippet = block
                .split_once("class=\"result__snippet\"")
                .map(|(_, b)| text_between(b, ">", "</a>"))
                .unwrap_or_default();
            if url.starts_with("http") && !url.contains("duckduckgo.com/y.js") {
                items.push(json!({"title": title, "url": url, "snippet": snippet}));
            }
            if items.len() >= max {
                break;
            }
        }
        Ok(list(query, &Value::Array(items), "snippet"))
    }

    /// A web page as plain text. A long page is shortened to its start and the parts about `about`: a PC without a
    /// graphics card reads 20 KB for more than a minute.
    pub async fn fetch(&self, url: &str, about: &str) -> Result<String, String> {
        let text_kind = |k: &str| {
            k.is_empty() || k.starts_with("text/") || k.contains("json") || k.contains("xml")
        };
        let read = |kind: &str, body: &[u8]| {
            let text = String::from_utf8_lossy(body);
            if kind.contains("html") || text.trim_start().starts_with('<') {
                (page_text(&text), true)
            } else {
                (text.into_owned(), false)
            }
        };
        let first = self.get(url, MAX_BODY, "a text page", text_kind).await;
        let (mut url, kind, body, _) = first.map_err(|e| match refused(&e) {
            true if e.contains("answered HTTP") => {
                format!("{e} It does not let programs in. Use another source.")
            }
            _ => e,
        })?;
        let (mut out, html) = read(&kind, &body);
        if html && out.trim().chars().count() < THIN {
            let again = self
                .get_as(true, url.as_str(), MAX_BODY, "a text page", text_kind)
                .await;
            if let Ok((u, kind, body, _)) = again {
                let more = read(&kind, &body).0;
                if more.len() > out.len() {
                    (url, out) = (u, more);
                }
            }
            // A big page with almost no text is only a frame for a script (Reddit).
            let left = out.trim().chars().count();
            if left < THIN && (human_check(&out) || (left < 60 && body.len() > 2000)) {
                return Err(format!(
                    "Error: {url} does not let programs in. Use another source."
                ));
            }
        }
        Ok(format!("{url}\n\n{}", useful(out.trim(), about, PAGE)))
    }

    /// `get_as` with the honest name, and when the site refuses it, once more as a current Chrome.
    pub async fn get(
        &self,
        url: &str,
        max: usize,
        what: &str,
        ok: impl Fn(&str) -> bool + Copy,
    ) -> Result<(reqwest::Url, String, Vec<u8>, bool), String> {
        match self.get_as(false, url, max, what, ok).await {
            Err(e) if refused(&e) => self.get_as(true, url, max, what, ok).await,
            r => r,
        }
    }

    /// Downloads at most `max` bytes (true = cut there) of a public http(s) address whose
    /// content type passes `ok` (`what` names the kind in the error). Every redirect hop is checked against `allow`.
    async fn get_as(
        &self,
        chrome: bool,
        url: &str,
        max: usize,
        what: &str,
        ok: impl Fn(&str) -> bool,
    ) -> Result<(reqwest::Url, String, Vec<u8>, bool), String> {
        let mut url =
            reqwest::Url::parse(url.trim()).map_err(|e| format!("Error: bad URL: {e}"))?;
        for _ in 0..=5 {
            if !matches!(url.scheme(), "http" | "https") {
                return Err(format!(
                    "Error: only http and https addresses, not {}.",
                    url.scheme()
                ));
            }
            let host = url
                .host_str()
                .ok_or("Error: the URL has no host.")?
                .trim_matches(['[', ']'])
                .to_string();
            let port = url.port_or_known_default().unwrap_or(80);
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), port))
                .await
                .map_err(|e| format!("Error: cannot find {host}: {e}"))?
                .collect();
            if addrs.is_empty() || !addrs.iter().all(|a| (self.allow)(*a)) {
                return Err(format!(
                    "Error: {host} is on this PC or the local network. web_fetch only opens public web pages."
                ));
            }
            // Pinned to the checked address, so a second DNS answer cannot point somewhere else.
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .resolve(&host, addrs[0])
                .timeout(Duration::from_secs(30))
                .build()
                .map_err(|e| e.to_string())?;
            let mut req = client
                .get(url.clone())
                .header("Accept", ACCEPT)
                .header("Accept-Language", "en-US,en;q=0.9");
            if chrome {
                let v = chrome_major(crate::engine::unix_now());
                req = req
                    .header("User-Agent", format!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{v}.0.0.0 Safari/537.36"));
            } else {
                req = req.header("User-Agent", NAME);
            }
            let mut r = req.send().await.map_err(|e| {
                if e.is_timeout() {
                    format!("Error: {url} did not answer in time.")
                } else {
                    format!("Error: cannot open {url}: {e}")
                }
            })?;
            if r.status().is_redirection() {
                let to = r
                    .headers()
                    .get("location")
                    .and_then(|l| l.to_str().ok())
                    .ok_or("Error: a redirect with no target.")?;
                url = url
                    .join(to)
                    .map_err(|e| format!("Error: bad redirect: {e}"))?;
                continue;
            }
            if !r.status().is_success() {
                return Err(format!(
                    "Error: {url} answered HTTP {}.",
                    r.status().as_u16()
                ));
            }
            let kind = r
                .headers()
                .get("content-type")
                .and_then(|c| c.to_str().ok())
                .unwrap_or("")
                .to_lowercase();
            if !ok(&kind) {
                return Err(format!("Error: {url} is not {what} ({kind})."));
            }
            let mut body = vec![];
            while let Some(chunk) = r.chunk().await.map_err(|e| format!("Error: {e}"))? {
                body.extend_from_slice(&chunk);
                if body.len() > max {
                    return Ok((url, kind, body, true));
                }
            }
            return Ok((url, kind, body, false));
        }
        Err("Error: too many redirects.".into())
    }
}

/// The site was reached but said no, or cut the connection: another name can help.
fn refused(e: &str) -> bool {
    e.starts_with("Error: cannot open ")
        || [401, 403, 406, 429, 503]
            .iter()
            .any(|c| e.ends_with(&format!("answered HTTP {c}.")))
}

/// The words of a "show that you are human" page. Hey does not try to get around it.
fn human_check(text: &str) -> bool {
    let t = text.to_lowercase();
    [
        "just a moment",
        "client challenge",
        "prove your humanity",
        "security verification",
        "are you a robot",
        "enable javascript",
        "enable js",
        "captcha",
    ]
    .iter()
    .any(|w| t.contains(w))
}

async fn post_json(req: reqwest::RequestBuilder, body: Value) -> Result<Value, String> {
    let r = req
        .json(&body)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = r.status();
    if !status.is_success() {
        let t = r.text().await.unwrap_or_default();
        return Err(format!(
            "HTTP {} {}",
            status.as_u16(),
            t.chars().take(200).collect::<String>()
        ));
    }
    r.json().await.map_err(|e| e.to_string())
}

/// Results as numbered text: title, address, a short piece of the page.
fn list(query: &str, results: &Value, snippet: &str) -> String {
    let items = results.as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        return format!("No web results for '{query}'.");
    }
    let mut out = vec![format!("Web results for '{query}':")];
    for (i, r) in items.iter().enumerate() {
        let s: String = r[snippet]
            .as_str()
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        out.push(format!(
            "{}. {}\n   {}\n   {}",
            i + 1,
            r["title"].as_str().unwrap_or("").trim(),
            r["url"].as_str().unwrap_or(""),
            s.chars().take(400).collect::<String>()
        ));
    }
    out.join("\n")
}

fn attr(s: &str, start: &str) -> Option<String> {
    let rest = s.split_once(start)?.1;
    Some(entities(&rest[..rest.find('"')?]))
}

fn text_between(s: &str, start: &str, end: &str) -> String {
    let rest = s.split_once(start).map(|x| x.1).unwrap_or("");
    html_text(&rest[..rest.find(end).unwrap_or(rest.len())])
}

/// DuckDuckGo links go through `//duckduckgo.com/l/?uddg=<real url>`.
fn ddg_target(href: &str) -> String {
    match href.split_once("uddg=") {
        Some((_, v)) => percent_decode(v.split('&').next().unwrap_or("")),
        None => href.to_string(),
    }
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b' ' => "+".into(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match (
            b[i],
            b.get(i + 1).copied().and_then(hex),
            b.get(i + 2).copied().and_then(hex),
        ) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (b'+', ..) => {
                out.push(b' ');
                i += 1;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Characters of a page the model gets (about 1,500 tokens). Less than `KEEP` in run.rs and tools.ts, so the page
/// stays whole in the next message and is not read again.
const PAGE: usize = 6000;

/// The main text of a page: no menus, side columns and footers.
fn page_text(html: &str) -> String {
    let s = without(html, &["script", "style", "noscript", "svg", "template"]);
    let s = without(&s, &["nav", "footer", "aside"]);
    let low = s.to_ascii_lowercase();
    let title = text_between(&s, "<title>", "</title>");
    if let (Some(a), Some(b)) = (low.find("<main"), low.rfind("</main>"))
        && a < b
    {
        let main = html_text(&s[a..b]);
        if main.len() > 500 {
            return format!("{title}\n\n{main}");
        }
    }
    html_text(&s)
}

/// At most about `max` characters: the start of the page, then the lines with the words of `about`, in page order.
fn useful(text: &str, about: &str, max: usize) -> String {
    let total = text.chars().count();
    if total <= max {
        return text.to_string();
    }
    // Very long lines (JSON, minified text) become pieces.
    let lines: Vec<String> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .flat_map(|l| {
            let c: Vec<char> = l.chars().collect();
            c.chunks(500)
                .map(|p| p.iter().collect::<String>())
                .collect::<Vec<_>>()
        })
        .collect();
    let low: Vec<String> = lines.iter().map(|l| l.to_lowercase()).collect();
    let mut words: Vec<String> = about
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 2)
        .map(String::from)
        .collect();
    words.sort();
    words.dedup();
    // A word that is in few lines says more than one that is everywhere.
    let mut score = vec![0f64; lines.len()];
    for w in &words {
        let hits: Vec<usize> = (0..low.len()).filter(|&i| low[i].contains(w)).collect();
        for &i in &hits {
            score[i] += (1.0 + lines.len() as f64 / hits.len() as f64).ln();
        }
    }
    let size = |i: usize| lines[i].chars().count() + 1;
    let mut keep = vec![false; lines.len()];
    let mut used = 0;
    let mut add = |i: usize, limit: usize, keep: &mut Vec<bool>| {
        if !keep[i] && used + size(i) <= limit {
            keep[i] = true;
            used += size(i);
        }
    };
    for i in 0..lines.len() {
        if (0..=i).map(size).sum::<usize>() > max / 5 {
            break;
        }
        add(i, max, &mut keep);
    }
    let mut best: Vec<usize> = (0..lines.len()).filter(|&i| score[i] > 0.0).collect();
    best.sort_by(|a, b| score[*b].total_cmp(&score[*a]));
    for i in best {
        // With the lines around it: a heading, or the number that belongs to a label.
        for j in [i, i + 1, i.saturating_sub(1), i + 2] {
            if j < lines.len() {
                add(j, max, &mut keep);
            }
        }
    }
    for i in 0..lines.len() {
        add(i, max, &mut keep); // room left: more from the start
    }
    let mut out = String::new();
    for (i, l) in lines.iter().enumerate() {
        if keep[i] {
            if i > 0 && !keep[i - 1] {
                out += "...\n";
            }
            out += l;
            out.push('\n');
        }
    }
    format!(
        "{out}(Shortened: the page has {total} characters. For other parts, call web_fetch again with other words in \"about\".)"
    )
}

/// `html` without these elements and all that is in them.
fn without(html: &str, tags: &[&str]) -> String {
    let mut s = html.to_string();
    for tag in tags {
        let mut from = 0;
        loop {
            let low = s.to_ascii_lowercase();
            let Some(a) = low[from..].find(&format!("<{tag}")).map(|a| a + from) else {
                break;
            };
            // "<nav" is not "<nav-bar"
            if !low[a + 1 + tag.len()..]
                .starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/')
            {
                from = a + 1;
                continue;
            }
            let end = low[a..]
                .find(&format!("</{tag}>"))
                .map(|e| a + e + tag.len() + 3);
            // Not closed: only a script or style hides the rest of the page.
            let end = end.unwrap_or_else(|| {
                if matches!(*tag, "nav" | "footer" | "aside") {
                    low[a..].find('>').map_or(s.len(), |e| a + e + 1)
                } else {
                    s.len()
                }
            });
            s.replace_range(a..end, " ");
            from = a;
        }
    }
    s
}

/// HTML to readable text: no scripts, styles or tags; block ends become new lines.
pub fn html_text(html: &str) -> String {
    let s = without(html, &["script", "style", "noscript", "svg", "template"]);
    let mut out = String::with_capacity(s.len() / 2);
    let mut rest = s.as_str();
    while let Some(a) = rest.find('<') {
        out.push_str(&rest[..a]);
        let Some(b) = rest[a..].find('>') else { break };
        let tag = rest[a + 1..a + b].trim_start_matches('/').to_lowercase();
        let name: String = tag
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        let block = [
            "p",
            "div",
            "br",
            "li",
            "tr",
            "h1",
            "h2",
            "h3",
            "h4",
            "h5",
            "h6",
            "section",
            "article",
            "header",
            "footer",
            "pre",
            "blockquote",
            "table",
            "ul",
            "ol",
            "title",
        ];
        out.push(if block.contains(&name.as_str()) {
            '\n'
        } else {
            ' '
        });
        rest = &rest[a + b + 1..];
    }
    out.push_str(rest);
    let text = entities(&out);
    let mut lines: Vec<String> = vec![];
    for l in text.lines() {
        let l = l.split_whitespace().collect::<Vec<_>>().join(" ");
        if !(l.is_empty() && lines.last().is_some_and(String::is_empty)) {
            lines.push(l);
        }
    }
    lines.join("\n").trim().to_string()
}

pub fn entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(a) = rest.find('&') {
        out.push_str(&rest[..a]);
        let after = &rest[a + 1..];
        let end = after.find(';').filter(|e| *e <= 10);
        let decoded = end.and_then(|e| {
            let name = &after[..e];
            let c = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" | "#39" => Some('\''),
                "nbsp" => Some(' '),
                n if n.starts_with("#x") || n.starts_with("#X") => u32::from_str_radix(&n[2..], 16)
                    .ok()
                    .and_then(char::from_u32),
                n if n.starts_with('#') => n[1..].parse().ok().and_then(char::from_u32),
                _ => None,
            }?;
            Some((c, e))
        });
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &after[e + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// "top news today" yes, "Tesla news" no. Small models copy the user's words and leave the place out.
/// shortcut: English words only, add a language when users ask for it.
pub fn is_general(query: &str) -> bool {
    const TOPIC: &[&str] = &[
        "news",
        "headline",
        "headlines",
        "weather",
        "forecast",
        "temperature",
    ];
    const FILLER: &[&str] = &[
        "s",
        "the",
        "is",
        "what",
        "whats",
        "how",
        "of",
        "for",
        "in",
        "on",
        "and",
        "a",
        "me",
        "top",
        "latest",
        "breaking",
        "major",
        "main",
        "current",
        "currently",
        "recent",
        "important",
        "biggest",
        "local",
        "live",
        "today",
        "todays",
        "tomorrow",
        "tonight",
        "now",
        "right",
        "this",
        "day",
        "week",
        "morning",
        "story",
        "stories",
        "update",
        "updates",
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    let q = query.to_lowercase();
    let words: Vec<&str> = q
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().any(|w| TOPIC.contains(w))
        && words
            .iter()
            .all(|w| TOPIC.contains(w) || FILLER.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_searches_without_a_subject_get_the_place() {
        for q in [
            "top news today",
            "today's top news 2026-12-25",
            "Weather",
            "major news headlines December 2026",
        ] {
            assert!(is_general(q), "{q}");
        }
        for q in [
            "Tesla news",
            "weather in Lahore",
            "today",
            "news Lisbon",
            "newest Python version",
            "آج کی خبریں news",
        ] {
            assert!(!is_general(q), "{q}");
        }
    }
    use axum::{
        Router,
        extract::Form,
        http::header,
        response::IntoResponse,
        routing::{get, post},
    };
    use std::collections::HashMap;

    async fn serve(app: Router) -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        format!("http://{a}")
    }

    #[test]
    fn a_long_page_keeps_its_start_and_the_parts_that_matter() {
        let fill =
            "<p>Some other text about nothing that fills the page with words.</p>".repeat(300);
        let html = format!(
            "<html><head><title>Phones</title></head><body><nav>Menu Login</nav><nav-bar>x</nav-bar><main><h1>Phone list</h1>{fill}<h2>Phone Z price</h2><p>999 dollars</p>{fill}</main><footer>Legal</footer></body></html>"
        );
        let t = page_text(&html);
        assert!(t.starts_with("Phones") && !t.contains("Menu") && !t.contains("Legal"));
        let s = useful(&t, "price of Phone Z", 2000);
        assert!(s.chars().count() < 2200, "{}", s.chars().count());
        for x in [
            "Phones",
            "Phone list",
            "Phone Z price\n999 dollars",
            "Shortened",
        ] {
            assert!(s.contains(x), "{x}\n{s}");
        }
        assert!(s.find("Phone list") < s.find("999"));
        assert_eq!(useful("short", "x", 2000), "short");
        assert!(useful(&"y".repeat(9000), "", 2000).chars().count() < 2200);
    }

    #[test]
    fn addresses_and_html() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.1.1",
            "172.16.0.1",
            "169.254.169.254",
            "0.0.0.0",
            "100.64.0.1",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(!public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "142.250.1.1", "2606:4700::1111"] {
            assert!(public(ip.parse().unwrap()), "{ip}");
        }
        let t = html_text(
            "<html><head><title>T</title><style>x{}</style></head><body><script>bad()</script><h1>Hi &amp; bye</h1><p>One<br>Two&nbsp;&#233;&#x41;</p></body></html>",
        );
        assert_eq!(t, "T\n\nHi & bye\n\nOne\nTwo éA");
        assert_eq!(percent_decode(&percent_encode("a b&c=ü")), "a b&c=ü");
        assert_eq!(
            ddg_target("//duckduckgo.com/l/?uddg=https%3A%2F%2Fa.com%2Fx%3Fy%3D1&rut=z"),
            "https://a.com/x?y=1"
        );
    }

    #[tokio::test]
    async fn search_uses_exa_then_tavily_then_duckduckgo() {
        let ddg_html = r#"<div><a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Frust-lang.org%2F&amp;rut=1">Rust <b>Language</b></a>
            <a class="result__snippet" href="x">A language &amp; tools</a></div>"#;
        let app = Router::new()
            .route("/exa", post(|h: axum::http::HeaderMap| async move {
                if h["x-api-key"] == "bad" { return (axum::http::StatusCode::UNAUTHORIZED, "no").into_response(); }
                axum::Json(json!({"results": [{"title": "Exa hit", "url": "https://e.com", "text": "from exa"}]})).into_response()
            }))
            .route("/tavily", post(|axum::Json(b): axum::Json<Value>| async move {
                axum::Json(json!({"results": [{"title": "Tavily hit", "url": "https://t.com", "content": format!("key {}", b["api_key"])}]}))
            }))
            .route("/ddg", post(move |Form(f): Form<HashMap<String, String>>| async move {
                assert_eq!(f["q"], "rust");
                ([(header::CONTENT_TYPE, "text/html")], ddg_html)
            }));
        let base = serve(app).await;
        let mut w = Web {
            exa_url: format!("{base}/exa"),
            tavily_url: format!("{base}/tavily"),
            ddg_url: format!("{base}/ddg"),
            ..Web::default()
        };
        let r = w.search("rust", 5).await.unwrap();
        assert!(
            r.contains("1. Rust Language\n   https://rust-lang.org/\n   A language & tools"),
            "{r}"
        );
        w.tavily_key = Some("tk".into());
        assert!(w.search("rust", 5).await.unwrap().contains("Tavily hit"));
        w.exa_key = Some("good".into());
        assert!(w.search("rust", 5).await.unwrap().contains("Exa hit"));
        // A bad Exa key falls through to Tavily.
        w.exa_key = Some("bad".into());
        assert!(w.search("rust", 5).await.unwrap().contains("Tavily hit"));
    }

    #[test]
    fn the_chrome_number_goes_up_with_time() {
        assert_eq!(chrome_major(0), 159);
        assert_eq!(chrome_major(1_796_688_000), 159);
        assert_eq!(chrome_major(1_796_688_000 + 52 * 7 * 86_400), 159 + 17);
    }

    #[tokio::test]
    async fn a_refused_page_is_tried_as_chrome_and_a_human_check_is_an_error() {
        use axum::http::{HeaderMap, StatusCode};
        let chrome = |h: &HeaderMap| h["user-agent"].to_str().unwrap().contains("Chrome/");
        let html = || [(header::CONTENT_TYPE, "text/html")];
        let long = format!("<p>{}</p>", "real text ".repeat(60));
        let (l1, l2) = (long.clone(), long.clone());
        let a = serve(
            Router::new()
                .route(
                    "/honest",
                    get(move |h: HeaderMap| async move {
                        if chrome(&h) {
                            (StatusCode::FORBIDDEN, html(), String::new())
                        } else {
                            (StatusCode::OK, html(), long)
                        }
                    }),
                )
                .route(
                    "/chrome",
                    get(move |h: HeaderMap| async move {
                        if chrome(&h) {
                            (StatusCode::OK, html(), l1)
                        } else {
                            (StatusCode::FORBIDDEN, html(), String::new())
                        }
                    }),
                )
                .route(
                    "/js",
                    get(move |h: HeaderMap| async move {
                        (
                            html(),
                            if chrome(&h) {
                                l2
                            } else {
                                "<p>Please enable JavaScript</p>".into()
                            },
                        )
                    }),
                )
                .route(
                    "/human",
                    get(move || async move { (html(), "<p>Prove your humanity</p>") }),
                )
                .route("/no", get(|| async { StatusCode::FORBIDDEN })),
        )
        .await;
        let w = Web {
            allow: |_| true,
            ..Web::default()
        };
        for p in ["honest", "chrome", "js"] {
            let r = w.fetch(&format!("{a}/{p}"), "").await;
            assert!(
                r.as_ref().is_ok_and(|t| t.contains("real text")),
                "{p}: {r:?}"
            );
        }
        for p in ["human", "no"] {
            let r = w.fetch(&format!("{a}/{p}"), "").await.unwrap_err();
            assert!(
                r.starts_with("Error") && r.contains("does not let programs in"),
                "{r}"
            );
        }
    }

    #[tokio::test]
    async fn fetch_reads_public_pages_and_refuses_local_ones() {
        let app = Router::new()
            .route(
                "/page",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                        "<p>Hello <b>web</b></p>",
                    )
                }),
            )
            .route(
                "/bin",
                get(|| async { ([(header::CONTENT_TYPE, "image/png")], vec![0u8; 10]) }),
            )
            .route(
                "/hop",
                get(|| async { axum::response::Redirect::temporary("/page") }),
            );
        let a = serve(app.clone()).await;
        let b = serve(app).await;
        // Real rules: this PC is refused.
        let real = Web::default();
        let r = real.fetch(&format!("{a}/page"), "").await.unwrap_err();
        assert!(r.contains("on this PC or the local network"), "{r}");
        assert!(
            real.fetch("file:///C:/Windows/win.ini", "")
                .await
                .unwrap_err()
                .contains("only http")
        );
        // A test rule that allows only server A: pages on A work, a redirect to B is refused.
        static PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
        PORT.store(
            a.rsplit(':').next().unwrap().parse().unwrap(),
            std::sync::atomic::Ordering::SeqCst,
        );
        let w = Web {
            allow: |s| s.port() == PORT.load(std::sync::atomic::Ordering::SeqCst),
            ..Web::default()
        };
        assert!(
            w.fetch(&format!("{a}/page"), "")
                .await
                .unwrap()
                .ends_with("Hello web")
        );
        assert!(
            w.fetch(&format!("{a}/hop"), "")
                .await
                .unwrap()
                .ends_with("Hello web")
        );
        assert!(
            w.fetch(&format!("{a}/bin"), "")
                .await
                .unwrap_err()
                .contains("not a text page")
        );
        let hop_to_b = Router::new().route(
            "/go",
            get({
                let b = b.clone();
                move || async move { axum::response::Redirect::temporary(&format!("{b}/page")) }
            }),
        );
        let c = serve(hop_to_b).await;
        PORT.store(
            c.rsplit(':').next().unwrap().parse().unwrap(),
            std::sync::atomic::Ordering::SeqCst,
        );
        let r = w.fetch(&format!("{c}/go"), "").await.unwrap_err();
        assert!(r.contains("local network"), "{r}");
    }
}

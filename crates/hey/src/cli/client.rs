//! Finds the engine, or starts it hidden (PLAN 3), and talks to it over HTTP.
use crate::engine::read_engine_file;
use hey_core::settings::Settings;
use std::time::{Duration, Instant};

pub struct Client {
    pub base: String,
    pub http: reqwest::Client,
    key: Option<String>,
}

impl Client {
    pub fn get(&self, path: &str) -> reqwest::RequestBuilder {
        self.auth(self.http.get(format!("{}{path}", self.base)))
    }
    pub fn post(&self, path: &str) -> reqwest::RequestBuilder {
        self.auth(self.http.post(format!("{}{path}", self.base)))
    }
    /// A client for unit tests; it never connects.
    #[cfg(test)]
    pub fn for_test(base: &str) -> Client {
        Client {
            base: base.into(),
            http: reqwest::Client::new(),
            key: None,
        }
    }

    fn auth(&self, r: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.key {
            Some(k) => r.bearer_auth(k),
            None => r,
        }
    }
}

fn base(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

async fn healthy(http: &reqwest::Client, base: &str) -> bool {
    let r = http
        .get(format!("{base}/health"))
        .timeout(Duration::from_millis(1500))
        .send()
        .await;
    // Another app, or a llama-server, can answer /health on the port of an old engine.json.
    match r {
        Ok(r) if r.status().is_success() => r
            .json::<serde_json::Value>()
            .await
            .is_ok_and(|v| v["app"] == "hey"),
        _ => false,
    }
}

/// The same check without async, for the desktop's start-up.
pub fn is_hey(port: u16) -> bool {
    use std::io::{Read, Write};
    let limit = Duration::from_millis(1500);
    let Ok(mut s) = std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_millis(300),
    ) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(limit));
    let mut text = String::new();
    let ask = "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
    s.write_all(ask.as_bytes()).is_ok()
        && s.take(4096).read_to_string(&mut text).is_ok()
        && text.contains(r#""app":"hey""#)
}

/// The running engine, if any. Does not start one.
pub async fn running(s: &Settings) -> Option<Client> {
    let http = reqwest::Client::new();
    let mut ports = vec![];
    if let Some(f) = read_engine_file() {
        ports.push(f.port);
    }
    ports.push(s.api_port);
    for p in ports {
        if healthy(&http, &base(p)).await {
            return Some(Client {
                base: base(p),
                http,
                key: s.api_key.clone(),
            });
        }
    }
    None
}

/// The engine, started hidden if it is not running. Err = message for exit code 4.
pub async fn ensure(s: &Settings, quiet: bool) -> Result<Client, String> {
    if let Some(c) = running(s).await {
        return Ok(c);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if !quiet {
        eprintln!("Starting the Hey engine...");
    }
    let log = hey_core::paths::logs_dir();
    let _ = std::fs::create_dir_all(&log);
    crate::win::spawn_detached(&exe, &["serve", super::args::AUTO_SERVE_FLAG])
        .map_err(|e| format!("Could not start the engine ({}): {e}", exe.display()))?;
    let http = reqwest::Client::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30) {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if healthy(&http, &base(s.api_port)).await {
            return Ok(Client {
                base: base(s.api_port),
                http,
                key: s.api_key.clone(),
            });
        }
    }
    Err(format!(
        "The Hey engine did not start in 30 s. See {}",
        log.join("engine.log").display()
    ))
}

//! Is the internet there? (PLAN 91) Without it the app and the CLI leave out the web tools.

use super::Engine;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// Two addresses made for this check. One good answer is enough.
const URLS: &str =
    "http://www.gstatic.com/generate_204,http://www.msftconnecttest.com/connecttest.txt";

/// A login page of a hotel network also answers, so the answer itself must be right.
fn good(url: &str, status: u16, body: &str) -> bool {
    if url.ends_with("generate_204") {
        status == 204
    } else {
        status == 200 && body.starts_with("Microsoft Connect Test")
    }
}

/// Offline only after 2 bad rounds in a row, online at the first good one: a change makes the model
/// read its rules again, so a bad moment of the line must not count.
fn next(online: bool, fails: u32, ok: bool) -> (bool, u32) {
    match (ok, fails) {
        (true, _) => (true, 0),
        (false, 0) => (online, 1),
        (false, n) => (false, n + 1),
    }
}

async fn reachable(http: &reqwest::Client, urls: &str) -> bool {
    for url in urls.split(',').filter(|u| !u.is_empty()) {
        if let Ok(r) = http.get(url).send().await {
            let status = r.status().as_u16();
            if good(url, status, &r.text().await.unwrap_or_default()) {
                return true;
            }
        }
    }
    false
}

/// Every 30 s, and every 10 s while there is no internet. Nothing is sent when all web tools are off.
pub async fn watch(e: Arc<Engine>) {
    // HEY_NET_URLS: other addresses, for tests.
    let urls = std::env::var("HEY_NET_URLS").unwrap_or_else(|_| URLS.into());
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(4))
        .build()
        .expect("HTTP client");
    let mut fails = 0;
    loop {
        let s = e.settings();
        let was = e.online.load(Ordering::SeqCst);
        if s.web_tools || s.app_tools || s.cli_tools {
            let (now, f) = next(was, fails, reachable(&http, &urls).await);
            fails = f;
            if now != was {
                e.online.store(now, Ordering::SeqCst);
                super::log(if now {
                    "Internet: back. The web tools are on again."
                } else {
                    "Internet: not reachable. The web tools are off until it is back."
                });
            }
        } else {
            // No check now: a later `hey -x` must not stay without web tools.
            e.online.store(true, Ordering::SeqCst);
            fails = 0;
        }
        let wait = if fails > 0 { 10 } else { 30 };
        tokio::time::sleep(Duration::from_secs(wait)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_answer_counts_as_internet() {
        assert!(good("http://x/generate_204", 204, ""));
        assert!(!good("http://x/generate_204", 200, "<html>Log in</html>"));
        assert!(!good("http://x/generate_204", 302, ""));
        assert!(good(
            "http://x/connecttest.txt",
            200,
            "Microsoft Connect Test"
        ));
        assert!(!good(
            "http://x/connecttest.txt",
            200,
            "<html>Log in</html>"
        ));
    }

    #[test]
    fn offline_needs_two_bad_rounds_and_online_one_good_round() {
        assert_eq!(next(true, 0, false), (true, 1));
        assert_eq!(next(true, 1, false), (false, 2));
        assert_eq!(next(false, 2, false), (false, 3));
        assert_eq!(next(false, 3, true), (true, 0));
    }
}

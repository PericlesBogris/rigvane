//! Notifications sent off the PC: a Telegram bot, a Discord channel webhook,
//! or any URL that accepts a JSON POST. Each is used only when it is filled in.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::secret::Secret;

/// What a notification is about, for the webhook's `event` field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Down,
    Up,
    Ssl,
    Alert,
    Test,
    /// Several events of the same moment in one message.
    Several,
}

impl Event {
    pub fn name(self) -> &'static str {
        match self {
            Event::Down => "down",
            Event::Up => "up",
            Event::Ssl => "ssl",
            Event::Alert => "alert",
            Event::Test => "test",
            Event::Several => "several",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Channels {
    pub telegram_token: Secret,
    pub telegram_chat: String,
    pub discord: Secret,
    pub webhook: Secret,
}

impl Channels {
    pub fn any(&self) -> bool {
        (self.telegram_token.is_set() && !self.telegram_chat.trim().is_empty()) || self.discord.is_set() || self.webhook.is_set()
    }
}

/// Result of the last test send or chat lookup, for the settings window.
pub type Status = Arc<Mutex<Option<Result<String, String>>>>;

/// A Telegram bot token looks like `123456789:AA…`.
pub fn telegram_token_ok(t: &str) -> bool {
    let t = t.trim();
    t.split_once(':').is_some_and(|(id, key)| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) && key.len() >= 20 && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
}

/// Discord channel webhooks live under discord.com (or the older discordapp.com).
pub fn discord_ok(u: &str) -> bool {
    let u = u.trim().to_ascii_lowercase();
    ["https://discord.com/api/webhooks/", "https://discordapp.com/api/webhooks/", "https://ptb.discord.com/api/webhooks/", "https://canary.discord.com/api/webhooks/"].iter().any(|p| u.starts_with(p) && u.len() > p.len())
}

pub fn webhook_ok(u: &str) -> bool {
    let u = u.trim().to_ascii_lowercase();
    (u.starts_with("https://") && u.len() > 8) || (u.starts_with("http://") && u.len() > 7)
}

/// An error text with the secret parts cut out: a library error can quote the
/// URL, and the Telegram URL holds the bot token.
pub fn scrub(e: &str, secrets: &[&str]) -> String {
    let mut s = e.to_string();
    for x in secrets.iter().map(|x| x.trim()).filter(|x| x.len() >= 4) {
        s = s.replace(x, "***");
    }
    s
}

pub fn telegram_body(chat: &str, title: &str, text: &str) -> serde_json::Value {
    serde_json::json!({ "chat_id": chat.trim(), "text": format!("{title}\n{text}").trim(), "disable_web_page_preview": true })
}

pub fn discord_body(title: &str, text: &str) -> serde_json::Value {
    serde_json::json!({ "username": "VitalPane", "content": format!("**{title}**\n{text}").trim() })
}

pub fn webhook_body(event: Event, title: &str, text: &str, unix: i64) -> serde_json::Value {
    serde_json::json!({ "source": "VitalPane", "event": event.name(), "title": title, "message": text, "time": unix })
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .http_status_as_error(false)
        .user_agent(concat!("VitalPane/", env!("CARGO_PKG_VERSION")))
        .tls_config(crate::update::tls_config())
        .build()
        .into()
}

fn post(agent: &ureq::Agent, url: &str, body: &serde_json::Value) -> Result<(), String> {
    let resp = agent.post(url).send_json(body).map_err(|e| e.to_string())?;
    match resp.status().as_u16() {
        200..=299 => Ok(()),
        code => Err(format!("HTTP {code}")),
    }
}

/// Send to every channel that is filled in, all at once; returns one line per channel.
pub fn send_now(ch: &Channels, event: Event, title: &str, text: &str) -> Vec<(&'static str, Result<(), String>)> {
    let agent = agent();
    let secrets = [ch.telegram_token.get(), ch.discord.get(), ch.webhook.get()];
    let mut out = Vec::new();
    if ch.telegram_token.is_set() && !ch.telegram_chat.trim().is_empty() {
        let r = if telegram_token_ok(ch.telegram_token.get()) {
            post(&agent, &format!("https://api.telegram.org/bot{}/sendMessage", ch.telegram_token.get()), &telegram_body(&ch.telegram_chat, title, text))
        } else {
            Err(crate::i18n::t("the bot token does not look right", "το token του bot δεν φαίνεται σωστό").into())
        };
        out.push(("Telegram", r));
    }
    if ch.discord.is_set() {
        let r = if discord_ok(ch.discord.get()) {
            post(&agent, ch.discord.get(), &discord_body(title, text))
        } else {
            Err(crate::i18n::t("not a Discord webhook address", "δεν είναι διεύθυνση webhook του Discord").into())
        };
        out.push(("Discord", r));
    }
    if ch.webhook.is_set() {
        let r = if webhook_ok(ch.webhook.get()) {
            post(&agent, ch.webhook.get(), &webhook_body(event, title, text, crate::ssl::now_unix()))
        } else {
            Err(crate::i18n::t("the address must start with https:// (or http:// for a service on your own network)", "η διεύθυνση πρέπει να αρχίζει με https:// (ή http:// για υπηρεσία στο δικό σου δίκτυο)").into())
        };
        out.push(("Webhook", r));
    }
    out.into_iter().map(|(n, r)| (n, r.map_err(|e| scrub(&e, &secrets)))).collect()
}

/// A message waiting to be sent.
#[derive(Clone, Debug)]
pub struct Message {
    pub ch: Channels,
    pub event: Event,
    pub title: String,
    pub text: String,
    /// When the (first) event happened.
    pub at: Instant,
    tries: u32,
    not_before: Instant,
}

/// After this, a notification is old news and is dropped instead of sent.
const STALE: Duration = Duration::from_secs(15 * 60);
const FIRST_RETRY: Duration = Duration::from_secs(30);

/// Notifications waiting to go out. Everything queued at once goes out as one
/// message (when the PC's own connection drops, every site goes down at the
/// same moment); a message that reached no channel is retried with growing waits.
#[derive(Default)]
pub struct Outbox {
    items: VecDeque<Message>,
}

impl Outbox {
    pub fn push(&mut self, ch: Channels, event: Event, title: &str, text: &str, now: Instant) {
        self.items.push_back(Message { ch, event, title: title.into(), text: text.into(), at: now, tries: 0, not_before: now });
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The next message to send now, if any: all ready items merged into one.
    pub fn next(&mut self, now: Instant) -> Option<Message> {
        self.items.retain(|m| now.saturating_duration_since(m.at) < STALE);
        let (ready, wait): (Vec<Message>, Vec<Message>) = self.items.drain(..).partition(|m| m.not_before <= now);
        self.items = wait.into();
        let mut ready = ready.into_iter();
        let mut m = ready.next()?;
        let rest: Vec<Message> = ready.collect();
        if !rest.is_empty() {
            let all: Vec<&Message> = std::iter::once(&m).chain(&rest).collect();
            let text = all.iter().map(|x| if x.event == Event::Several { x.text.clone() } else { format!("{}: {}", x.title, x.text) }).collect::<Vec<_>>().join("\n");
            let count = all.iter().map(|x| if x.event == Event::Several { x.text.lines().count() } else { 1 }).sum::<usize>();
            let last = rest.last().map(|x| x.ch.clone()).unwrap_or_default();
            m = Message { ch: last, event: Event::Several, title: format!("VitalPane: {count}"), text, at: all.iter().map(|x| x.at).min().unwrap_or(now), tries: all.iter().map(|x| x.tries).max().unwrap_or(0), not_before: now };
        }
        Some(m)
    }

    /// Put back a message that reached no channel: 30 s, then 1 min, 2 min…
    pub fn retry(&mut self, mut m: Message, now: Instant) {
        m.not_before = now + FIRST_RETRY * 2u32.saturating_pow(m.tries.min(5));
        m.tries += 1;
        self.items.push_front(m);
    }
}

static OUTBOX: Mutex<Outbox> = Mutex::new(Outbox { items: VecDeque::new() });
static WAKE: std::sync::Condvar = std::sync::Condvar::new();

/// The one thread that sends notifications, started on first use.
fn sender() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("vitalpane-notify".into()).spawn(|| loop {
            {
                let mut o = OUTBOX.lock().unwrap();
                while o.is_empty() {
                    o = WAKE.wait(o).unwrap();
                }
            }
            // Let the rest of the same check round arrive, then send it together.
            std::thread::sleep(Duration::from_secs(2));
            let msg = OUTBOX.lock().unwrap().next(Instant::now());
            let Some(m) = msg else {
                continue;
            };
            let r = send_now(&m.ch, m.event, &m.title, &m.text);
            if !r.is_empty() && r.iter().all(|(_, x)| x.is_err()) {
                OUTBOX.lock().unwrap().retry(m, Instant::now());
            }
            // Telegram allows about one message a second per chat.
            std::thread::sleep(Duration::from_millis(1100));
        });
    });
}

/// Queue for sending in the background; the Windows toast shows either way.
pub fn send(ch: &Channels, event: Event, title: &str, text: &str) {
    if !ch.any() {
        return;
    }
    sender();
    OUTBOX.lock().unwrap().push(ch.clone(), event, title, text, Instant::now());
    WAKE.notify_one();
}

/// "Send test": the outcome of each channel goes to `status`.
pub fn test(ch: &Channels, status: Status) {
    let ch = ch.clone();
    if let Ok(mut s) = status.lock() {
        *s = Some(Ok(crate::i18n::t("Sending…", "Αποστολή…").into()));
    }
    std::thread::spawn(move || {
        let r = send_now(&ch, Event::Test, "VitalPane", crate::i18n::t("Test notification: this channel works.", "Δοκιμαστική ειδοποίηση: αυτό το κανάλι δουλεύει."));
        let text = if r.is_empty() {
            Err(crate::i18n::t("Nothing is filled in yet.", "Δεν έχει συμπληρωθεί τίποτα ακόμα.").to_string())
        } else {
            let lines: Vec<String> = r.iter().map(|(n, x)| match x {
                Ok(()) => format!("{n}: OK"),
                Err(e) => format!("{n}: {e}"),
            }).collect();
            if r.iter().all(|(_, x)| x.is_ok()) { Ok(lines.join("  ·  ")) } else { Err(lines.join("  ·  ")) }
        };
        if let Ok(mut s) = status.lock() {
            *s = Some(text);
        }
    });
}

/// The chat of the latest message sent to the bot, from Telegram's getUpdates.
pub fn chat_from_updates(v: &serde_json::Value) -> Option<String> {
    v["result"].as_array()?.iter().rev().find_map(|u| {
        let chat = u.get("message").or_else(|| u.get("channel_post")).or_else(|| u.get("my_chat_member"))?.get("chat")?;
        chat["id"].as_i64().map(|id| id.to_string())
    })
}

/// "Find my chat ID": the user writes to the bot first; the ID lands in `found`.
pub fn find_chat(token: &Secret, status: Status, found: Arc<Mutex<Option<String>>>) {
    let token = token.clone();
    std::thread::spawn(move || {
        let r: Result<String, String> = (|| {
            if !telegram_token_ok(token.get()) {
                return Err(crate::i18n::t("Paste the bot token first.", "Βάλε πρώτα το token του bot.").to_string());
            }
            let resp = agent().get(&format!("https://api.telegram.org/bot{}/getUpdates", token.get())).call().map_err(|e| scrub(&e.to_string(), &[token.get()]))?;
            if resp.status().as_u16() != 200 {
                return Err(format!("HTTP {}", resp.status().as_u16()));
            }
            let v: serde_json::Value = resp.into_body().read_json().map_err(|e| scrub(&e.to_string(), &[token.get()]))?;
            chat_from_updates(&v).ok_or_else(|| crate::i18n::t("No message yet: send any message to your bot in Telegram, then try again.", "Δεν βρέθηκε μήνυμα: στείλε οποιοδήποτε μήνυμα στο bot σου στο Telegram και ξαναδοκίμασε.").to_string())
        })();
        if let Ok(id) = &r {
            if let Ok(mut f) = found.lock() {
                *f = Some(id.clone());
            }
        }
        if let Ok(mut s) = status.lock() {
            *s = Some(r.map(|id| format!("Chat ID {id}")));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn outbox_with(at: Instant, items: &[(Event, &str, &str)]) -> Outbox {
        let mut o = Outbox::default();
        for (e, title, text) in items {
            o.push(Channels::default(), *e, title, text, at);
        }
        o
    }

    #[test]
    fn one_event_goes_out_as_it_is() {
        let t0 = Instant::now();
        let mut o = outbox_with(t0, &[(Event::Down, "Site down", "GitHub: timeout")]);
        let m = o.next(t0).unwrap();
        assert_eq!((m.event, m.title.as_str(), m.text.as_str()), (Event::Down, "Site down", "GitHub: timeout"));
        assert!(o.next(t0).is_none());
    }

    #[test]
    fn events_of_the_same_moment_go_out_as_one_message() {
        let t0 = Instant::now();
        let mut o = outbox_with(t0, &[(Event::Up, "Back up", "GitHub"), (Event::Up, "Back up", "Wikipedia"), (Event::Ssl, "Certificate", "x.org: 5 days")]);
        let m = o.next(t0).unwrap();
        assert_eq!(m.event, Event::Several);
        assert_eq!(m.title, "VitalPane: 3");
        assert_eq!(m.text, "Back up: GitHub\nBack up: Wikipedia\nCertificate: x.org: 5 days");
        assert!(o.next(t0).is_none());
    }

    #[test]
    fn a_failed_message_is_retried_later_then_dropped_when_stale() {
        let t0 = Instant::now();
        let mut o = outbox_with(t0, &[(Event::Down, "Site down", "GitHub")]);
        let m = o.next(t0).unwrap();
        o.retry(m, t0);
        assert!(o.next(t0 + Duration::from_secs(10)).is_none(), "waits before trying again");
        let m = o.next(t0 + Duration::from_secs(31)).expect("tried again after 30 s");
        o.retry(m, t0 + Duration::from_secs(31));
        assert!(o.next(t0 + Duration::from_secs(80)).is_none(), "the wait doubles");
        let m = o.next(t0 + Duration::from_secs(92)).unwrap();
        o.retry(m, t0 + Duration::from_secs(92));
        // More than 15 minutes after the event it no longer says anything useful.
        assert!(o.next(t0 + Duration::from_secs(16 * 60)).is_none());
        assert!(o.is_empty());
    }

    #[test]
    fn the_newest_channels_are_used() {
        let t0 = Instant::now();
        let mut o = Outbox::default();
        o.push(Channels::default(), Event::Up, "a", "b", t0);
        let newer = Channels { telegram_chat: "42".into(), ..Channels::default() };
        o.push(newer.clone(), Event::Up, "c", "d", t0);
        assert_eq!(o.next(t0).unwrap().ch, newer);
    }

    #[test]
    fn telegram_tokens() {
        assert!(telegram_token_ok("123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw"));
        assert!(!telegram_token_ok("AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw"));
        assert!(!telegram_token_ok("12ab:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw"));
        assert!(!telegram_token_ok("123:short"));
        assert!(!telegram_token_ok("123:AAHdqTcvCH1vGWJxfSeof/../x0K5PALDsaw"));
    }
    #[test]
    fn addresses() {
        assert!(discord_ok("https://discord.com/api/webhooks/1/abc"));
        assert!(discord_ok("https://discordapp.com/api/webhooks/1/abc"));
        assert!(!discord_ok("https://discord.com/api/webhooks/"));
        assert!(!discord_ok("http://discord.com/api/webhooks/1/abc"));
        assert!(!discord_ok("https://evil.example/https://discord.com/api/webhooks/1"));
        assert!(webhook_ok("https://ntfy.sh/my-topic") && webhook_ok("http://192.168.1.5:8123/api/webhook/x"));
        assert!(!webhook_ok("ftp://x") && !webhook_ok("https://"));
    }
    #[test]
    fn errors_never_show_the_token() {
        let e = "https://api.telegram.org/bot123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw/sendMessage: timeout";
        let s = scrub(e, &["123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw", "", " "]);
        assert_eq!(s, "https://api.telegram.org/bot***/sendMessage: timeout");
    }
    #[test]
    fn message_bodies() {
        assert_eq!(telegram_body(" 42 ", "Site DOWN", "timeout")["text"], "Site DOWN\ntimeout");
        assert_eq!(telegram_body(" 42 ", "x", "")["chat_id"], "42");
        assert_eq!(discord_body("Site DOWN", "")["content"], "**Site DOWN**");
        let w = webhook_body(Event::Down, "t", "m", 5);
        assert_eq!((w["event"].as_str(), w["time"].as_i64(), w["source"].as_str()), (Some("down"), Some(5), Some("VitalPane")));
    }
    #[test]
    fn the_latest_chat_is_found() {
        let v = serde_json::json!({"ok":true,"result":[
            {"update_id":1,"message":{"chat":{"id":111,"type":"private"},"text":"hi"}},
            {"update_id":2,"message":{"chat":{"id":-100222,"type":"group"},"text":"hi"}},
            {"update_id":3,"edited_message":{"chat":{"id":333}}}]});
        assert_eq!(chat_from_updates(&v).as_deref(), Some("-100222"));
        assert_eq!(chat_from_updates(&serde_json::json!({"ok":true,"result":[]})), None);
    }
    #[test]
    fn nothing_filled_in_means_no_channel() {
        assert!(!Channels::default().any());
        assert!(!Channels { telegram_token: Secret("1:x".into()), ..Default::default() }.any());
        assert!(Channels { webhook: Secret("https://x".into()), ..Default::default() }.any());
    }
}

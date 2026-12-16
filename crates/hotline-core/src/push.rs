//! A notification to the phones paired with this desk.
//!
//! The phone registers the token its push service issued when it connects;
//! the desk keeps it on the phone's grant. When something on the desk is
//! worth a glance at a phone — a reply landed, a card needs the person —
//! one message goes to Expo's push service, which carries it to APNs or
//! FCM. Fire and forget: a notification that did not arrive is a phone that
//! will see the tape when it next connects, and the tape is never behind
//! the notification.
//!
//! Every push may be rewritten on the phone (`mutableContent`), so its
//! notification service can show a reply as the teammate's own message. A
//! card that waits on the person also names its kind as the category, whose
//! buttons the phone registered, and the request the answer names, so it
//! can be answered from the notification (docs/wire.md, "Pushes").
//!
//! Nothing goes while the person is at the desk: its window says so while
//! it has the focus and is being used ([`Push::looking`]). A phone that is
//! open already has every tape live, and its own notification handler
//! hides the banner for the conversation on its screen.

use crate::contract::{PermissionOption, ThreadId, ThreadKind};
use crate::remote;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const EXPO_PUSH: &str = "https://exp.host/--/api/v2/push/send";
/// A notification body is a glance, not the message.
const BODY_CHARS: usize = 140;
/// How long one sign of the person at the desk keeps the phone quiet. The
/// window repeats it while they keep using it, well inside this.
const AT_THE_DESK: Duration = Duration::from_secs(120);

pub struct Push {
    root: PathBuf,
    voice: std::sync::Mutex<std::sync::Weak<crate::voice::Calls>>,
    http: reqwest::Client,
    /// When the desk window last said the person was using it, in
    /// milliseconds; zero once it said they left.
    looked_at: AtomicU64,
    /// What would have gone to Expo, in a test.
    #[cfg(test)]
    pub(crate) sent: std::sync::Mutex<Vec<Value>>,
}

impl Push {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            voice: std::sync::Mutex::default(),
            http: reqwest::Client::new(),
            looked_at: AtomicU64::new(0),
            #[cfg(test)]
            sent: std::sync::Mutex::default(),
        }
    }

    pub(crate) fn set_voice(&self, voice: &std::sync::Arc<crate::voice::Calls>) {
        *self
            .voice
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = std::sync::Arc::downgrade(voice);
    }

    /// The desk window says the person is using it, focused and touched
    /// lately (`true`, repeated while they are), or has lost them: blurred,
    /// hidden or closed (`false`).
    pub fn looking(&self, looking: bool) {
        let at = if looking { now_ms() } else { 0 };
        self.looked_at.store(at, Ordering::Relaxed);
    }

    /// Whether the person was at the desk a moment before `now`.
    fn at_the_desk(&self, now: u64) -> bool {
        let at = self.looked_at.load(Ordering::Relaxed);
        at != 0 && now.saturating_sub(at) < AT_THE_DESK.as_millis() as u64
    }

    /// One notification to every phone with a token, carrying which desk and
    /// which teammate it is about so a tap opens the right conversation, and
    /// the card it is about when one waits on the person. None while the
    /// person is at the desk, where the same thing is already in front of
    /// them.
    pub fn notify(&self, title: &str, body: &str, persona_id: &str, waiting: Option<Waiting>) {
        self.notify_in(None, title, body, persona_id, waiting);
    }

    /// [`Self::notify`] for a card raised in one of the teammate's other
    /// threads: the push also names the thread as `data.thread`, so a tap
    /// opens that thread and not the teammate's conversation, and a side
    /// thread's as `data.sideId` too, because its permission's answer is
    /// `side.answer_permission` and not the teammate's.
    pub fn notify_in(
        &self,
        thread: Option<&ThreadId>,
        title: &str,
        body: &str,
        persona_id: &str,
        waiting: Option<Waiting>,
    ) {
        // The slot's lock is let go before the calls are asked, as the
        // room's is (`Room::calls`): it is never held while waiting on the
        // call list.
        let voice = self
            .voice
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .upgrade();
        if waiting.is_some() && voice.is_some_and(|voice| voice.carries_cards(persona_id)) {
            return;
        }
        if self.at_the_desk(now_ms()) {
            return;
        }
        let targets = remote::push_targets(&self.root);
        self.deliver(targets, title, body, persona_id, thread, waiting);
    }

    pub(crate) fn work_notice(&self, tokens: Vec<String>) {
        if tokens.is_empty() || self.at_the_desk(now_ms()) {
            return;
        }
        let mut targets = remote::push_targets(&self.root);
        targets.tokens.retain(|token| tokens.contains(token));
        targets.tokens.sort();
        targets.tokens.dedup();
        self.deliver(
            targets,
            "Hotline",
            "A teammate is waiting for your answer.",
            "",
            None,
            None,
        );
    }

    fn deliver(
        &self,
        targets: remote::PushTargets,
        title: &str,
        body: &str,
        persona_id: &str,
        thread: Option<&ThreadId>,
        waiting: Option<Waiting>,
    ) {
        if targets.tokens.is_empty() {
            return;
        }
        let body = glance(body);
        let messages: Vec<Value> = targets
            .tokens
            .iter()
            .map(|token| {
                message(
                    token,
                    title,
                    &body,
                    &targets.desktop_id,
                    persona_id,
                    thread,
                    waiting.as_ref(),
                )
            })
            .collect();
        #[cfg(test)]
        {
            self.sent.lock().unwrap().extend(messages);
        }
        #[cfg(not(test))]
        self.send(messages);
    }

    #[cfg_attr(
        test,
        expect(dead_code, reason = "a test records the messages instead")
    )]
    fn send(&self, messages: Vec<Value>) {
        let http = self.http.clone();
        tokio::spawn(async move {
            match http.post(EXPO_PUSH).json(&messages).send().await {
                Ok(response) if response.status().is_success() => {}
                Ok(response) => eprintln!("[push] Expo answered {}", response.status()),
                Err(error) => eprintln!("[push] could not reach Expo: {error}"),
            }
        });
    }
}

/// A card on the tape that waits on the person. Its kind is the push's
/// category, one set of buttons per kind on the phone, and its id is what
/// the phone's answer names: `session.answer_permission`'s `requestId`,
/// `human.answer`'s `actionId`, `secrets.passkey.answer`'s `askId`.
pub enum Waiting {
    /// The options go along, id and kind only, because an answer names an
    /// option and a button can only mean "allow" or "reject".
    Permission {
        request_id: String,
        options: Vec<PermissionOption>,
    },
    Human {
        action_id: String,
    },
    Credential {
        action_id: String,
    },
    CookieAsk {
        id: String,
    },
    SecretUse {
        use_id: String,
    },
    Passkey {
        ask_id: String,
    },
}

impl Waiting {
    /// The transcript event kind of the card, which the phone already knows.
    fn category(&self) -> &'static str {
        match self {
            Self::Permission { .. } => "permission",
            Self::Human { .. } => "human_action",
            Self::Credential { .. } => "credential_ask",
            Self::CookieAsk { .. } => "cookie_ask",
            Self::SecretUse { .. } => "secret_use_ask",
            Self::Passkey { .. } => "passkey_ask",
        }
    }

    fn id(&self) -> &str {
        match self {
            Self::Permission { request_id, .. } => request_id,
            Self::Human { action_id } => action_id,
            Self::Credential { action_id } => action_id,
            Self::CookieAsk { id } => id,
            Self::SecretUse { use_id } => use_id,
            Self::Passkey { ask_id } => ask_id,
        }
    }
}

/// One Expo push message.
fn message(
    token: &str,
    title: &str,
    body: &str,
    desktop_id: &str,
    persona_id: &str,
    thread: Option<&ThreadId>,
    waiting: Option<&Waiting>,
) -> Value {
    // A notice about the desk itself names no teammate. The key is left
    // out, not sent empty: the phone reads a push with a `personaId` as a
    // message from that teammate, and a tap would open a conversation with
    // nobody; without one it shows the notice and a tap opens the app.
    let mut data = json!({ "desktopId": desktop_id });
    if !persona_id.is_empty() {
        data["personaId"] = json!(persona_id);
    }
    if let Some(thread) = thread.filter(|thread| thread.kind != ThreadKind::Dm) {
        data["thread"] = json!(thread);
        if thread.kind == ThreadKind::Side {
            data["sideId"] = json!(thread.key);
        }
    }
    let mut message = json!({
        "to": token,
        "title": title,
        "body": body,
        "sound": "default",
        // Lets the phone's notification service turn the glance into a
        // message from the teammate, with their picture.
        "mutableContent": true,
    });
    if let Some(waiting) = waiting {
        message["categoryId"] = json!(waiting.category());
        data["requestId"] = json!(waiting.id());
        if let Waiting::Permission { options, .. } = waiting {
            data["options"] = options
                .iter()
                .map(|option| json!({ "optionId": option.option_id, "kind": option.kind }))
                .collect();
        }
    }
    message["data"] = data;
    message
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

/// The first line of a message, cut to a glance, markdown marks dropped.
pub fn glance(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let plain: String = line
        .trim_start_matches(['#', ' ', '>', '-', '*'])
        .replace(['*', '`', '_'], "");
    let mut out: String = plain.chars().take(BODY_CHARS).collect();
    if plain.chars().count() > BODY_CHARS {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{AT_THE_DESK, Push, Waiting, glance, message, now_ms};
    use crate::contract::{PermissionOption, ThreadId};
    use serde_json::json;

    #[tokio::test]
    async fn a_call_replaces_the_card_push_until_it_is_held_or_ended() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("remote.json"),
            json!({
                "desktopId":"desk", "host":"desk.local", "enabled":true,
                "grants":[{"device":{"id":"phone", "name":"Phone", "pairedAt":0,
                    "publicKey":"AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE"},
                    "push":{"token":"ExponentPushToken[phone]", "platform":"ios"}}]
            })
            .to_string(),
        )
        .unwrap();
        let desk = std::sync::Arc::new(
            crate::desk::Desk::open_with_voice_services(
                root.path(),
                std::sync::Arc::new(crate::credentials::MemoryStore::default()),
                Some(crate::voice::tests::services()),
            )
            .unwrap(),
        );
        let calls = desk.parts().voice.unwrap();
        let call = uuid::Uuid::new_v4().to_string();
        calls.start(&call, desk).unwrap();
        let push = Push::new(root.path());
        push.set_voice(&calls);
        let notify = || {
            push.notify(
                "Ada",
                "Needs you",
                "ada",
                Some(Waiting::Human {
                    action_id: "q1".into(),
                }),
            );
        };
        notify();
        assert_eq!(push.sent.lock().unwrap().len(), 0);
        calls.hold(&call, true, None).unwrap();
        notify();
        assert_eq!(push.sent.lock().unwrap().len(), 1);
        calls.hold(&call, false, None).unwrap();
        notify();
        assert_eq!(push.sent.lock().unwrap().len(), 1);
        calls.end(&call).unwrap();
        notify();
        assert_eq!(push.sent.lock().unwrap().len(), 2);
    }

    #[test]
    fn the_phone_stays_quiet_while_the_person_is_at_the_desk() {
        let scratch = tempfile::tempdir().unwrap();
        let push = Push::new(scratch.path());
        let now = now_ms();
        assert!(!push.at_the_desk(now), "no window has said anything yet");
        push.looking(true);
        assert!(push.at_the_desk(now_ms()));
        let limit = AT_THE_DESK.as_millis() as u64;
        assert!(push.at_the_desk(now + limit - 1_000));
        assert!(
            !push.at_the_desk(now + limit + 1_000),
            "a window left focused and untouched lets the phone hear again"
        );
        push.looking(false);
        assert!(!push.at_the_desk(now_ms()), "a blur ends it at once");
    }

    #[test]
    fn a_phone_hears_nothing_the_desk_is_showing_the_person() {
        let scratch = tempfile::tempdir().unwrap();
        std::fs::write(
            scratch.path().join("remote.json"),
            json!({
                "desktopId": "desk-1",
                "host": "desk.local",
                "enabled": true,
                "grants": [{
                    "device": {"id": "phone-1", "name": "Phone", "pairedAt": 0, "publicKey": "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE"},
                    "push": {"token": "ExponentPushToken[phone]", "platform": "ios"}
                }]
            })
            .to_string(),
        )
        .unwrap();
        let push = Push::new(scratch.path());
        push.looking(true);
        push.notify("Frankie", "done", "frankie", None);
        assert!(push.sent.lock().unwrap().is_empty());
        push.looking(false);
        push.notify("Frankie", "done", "frankie", None);
        let sent = push.sent.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["to"], "ExponentPushToken[phone]");
    }

    #[test]
    fn a_notice_about_the_desk_names_no_teammate_and_follows_the_same_quiet_rule() {
        let notice = message("tok", "DFAM", "Mini joined.", "desk-1", "", None, None);
        assert_eq!(notice["data"], json!({ "desktopId": "desk-1" }));
        assert!(notice["data"].get("personaId").is_none(), "{notice}");
        let scratch = tempfile::tempdir().unwrap();
        std::fs::write(
            scratch.path().join("remote.json"),
            json!({
                "desktopId": "desk-1",
                "host": "desk.local",
                "enabled": true,
                "grants": [{
                    "device": { "id": "d", "name": "Phone", "publicKey": "k", "pairedAt": 0 },
                    "push": { "token": "ExponentPushToken[phone]", "platform": "ios" },
                }],
            })
            .to_string(),
        )
        .unwrap();
        let push = Push::new(scratch.path());
        push.looking(true);
        push.notify("DFAM", "Mini joined.", "", None);
        assert!(
            push.sent.lock().unwrap().is_empty(),
            "the person is at the desk"
        );
        push.looking(false);
        push.notify("DFAM", "Mini joined.", "", None);
        let sent = push.sent.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["data"], json!({ "desktopId": "desk-1" }));
    }

    #[test]
    fn a_glance_is_the_first_line_plain_and_short() {
        assert_eq!(
            glance("**done** — see `main.rs`\n\nmore"),
            "done — see main.rs"
        );
        assert_eq!(glance("\n\n# Harbour plan\nrest"), "Harbour plan");
        let long = "x".repeat(200);
        let cut = glance(&long);
        assert_eq!(cut.chars().count(), 141);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn a_reply_is_mutable_and_names_no_card() {
        let reply = message("tok", "Frankie", "done", "desk-1", "frankie", None, None);
        assert_eq!(reply["mutableContent"], true);
        assert!(reply.get("categoryId").is_none(), "{reply}");
        assert_eq!(
            reply["data"],
            json!({ "desktopId": "desk-1", "personaId": "frankie" })
        );
    }

    #[test]
    fn a_waiting_card_names_its_kind_and_the_request_the_answer_names() {
        let option = |id: &str, kind: &str| PermissionOption {
            option_id: id.to_string(),
            name: format!("Say {id}"),
            kind: Some(kind.to_string()),
        };
        let permission = Waiting::Permission {
            request_id: "req-7".to_string(),
            options: vec![option("yes", "allow_once"), option("no", "reject_once")],
        };
        let push = message(
            "tok",
            "Frankie needs you",
            "Run it?",
            "desk-1",
            "frankie",
            None,
            Some(&permission),
        );
        assert_eq!(push["mutableContent"], true);
        assert_eq!(push["categoryId"], "permission");
        assert_eq!(push["data"]["requestId"], "req-7");
        assert_eq!(push["data"]["personaId"], "frankie");
        assert_eq!(
            push["data"]["options"],
            json!([
                { "optionId": "yes", "kind": "allow_once" },
                { "optionId": "no", "kind": "reject_once" },
            ])
        );

        let human = Waiting::Human {
            action_id: "act-1".to_string(),
        };
        let push = message("tok", "t", "b", "desk-1", "frankie", None, Some(&human));
        assert_eq!(push["categoryId"], "human_action");
        assert_eq!(push["data"]["requestId"], "act-1");
        assert!(push["data"].get("options").is_none());

        let passkey = Waiting::Passkey {
            ask_id: "ask-2".to_string(),
        };
        let push = message("tok", "t", "b", "desk-1", "frankie", None, Some(&passkey));
        assert_eq!(push["categoryId"], "passkey_ask");
        assert_eq!(push["data"]["requestId"], "ask-2");
    }

    #[test]
    fn a_card_from_a_side_thread_names_the_thread_to_answer_in() {
        let waiting = Waiting::Permission {
            request_id: "req-9".to_string(),
            options: Vec::new(),
        };
        let push = message(
            "tok",
            "Frankie needs you",
            "Run it?",
            "desk-1",
            "frankie",
            Some(&ThreadId::side("side-3")),
            Some(&waiting),
        );
        assert_eq!(push["data"]["sideId"], "side-3");
        assert_eq!(
            push["data"]["thread"],
            json!({"kind": "side", "key": "side-3"})
        );
        assert_eq!(push["data"]["requestId"], "req-9");
    }

    #[test]
    fn a_card_from_a_job_names_the_jobs_thread_so_a_tap_opens_it() {
        let human = Waiting::Human {
            action_id: "act-4".to_string(),
        };
        let push = message(
            "tok",
            "Frankie needs you",
            "Sign in?",
            "desk-1",
            "frankie",
            Some(&ThreadId::job("sweep")),
            Some(&human),
        );
        assert_eq!(
            push["data"]["thread"],
            json!({"kind": "job", "key": "sweep"})
        );
        assert!(push["data"].get("sideId").is_none(), "{push}");
        let home = message(
            "tok",
            "Frankie needs you",
            "Sign in?",
            "desk-1",
            "frankie",
            Some(&ThreadId::dm("frankie")),
            Some(&human),
        );
        assert!(home["data"].get("thread").is_none(), "{home}");
    }
}

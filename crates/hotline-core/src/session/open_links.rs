//! `open_link`: a web link opened in the person's own browser on this desk.
//! While the person is at this desk's desktop app it opens at once. Away
//! from it (their phone, another desk's window) they cannot see this screen,
//! so the desk asks first on a yes-or-no card on every window and phone of
//! theirs, and opens the link itself on their Yes.

use super::asking::{Approves, Question};
use super::*;

/// How long an open-link card stays up: a page opened hours after it was
/// asked for is one nobody is waiting on.
const OPEN_LINK_HOURS: u32 = 1;

/// The longest link a card shows whole; past it the card shows its start,
/// and the host it names first is still the whole host.
const SHOWN_LINK_CHARS: usize = 380;

impl Room {
    /// The `open_link` tool in a teammate's own conversation: at once when
    /// the person's last line came from the desktop app on this desk, else
    /// on their Yes to a card.
    pub async fn open_link(
        &self,
        persona_id: &str,
        link: &str,
        browser: Option<&str>,
        home: &ThreadId,
        capability: Option<CapabilityLease>,
    ) -> Result<String, String> {
        let link = web_link(link)?;
        let session = self.session(persona_id)?;
        let here = at_this_desk(
            self.tape(&session.persona_id)
                .iter()
                .rev()
                .find(|event| event["kind"] == "user" && event.get("scheduled").is_none()),
        );
        self.open_or_ask(persona_id, link, browser, here, home, capability)
            .await
    }

    /// [`Room::open_link`] in a work thread, judged by the person's last line
    /// in that thread. A thread the person never wrote in asks.
    pub(crate) async fn open_link_side(
        &self,
        side_id: &str,
        link: &str,
        browser: Option<&str>,
        home: &ThreadId,
        capability: Option<CapabilityLease>,
    ) -> Result<String, String> {
        let link = web_link(link)?;
        let side = self.live_side(side_id)?;
        let here = at_this_desk(
            self.log
                .load(&StreamId::of_thread(&self.work_thread(side_id)).expect("work has a stream"))
                .iter()
                .rev()
                .find(|event| event["kind"] == "user"),
        );
        self.open_or_ask(&side.persona_id, link, browser, here, home, capability)
            .await
    }

    async fn open_or_ask(
        &self,
        persona_id: &str,
        link: url::Url,
        browser: Option<&str>,
        here: bool,
        home: &ThreadId,
        capability: Option<CapabilityLease>,
    ) -> Result<String, String> {
        if here {
            return open_in_browser(link.as_str(), browser).await;
        }
        let capability = capability.ok_or("This link has no live session lease.")?;
        capability.check()?;
        let browser = browser
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        if browser
            .as_ref()
            .is_some_and(|name| name.chars().count() > 60)
        {
            return Err("Name the browser as the person did, in a word or two.".into());
        }
        let reason = card_words(&link, browser.as_deref(), &crate::remote::desktop_name());
        let asked = self.ask_card(
            persona_id,
            &reason,
            home,
            Some(OPEN_LINK_HOURS),
            Some(Question {
                capability,
                approves: Some(Approves::OpenLink {
                    link: link.to_string(),
                    browser,
                }),
            }),
        )?;
        Ok(format!(
            "The person is away from this desk, so nothing is open yet. {asked} On their Yes the desk opens the link by itself and you are told how it went; do not open it any other way meanwhile."
        ))
    }

    /// Called under the card-answer lock, so a second answer or a withdrawal
    /// cannot race it. On a Yes, the link and browser the card showed, once
    /// the session that asked is still current and the card has not expired;
    /// on anything else, nothing to open.
    pub(super) fn settle_open_link(
        &self,
        action_id: &str,
        status: HumanActionStatus,
        expires_at: Option<i64>,
    ) -> Result<Option<(String, Option<String>)>, String> {
        if status != HumanActionStatus::Done {
            return Ok(None);
        }
        let questions = lock(&self.voice_questions);
        let question = questions
            .get(action_id)
            .ok_or("This link no longer has a live session. Ask again.")?;
        let Some(Approves::OpenLink { link, browser }) = &question.approves else {
            return Err("This card cannot open a link.".into());
        };
        question.capability.check()?;
        if expires_at.is_none_or(|expires| expires <= now_ms()) {
            return Err("This link has expired. Ask again.".into());
        }
        Ok(Some((link.clone(), browser.clone())))
    }

    /// Opens the link the person said Yes to, then tells the teammate that
    /// asked how it went, where the card was raised.
    pub(super) fn open_and_tell(
        self: &Arc<Self>,
        persona_id: &str,
        action_id: &str,
        reason: &str,
        (link, browser): (String, Option<String>),
        note: Option<String>,
        home: ThreadId,
    ) {
        let room = self.clone();
        let persona_id = persona_id.to_string();
        let action_id = action_id.to_string();
        let reason = reason.to_string();
        tokio::spawn(async move {
            let opened = match open_in_browser(&link, browser.as_deref()).await {
                Ok(opened) => format!("Hotline then opened the link. {opened}"),
                Err(error) => format!("Hotline tried to open the link and nothing opened: {error}"),
            };
            let told = match note {
                Some(note) => format!("{opened}\n\n{note}"),
                None => opened,
            };
            let status = HumanActionStatus::Done;
            if let Err(error) = room
                .hand_over_answer(&persona_id, &action_id, &reason, status, Some(told), home)
                .await
            {
                eprintln!("{persona_id}'s opened link could not be told: {error}");
            }
        });
    }
}

/// Only a full http or https link is ever handed to the system's opener.
fn web_link(link: &str) -> Result<url::Url, String> {
    url::Url::parse(link.trim())
        .ok()
        .filter(|link| matches!(link.scheme(), "http" | "https"))
        .ok_or_else(|| "open_link needs a full http or https link.".to_string())
}

/// Whether the person's last line came from the desktop app on this desk:
/// another desk's window carries that desk's name.
fn at_this_desk(line: Option<&Value>) -> bool {
    line.is_some_and(|line| {
        line.get("client").and_then(Value::as_str) == Some("desktop")
            && line.get("clientDesk").is_none()
    })
}

/// What the card asks: the host first, then the browser and the desk, then
/// the link itself.
fn card_words(link: &url::Url, browser: Option<&str>, desk: &str) -> String {
    let host = link.host_str().unwrap_or_default();
    let browser = browser.map_or_else(|| "your default browser".to_string(), str::to_string);
    let mut shown: String = link.as_str().chars().take(SHOWN_LINK_CHARS).collect();
    if shown.len() < link.as_str().len() {
        shown.push('…');
    }
    format!("Open {host} in {browser} on {desk}? {shown}")
}

//! "Teammates on other desks can work here": one setting on this desk,
//! and the card it raises while it says Ask every time.
//!
//! The setting is Always allow, Ask every time or Never allow, and a
//! desktop starts on Ask every time. Never allow: the desk does not list
//! itself, and a request gets one sentence. Ask every time: every
//! operation waits on a card the person answers Deny, Allow once or Always
//! allow, and Always allow on the card is this same setting, changed.
//! Always allow: any teammate on any other desk of the Space works here
//! with no card. The setting is saved here alone, outside backups and the
//! room log.
//!
//! Nothing a link carries reaches the functions that change this state. A
//! peer's frame can join the queue for a card and wait; the setting and
//! the answer are changed only by this desk's own wire.
use super::*;
use crate::contract::{DeskAnswer, DeskAsk, DeskMode, Reach};
use crate::hands::WORK_OFF;
use crate::session::now_ms;
use std::collections::VecDeque;

const FILE: &str = "desk-work.json";
/// How many operations one teammate may have waiting on its card.
const WAITING: usize = 8;
/// After a Deny or a card nobody answered, how long that teammate's next
/// ask is refused with no card and no push.
const COOLING: Duration = Duration::from_secs(60);
/// The least time between two pushes about one teammate.
const PUSH_FLOOR: Duration = Duration::from_secs(30);
const ALWAYS_HERE: &str = "Always allow is answered on that computer or from your own phone.";
const NOT_ITS_OWN: &str = "A desk does not answer its own teammate's ask. Answer on the computer it wants to work on, or from your own phone.";
const UNREADABLE: &str = "This computer's setting for teammates on other desks could not be read.";

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    mode: DeskMode,
}

/// What a waiting operation is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    Allow,
    Deny,
    /// The setting became Never allow.
    Off,
    /// The teammate left its desk's roster.
    Left,
}

struct Waiter {
    view: DeskAsk,
    binding: Binding,
    /// Set when this operation becomes the one the card shows, so a card
    /// has its whole five minutes however long it queued.
    window: Option<ConsentWindow>,
    answer: oneshot::Sender<Verdict>,
}

#[derive(Default)]
pub(super) struct Work {
    saved: Option<Saved>,
    /// The operations waiting for an answer, by the asking teammate's id
    /// for this desk ([`id`]). The first of each is that teammate's card.
    asks: HashMap<String, VecDeque<Waiter>>,
    watch: tokio::sync::watch::Sender<Vec<DeskAsk>>,
    /// Until when a teammate that was denied, or not answered, raises no
    /// card. Kept in memory: a restart forgets it, and so asks again.
    cooling: HashMap<String, std::time::Instant>,
    /// When the phones were last told about each teammate.
    pushed: HashMap<String, std::time::Instant>,
    #[cfg(test)]
    home: Option<PathBuf>,
    /// Runs between an operation being let through and its start.
    #[cfg(test)]
    pub(super) admitted: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// The id a teammate's operations are journaled and listed under on this
/// desk. It follows the binding, so a new admission of either desk gives a
/// new id and the old one matches nothing.
pub(super) fn id(binding: &Binding, who: &str) -> String {
    let key = json!(["desk-work", binding, who]).to_string();
    Uuid::new_v5(&Uuid::NAMESPACE_OID, key.as_bytes()).to_string()
}

/// What this desk calls a teammate on a linked desk, and that desk.
pub(super) fn names(log: &crate::log::Log, desk: &str, who: &str) -> (String, String) {
    let Some(record) = linked::confirmed_record(log, desk) else {
        return (who.to_string(), desk.to_string());
    };
    let name = record
        .teammates
        .iter()
        .find(|known| known.persona_id == who)
        .map_or_else(|| who.to_string(), |known| known.name.clone());
    (name, record.shown())
}

impl Work {
    /// The saved setting. No file yet is the default, Ask every time. A
    /// file that does not read as a setting is Never allow, the one answer
    /// that cannot let anything through, until the person picks again.
    fn load(&mut self, root: &Path) -> Result<DeskMode, String> {
        if self.saved.is_none() {
            let saved = match crate::credentials::private_read(&root.join(FILE)) {
                Ok(file) => serde_json::from_reader(file).unwrap_or(Saved {
                    mode: DeskMode::Never,
                }),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Saved::default(),
                Err(_) => return Err(UNREADABLE.into()),
            };
            self.saved = Some(saved);
        }
        self.saved
            .map(|saved| saved.mode)
            .ok_or_else(|| UNREADABLE.into())
    }

    fn save(&mut self, root: &Path, mode: DeskMode) -> Result<(), String> {
        let saved = Saved { mode };
        let contents = serde_json::to_vec(&saved).map_err(message)?;
        atomic_write(&root.join(FILE), &contents).map_err(message)?;
        self.saved = Some(saved);
        Ok(())
    }

    /// One card a teammate: its first waiting operation, and how many more
    /// wait behind it. Oldest first, so a new card never takes the place of
    /// the one the person is about to answer.
    fn cards(&self) -> Vec<DeskAsk> {
        let mut cards: Vec<DeskAsk> = self
            .asks
            .values()
            .filter_map(|queue| {
                let mut card = queue.front()?.view.clone();
                card.more = u32::try_from(queue.len() - 1).unwrap_or(u32::MAX);
                Some(card)
            })
            .collect();
        cards.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
        cards
    }

    fn publish(&self) {
        self.watch.send_replace(self.cards());
    }

    /// Gives the first waiting operation its five minutes, if it has none yet.
    fn promote(&mut self, work: &str) {
        match self.asks.get_mut(work) {
            Some(queue) if queue.is_empty() => {
                self.asks.remove(work);
            }
            Some(queue) => {
                if let Some(first) = queue.front_mut()
                    && first.window.is_none()
                {
                    first.window = Some(ConsentWindow::new(execute::WORK_PAUSE));
                }
            }
            None => {}
        }
    }

    fn cool(&mut self, work: &str) {
        let now = std::time::Instant::now();
        self.cooling.retain(|_, until| *until > now);
        self.cooling.insert(work.into(), now + COOLING);
    }

    /// Whether the phones may be told about this teammate now, and notes
    /// that they were.
    fn may_push(&mut self, work: &str) -> bool {
        let now = std::time::Instant::now();
        self.pushed
            .retain(|_, at| now.duration_since(*at) < PUSH_FLOOR);
        if self.pushed.contains_key(work) {
            return false;
        }
        self.pushed.insert(work.into(), now);
        true
    }

    /// Tells everything waiting on one teammate's card the same thing.
    fn settle(&mut self, work: &str, verdict: Verdict) {
        for waiter in self.asks.remove(work).into_iter().flatten() {
            let _ = waiter.answer.send(verdict);
        }
    }

    /// Tells everything waiting on every card the same thing.
    fn settle_all(&mut self, verdict: Verdict) {
        let waiting: Vec<String> = self.asks.keys().cloned().collect();
        for work in waiting {
            self.settle(&work, verdict);
        }
    }
}

impl Access {
    /// Ends the operations running for one teammate.
    fn stop_work(&mut self, work: &str) {
        self.active.retain(|_, op| op.work != work);
    }

    /// Saves the setting and makes it true of what waits and what runs.
    /// Never allow refuses every card and ends every running operation at
    /// once. Always allow lets through what was waiting on a card.
    fn set_mode(&mut self, root: &Path, mode: DeskMode) -> Result<(), String> {
        self.work.save(root, mode)?;
        match mode {
            DeskMode::Never => {
                self.work.settle_all(Verdict::Off);
                self.active.clear();
            }
            DeskMode::Always => self.work.settle_all(Verdict::Allow),
            DeskMode::Ask => {}
        }
        self.work.publish();
        self.publish();
        Ok(())
    }
}

impl Remote {
    pub(crate) fn watch_asks(&self) -> tokio::sync::watch::Receiver<Vec<DeskAsk>> {
        lock(&self.access).work.watch.subscribe()
    }

    /// The setting as it stands: a server is never worked on, whatever a
    /// file says.
    pub(super) fn work_mode(&self) -> Result<DeskMode, String> {
        if self.served.is_some() {
            return Ok(DeskMode::Never);
        }
        lock(&self.access).work.load(&self.root)
    }

    /// Reads the setting, and sets it when `mode` is given.
    pub(crate) fn desk_work(&self, mode: Option<DeskMode>) -> Result<DeskMode, String> {
        let Some(mode) = mode else {
            return self.work_mode();
        };
        if self.served.is_some() {
            return if mode == DeskMode::Never {
                Ok(mode)
            } else {
                Err("Only a desktop lets teammates on other desks work on it.".into())
            };
        }
        let mut access = lock(&self.access);
        if access.work.load(&self.root)? != mode {
            access.set_mode(&self.root, mode)?;
        }
        Ok(mode)
    }

    /// The person's answer to the card `ask`, from this desk's own window
    /// or the owner's phone. It must be the operation the card shows now,
    /// inside its five minutes: an answer never reaches an operation the
    /// person did not see.
    pub(crate) fn answer_work(&self, ask: &str, answer: DeskAnswer) -> Result<(), String> {
        self.answer_work_as(ask, answer, None)
    }

    /// The same answer from a desktop paired as owner, which is another
    /// computer: `desktop` is that pairing's key, when it has one. It may
    /// say no or allow the one thing shown. It does not change the
    /// setting, which Always allow would, and it answers nothing its own
    /// teammate asked: the asking desk is often exactly such a paired
    /// desktop, and a desk must not be able to allow itself.
    pub(crate) fn answer_work_as(
        &self,
        ask: &str,
        answer: DeskAnswer,
        desktop: Option<Option<&str>>,
    ) -> Result<(), String> {
        if let Some(key) = desktop {
            if answer == DeskAnswer::Always {
                return Err(ALWAYS_HERE.into());
            }
            let asking = lock(&self.access)
                .work
                .cards()
                .into_iter()
                .find(|card| card.id == ask)
                .map(|card| card.desk_id)
                .ok_or(MISSING)?;
            let theirs = linked::confirmed_record(&self.agents()?.log, &asking)
                .and_then(|record| record.key);
            if key.is_none() || theirs.is_none() || key == theirs.as_deref() {
                return Err(NOT_ITS_OWN.into());
            }
        }
        let mut access = lock(&self.access);
        let shown = |queue: &VecDeque<Waiter>| {
            queue
                .front()
                .is_some_and(|w| w.view.id == ask && w.window.is_some_and(|open| !open.expired()))
        };
        let work = access
            .work
            .asks
            .iter()
            .find(|(_, queue)| shown(queue))
            .map(|(work, _)| work.clone())
            .ok_or(MISSING)?;
        match answer {
            DeskAnswer::Deny => {
                access.work.settle(&work, Verdict::Deny);
                access.work.cool(&work);
            }
            DeskAnswer::Once => {
                let first = access
                    .work
                    .asks
                    .get_mut(&work)
                    .and_then(VecDeque::pop_front)
                    .ok_or(MISSING)?;
                let _ = first.answer.send(Verdict::Allow);
                access.work.promote(&work);
            }
            // The card's third key is the setting itself.
            DeskAnswer::Always => {
                if access.work.load(&self.root)? != DeskMode::Ask {
                    return Err(MISSING.into());
                }
                return access.set_mode(&self.root, DeskMode::Always);
            }
        }
        access.work.publish();
        Ok(())
    }

    /// A linked desk published its teammates. What a teammate that is no
    /// longer among them has waiting on a card is told it left, and what
    /// it has running ends. Only a roster read under the binding counts,
    /// so a desk whose communications are off, or that is not this
    /// Space's member, ends nothing.
    pub(in crate::remote) fn work_roster(&self, desk: &str, key: &str, root: &str) {
        let concerned = |access: &Access| {
            access
                .work
                .asks
                .values()
                .any(|queue| queue.front().is_some_and(|w| w.view.desk_id == desk))
        };
        if !concerned(&lock(&self.access)) {
            return;
        }
        let Some(binding) = self.desk_binding(desk, key, root) else {
            return;
        };
        let Some(rows) = self
            .link_registry()
            .ok()
            .and_then(|links| links.roster(desk))
        else {
            return;
        };
        let here = |who: &str| rows.iter().any(|row| row.persona_id == who);
        let mut access = lock(&self.access);
        let gone: Vec<String> = access
            .work
            .asks
            .iter()
            .filter(|(_, queue)| {
                queue.front().is_some_and(|w| {
                    w.view.desk_id == desk && w.binding == binding && !here(&w.view.persona_id)
                })
            })
            .map(|(work, _)| work.clone())
            .collect();
        if gone.is_empty() {
            return;
        }
        for work in gone {
            access.work.settle(&work, Verdict::Left);
            access.stop_work(&work);
        }
        access.work.publish();
        access.publish();
    }

    /// The asking desk's roster as it would be without one teammate, read
    /// under the binding this desk has with it now.
    #[cfg(test)]
    pub(in crate::remote) fn roster_without(&self, desk: &str, who: &str) {
        let binding = self.standing_binding(desk).unwrap();
        let links = self.link_registry().unwrap();
        let mut rows = links.roster(desk).unwrap();
        rows.retain(|row| row.persona_id != who);
        let features = [linked::DESK_MCP, linked::DESK_WORK, linked::DESK_REACH]
            .map(String::from)
            .to_vec();
        links.set_roster(desk, rows, features, Some(LinkSide::On));
        self.work_roster(desk, &binding.key, &binding.root);
    }

    /// The folder a teammate on another desk works in here while its Whole
    /// machine is off: where this desk keeps its own teammates' workspaces,
    /// `<data>/workspaces`, under the teammate's id qualified by its desk
    /// (`desk/teammate`) made one folder name as a local teammate's id is
    /// (`paths::default_workspace`), so `/` is spelled `%2F`. A local
    /// teammate's id never holds `/` or `%`, so no local workspace is ever
    /// this folder; the name stays the same across a new admission of
    /// either desk, so what the teammate left there is there next time;
    /// and two teammates, or one name on two desks, have two folders. It is
    /// made when the first operation runs, not when it is asked.
    pub(in crate::remote) fn work_folder(&self, desk: &str, who: &str) -> PathBuf {
        crate::paths::default_workspace(&self.root, &crate::paths::qualified(desk, who))
    }

    /// Where a command starts and what file paths are relative to: the
    /// home folder of the user this desk runs as.
    pub(super) fn work_home(&self) -> Result<PathBuf, String> {
        #[cfg(test)]
        if let Some(home) = lock(&self.access).work.home.clone() {
            return Ok(home);
        }
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .and_then(|home| dunce::canonicalize(home).ok())
            .ok_or_else(|| "This desk has no home folder.".to_string())
    }

    #[cfg(test)]
    pub(in crate::remote) fn set_work_home(&self, home: &Path) {
        lock(&self.access).work.home = Some(dunce::canonicalize(home).unwrap());
    }

    /// As if the minute after a Deny or an unanswered card had passed.
    #[cfg(test)]
    pub(in crate::remote) fn a_minute_later(&self) {
        let mut access = lock(&self.access);
        access.work.cooling.clear();
        access.work.pushed.clear();
    }

    /// Runs `then` between an operation being let through and its start.
    #[cfg(test)]
    pub(in crate::remote) fn when_admitted(&self, then: impl Fn() + Send + Sync + 'static) {
        lock(&self.access).work.admitted = Some(Arc::new(then));
    }

    #[cfg(test)]
    pub(in crate::remote) fn sleep_through_ask(&self, ask: &str) {
        for queue in lock(&self.access).work.asks.values_mut() {
            if let Some(first) = queue.front_mut().filter(|w| w.view.id == ask)
                && let Some(window) = first.window.as_mut()
            {
                window.simulate_sleep();
            }
        }
    }
}

/// Takes a waiting operation off its card when its request ends, however
/// it ends: answered, cancelled, timed out or its link closed.
struct Asking<'a> {
    remote: &'a Remote,
    work: String,
    id: String,
}

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        let mut access = lock(&self.remote.access);
        let Some(queue) = access.work.asks.get_mut(&self.work) else {
            return;
        };
        let before = queue.len();
        queue.retain(|w| w.view.id != self.id);
        if queue.len() != before {
            access.work.promote(&self.work);
            access.work.publish();
        }
    }
}

impl ProjectChannel {
    /// The setting for a desk that knows how to ask: Never allow for one
    /// that does not.
    pub(super) fn work_mode(&self, desk: &str) -> DeskMode {
        if !self.takes_work(desk) {
            return DeskMode::Never;
        }
        self.remote.work_mode().unwrap_or(DeskMode::Never)
    }

    pub(super) fn takes_work(&self, desk: &str) -> bool {
        self.remote
            .link_registry()
            .is_ok_and(|links| links.takes(desk, linked::DESK_WORK) == Some(true))
    }

    /// Returns once this operation may run: at once, with `false`, while
    /// the setting is Always allow; otherwise, with `true`, when the
    /// person allows its card. Everything else is a refusal in one fixed
    /// sentence. The card says the teammate's `reach` and shows `folder`,
    /// its own folder, where a walled call starts.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one fact the card shows or the wait is bound to"
    )]
    pub(super) async fn permit(
        &self,
        desk: &str,
        who: &str,
        binding: &Binding,
        id: &str,
        call: &hands::Call,
        reach: Reach,
        folder: Option<&str>,
    ) -> Result<bool, String> {
        let work = self::id(binding, who);
        let (mut answer, _asking, card) = {
            match self.work_mode(desk) {
                DeskMode::Never => return Err(WORK_OFF.into()),
                DeskMode::Always => return Ok(false),
                DeskMode::Ask => {}
            }
            let mut access = lock(&self.remote.access);
            if access
                .work
                .cooling
                .get(&work)
                .is_some_and(|until| *until > std::time::Instant::now())
            {
                return Err(hands::WORK_COOLING.into());
            }
            let queue = access.work.asks.entry(work.clone()).or_default();
            if queue.len() >= WAITING || queue.iter().any(|w| w.view.id == id) {
                return Err(BUSY.into());
            }
            let first = queue.is_empty();
            let (name, desk_name) = names(&self.remote.agents()?.log, desk, who);
            let (tx, rx) = oneshot::channel();
            let shown = call.shown(folder);
            let view = DeskAsk {
                id: id.into(),
                desk_id: desk.into(),
                persona_id: who.into(),
                name,
                desk_name,
                action: call.tool.into(),
                text: shown.text,
                directory: shown.directory,
                pattern: shown.pattern,
                removed: shown.removed,
                added: shown.added,
                more: 0,
                at: now_ms(),
                reach,
            };
            let shown = view.clone();
            queue.push_back(Waiter {
                view,
                binding: binding.clone(),
                window: None,
                answer: tx,
            });
            // One push a card, and none close on the last about this teammate.
            let card = (first && access.work.may_push(&work)).then_some(shown);
            access.work.promote(&work);
            access.work.publish();
            let asking = Asking {
                remote: &self.remote,
                work: work.clone(),
                id: id.into(),
            };
            (rx, asking, card)
        };
        if let Some(card) = card {
            self.notice(&card);
        }
        loop {
            let verdict = tokio::select! {
                biased;
                () = self.route.cancelled() => return Err(DENIED.into()),
                () = self.cancel.cancelled() => return Err(DENIED.into()),
                verdict = &mut answer => verdict.unwrap_or(Verdict::Off),
                () = tokio::time::sleep(Duration::from_millis(250)) => {
                    if self.unanswered(&work, id) {
                        lock(&self.remote.access).work.cool(&work);
                        return Err(hands::WORK_UNANSWERED.into());
                    }
                    continue;
                }
            };
            return match verdict {
                Verdict::Allow => Ok(true),
                Verdict::Deny => Err(hands::WORK_DENIED.into()),
                Verdict::Off => Err(WORK_OFF.into()),
                Verdict::Left => Err(hands::WORK_LEFT.into()),
            };
        }
    }

    /// Whether this operation's card ran out of time. Checked by both
    /// clocks, so a desk that slept through its wait is not answered late.
    fn unanswered(&self, work: &str, id: &str) -> bool {
        lock(&self.remote.access)
            .work
            .asks
            .get(work)
            .and_then(VecDeque::front)
            .is_some_and(|w| w.view.id == id && w.window.is_some_and(ConsentWindow::expired))
    }

    /// Tells the owner's phones that a card is waiting. Not sent while the
    /// person is at this desk, as for any other notice.
    fn notice(&self, card: &DeskAsk) {
        if let Ok(agents) = self.remote.agents() {
            agents.room.desk_notice(
                &format!("{} on {}", card.name, card.desk_name),
                &match card.reach {
                    Reach::Workspace => {
                        format!("Wants to work in its own folder on {}.", desktop_name())
                    }
                    Reach::Machine => format!("Wants to work anywhere on {}.", desktop_name()),
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_phones_are_told_once_about_a_teammate_until_the_floor_has_passed() {
        let mut work = Work::default();
        assert!(work.may_push("bob"));
        assert!(!work.may_push("bob"));
        assert!(work.may_push("ada"));
        let long_ago = std::time::Instant::now().checked_sub(PUSH_FLOOR).unwrap();
        work.pushed.insert("bob".into(), long_ago);
        assert!(work.may_push("bob"));
        assert!(!work.may_push("bob"));
    }

    #[test]
    fn a_desktop_starts_on_ask_and_a_file_that_is_no_setting_reads_as_never() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(Work::default().load(tmp.path()).unwrap(), DeskMode::Ask);
        let mut work = Work::default();
        work.save(tmp.path(), DeskMode::Always).unwrap();
        assert_eq!(Work::default().load(tmp.path()).unwrap(), DeskMode::Always);
        atomic_write(&tmp.path().join(FILE), br#"{"allowed":true,"always":[]}"#).unwrap();
        assert_eq!(Work::default().load(tmp.path()).unwrap(), DeskMode::Never);
    }
}

//! "Let teammates on other desks work here": one switch on this desk, and
//! one card the first time a teammate asks.
//!
//! The switch is off until the person turns it on. While it is on, a
//! teammate on another desk of the Space asks by using the tool. Its first
//! ask raises a card, and the person answers Deny, Allow once or Always
//! allow. Always allow is saved here alone, outside backups and the room
//! log, bound as a folder grant is: the Space, its root, both admissions,
//! the other desk's key and this desk. Re-adding the same keys makes a new
//! admission, so a saved answer grants nothing afterwards.
//!
//! Nothing a link carries reaches the functions that change this state. A
//! peer's frame can join the queue for a card and wait; the switch, the
//! answer and the list are changed only by this desk's own wire.
use super::*;
use crate::contract::{DeskAlways, DeskAnswer, DeskAsk};
use crate::hands::WORK_OFF;
use crate::session::now_ms;
use std::collections::VecDeque;

const FILE: &str = "desk-work.json";
/// How many operations one teammate may have waiting on its card.
const WAITING: usize = 8;
const ALWAYS_MAX: usize = 128;
/// After a Deny or a card nobody answered, how long that teammate's next
/// ask is refused with no card and no push.
const COOLING: Duration = Duration::from_secs(60);
/// The least time between two pushes about one teammate.
const PUSH_FLOOR: Duration = Duration::from_secs(30);
const ALWAYS_HERE: &str = "Always allow is answered on that computer or from your own phone.";
const NOT_ITS_OWN: &str = "A desk does not answer its own teammate's ask. Answer on the computer it wants to work on, or from your own phone.";
const UNREADABLE: &str = "The list of teammates allowed to work here could not be read.";

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    allowed: bool,
    always: Vec<SavedAlways>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedAlways {
    binding: Binding,
    view: DeskAlways,
}

/// What a waiting operation is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    Allow,
    Deny,
    /// The switch was turned off.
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

/// The id a teammate's whole-computer operations are journaled and listed
/// under on this desk. It follows the binding, so a new admission of either
/// desk gives a new id and the old one matches nothing.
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
    fn load(&mut self, root: &Path) -> Result<&mut Saved, String> {
        if self.saved.is_none() {
            let saved = match crate::credentials::private_read(&root.join(FILE)) {
                Ok(file) => serde_json::from_reader(file).map_err(|_| UNREADABLE)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => Saved::default(),
                Err(_) => return Err(UNREADABLE.into()),
            };
            self.saved = Some(saved);
        }
        self.saved.as_mut().ok_or_else(|| UNREADABLE.into())
    }

    fn save(&mut self, root: &Path, saved: Saved) -> Result<(), String> {
        let contents = serde_json::to_vec(&saved).map_err(message)?;
        atomic_write(&root.join(FILE), &contents).map_err(message)?;
        self.saved = Some(saved);
        Ok(())
    }

    /// The switch, and the Always allowed teammates `current` still holds.
    pub(super) fn shown(
        &mut self,
        root: &Path,
        current: impl Fn(&Binding, &str) -> bool,
    ) -> Result<(bool, Vec<DeskAlways>), String> {
        let saved = self.load(root)?;
        let always = saved
            .always
            .iter()
            .filter(|a| current(&a.binding, &a.view.desk_id))
            .map(|a| a.view.clone())
            .collect();
        Ok((saved.allowed, always))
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
}

impl Access {
    /// Ends the operations running for one teammate under the switch.
    fn stop_work(&mut self, work: &str) {
        self.active
            .retain(|_, op| !(op.work && op.view.grant == work));
    }

    /// Removes an Always allowed teammate by its row's id. False when `id`
    /// names none, so the caller can look among the folder grants.
    pub(super) fn forget_always(&mut self, root: &Path, id: &str) -> Result<bool, String> {
        let mut saved = self.work.load(root)?.clone();
        let Some(at) = saved.always.iter().position(|a| a.view.id == id) else {
            return Ok(false);
        };
        let gone = saved.always.remove(at);
        self.work.save(root, saved)?;
        self.stop_work(&self::id(&gone.binding, &gone.view.persona_id));
        self.publish();
        Ok(true)
    }
}

impl Remote {
    pub(crate) fn watch_asks(&self) -> tokio::sync::watch::Receiver<Vec<DeskAsk>> {
        lock(&self.access).work.watch.subscribe()
    }

    /// Reads the switch, and sets it when `allowed` is given. Off ends
    /// every card and every operation running under it at once, and keeps
    /// the Always allowed list for when it is turned on again.
    pub(crate) fn desk_work(&self, allowed: Option<bool>) -> Result<bool, String> {
        let mut access = lock(&self.access);
        let Some(allowed) = allowed else {
            return Ok(access.work.load(&self.root)?.allowed);
        };
        if allowed && self.served.is_some() {
            return Err("Only a desktop lets teammates on other desks work on it.".into());
        }
        let mut saved = access.work.load(&self.root)?.clone();
        if saved.allowed == allowed {
            return Ok(allowed);
        }
        saved.allowed = allowed;
        access.work.save(&self.root, saved)?;
        if !allowed {
            let waiting: Vec<String> = access.work.asks.keys().cloned().collect();
            for work in waiting {
                access.work.settle(&work, Verdict::Off);
            }
            access.active.retain(|_, op| !op.work);
            access.work.publish();
            access.publish();
        }
        Ok(allowed)
    }

    /// The person's answer to the card `ask`. It must be the operation the
    /// card shows now, inside its five minutes: an answer never reaches an
    /// operation the person did not see.
    pub(crate) fn answer_work(&self, ask: &str, answer: DeskAnswer) -> Result<(), String> {
        self.answer_work_as(ask, answer, None)
    }

    /// The same answer from a desktop paired as owner, which is another
    /// computer: `desktop` is that pairing's key, when it has one. It may
    /// say no or allow the one thing shown. It makes no standing grant,
    /// and it answers nothing its own teammate asked: the asking desk is
    /// often exactly such a paired desktop, and a desk must not be able to
    /// allow itself.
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
            DeskAnswer::Always => {
                let first = access.work.asks.get(&work).and_then(VecDeque::front);
                let (binding, card) = first
                    .map(|w| (w.binding.clone(), w.view.clone()))
                    .ok_or(MISSING)?;
                let mut saved = access.work.load(&self.root)?.clone();
                if !saved.allowed {
                    return Err(MISSING.into());
                }
                saved.always.retain(|a| {
                    a.view.desk_id != card.desk_id || a.view.persona_id != card.persona_id
                });
                if saved.always.len() >= ALWAYS_MAX {
                    return Err(
                        "Remove a teammate from Always allowed before adding another.".into(),
                    );
                }
                saved.always.push(SavedAlways {
                    binding,
                    view: DeskAlways {
                        id: Uuid::new_v4().to_string(),
                        desk_id: card.desk_id,
                        persona_id: card.persona_id,
                        name: card.name,
                        desk_name: card.desk_name,
                    },
                });
                access.work.save(&self.root, saved)?;
                access.work.settle(&work, Verdict::Allow);
            }
        }
        access.work.publish();
        Ok(())
    }

    /// A linked desk published its teammates. A teammate that is no longer
    /// among them loses its Always allowed row for good, so coming back
    /// under the same id asks again, and what it has waiting on a card is
    /// told it left. Only a roster read under the binding counts, so a desk
    /// whose communications are off, or that is not this Space's member,
    /// ends nothing.
    pub(in crate::remote) fn work_roster(&self, desk: &str, key: &str, root: &str) {
        let concerned = |access: &mut Access| {
            access
                .work
                .asks
                .values()
                .any(|queue| queue.front().is_some_and(|w| w.view.desk_id == desk))
                || access
                    .work
                    .load(&self.root)
                    .is_ok_and(|saved| saved.always.iter().any(|a| a.view.desk_id == desk))
        };
        if !concerned(&mut lock(&self.access)) {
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
        let Ok(saved) = access.work.load(&self.root) else {
            return;
        };
        let mut saved = saved.clone();
        let left = |a: &SavedAlways| {
            a.view.desk_id == desk && a.binding == binding && !here(&a.view.persona_id)
        };
        let mut gone: Vec<String> = saved
            .always
            .iter()
            .filter(|a| left(a))
            .map(|a| id(&a.binding, &a.view.persona_id))
            .collect();
        if !gone.is_empty() {
            saved.always.retain(|a| !left(a));
            if access.work.save(&self.root, saved).is_err() {
                return;
            }
        }
        gone.extend(
            access
                .work
                .asks
                .iter()
                .filter(|(_, queue)| {
                    queue.front().is_some_and(|w| {
                        w.view.desk_id == desk && w.binding == binding && !here(&w.view.persona_id)
                    })
                })
                .map(|(work, _)| work.clone()),
        );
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
        let features = [linked::DESK_MCP, linked::DESK_WORK]
            .map(String::from)
            .to_vec();
        links.set_roster(desk, rows, features, Some(LinkSide::On));
        self.work_roster(desk, &binding.key, &binding.root);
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
            .ok_or_else(|| "This desk has no home folder to work in.".to_string())
    }

    #[cfg(test)]
    pub(in crate::remote) fn set_work_home(&self, home: &Path) {
        lock(&self.access).work.home = Some(dunce::canonicalize(home).unwrap());
    }

    /// Rewrites every saved row as one made under the asking desk's
    /// previous admission, which is what a row is after that desk was
    /// removed from the Space and added again.
    #[cfg(test)]
    pub(in crate::remote) fn readmit_always(&self) {
        let mut access = lock(&self.access);
        let mut saved = access.work.load(&self.root).unwrap().clone();
        for row in &mut saved.always {
            row.binding.admission = "an-earlier-admission".into();
        }
        access.work.save(&self.root, saved).unwrap();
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
    /// Whether this desk lets teammates on other desks work here, and the
    /// asking desk knows how to ask.
    pub(super) fn work_allowed(&self, desk: &str) -> bool {
        self.takes_work(desk)
            && lock(&self.remote.access)
                .work
                .load(&self.remote.root)
                .is_ok_and(|saved| saved.allowed)
    }

    pub(super) fn takes_work(&self, desk: &str) -> bool {
        self.remote
            .link_registry()
            .is_ok_and(|links| links.takes(desk, linked::DESK_WORK) == Some(true))
    }

    /// Whether the person's Always allow for this teammate still stands.
    pub(super) fn always(&self, desk: &str, who: &str, binding: &Binding) -> bool {
        lock(&self.remote.access)
            .work
            .load(&self.remote.root)
            .is_ok_and(|saved| {
                saved.always.iter().any(|a| {
                    a.binding == *binding && a.view.desk_id == desk && a.view.persona_id == who
                })
            })
    }

    /// Returns once this operation may run: at once, with `true`, for an
    /// Always allowed teammate, otherwise when the person answers its card.
    /// Everything else is a refusal in one fixed sentence.
    pub(super) async fn permit(
        &self,
        desk: &str,
        who: &str,
        binding: &Binding,
        id: &str,
        input: &Input,
    ) -> Result<bool, String> {
        let work = self::id(binding, who);
        let (mut answer, _asking, card) = {
            let mut access = lock(&self.remote.access);
            let saved = access.work.load(&self.remote.root).map_err(|_| DENIED)?;
            if !saved.allowed {
                return Err(WORK_OFF.into());
            }
            let always = |a: &SavedAlways| {
                a.binding == *binding && a.view.desk_id == desk && a.view.persona_id == who
            };
            if saved.always.iter().any(always) {
                return Ok(true);
            }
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
            let view = DeskAsk {
                id: id.into(),
                desk_id: desk.into(),
                persona_id: who.into(),
                name,
                desk_name,
                action: input.name().into(),
                text: match input {
                    Input::Run { command, .. } => command.clone(),
                    _ => input.path().to_string(),
                },
                directory: match input {
                    Input::Run { directory, .. } => directory.clone(),
                    _ => None,
                },
                pattern: match input {
                    Input::Search { pattern, .. } => Some(pattern.clone()),
                    _ => None,
                },
                removed: match input {
                    Input::Edit { old_text, .. } => Some(old_text.clone()),
                    _ => None,
                },
                added: match input {
                    Input::Edit { new_text, .. } => Some(new_text.clone()),
                    _ => None,
                },
                more: 0,
                at: now_ms(),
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
                Verdict::Allow => Ok(false),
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
                &format!("Wants to work on {}.", desktop_name()),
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
}

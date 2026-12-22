//! "Teammates on other desks can work here": one setting on this desk, a
//! desktop or a server, and the card it raises while it says Ask every
//! time.
//!
//! The setting is Always allow, Ask every time or Never allow, and every
//! desk starts on Ask every time. Never allow: the desk does not list
//! itself, and a request gets one sentence. Ask every time: every
//! operation waits on a card the person answers Deny, Allow once, Allow for
//! a time or Always allow. Allowed for a time, that one teammate works here
//! with no card until it is over ([`Allowance`]); Always allow on the card
//! is this same setting, changed.
//! Always allow: any teammate on any other desk of the Space works here
//! with no card. The setting is saved here alone, outside backups and the
//! room log, and its last twenty changes are saved with it.
//!
//! The card is offered to every seat of the person's on this desk that
//! watches `deskAsks`: its own window where it has one, the owner's
//! phones, and the window of any desktop of the Space. The first answer
//! wins; the others read who gave it in `deskAnswers`. A server has no
//! window, so its cards wait for a phone or a desktop to answer them.
//!
//! Nothing a link carries reaches the functions that change this state. A
//! peer's frame can join the queue for a card and wait; the setting and
//! the answer are changed only over this desk's own wire, by a seat
//! `wire/seat.rs` names, which says who it is.
use super::*;
use crate::contract::{
    DeskAllowance, DeskAnswer, DeskAnswered, DeskAsk, DeskMode, DeskWork, Reach,
};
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
/// What a test calls this desk's own window.
#[cfg(test)]
pub(in crate::remote) const HERE: &str = "This desk's window";
/// How many answered cards `deskAnswers` keeps.
const ANSWERED: usize = 16;
const UNREADABLE: &str = "This computer's setting for teammates on other desks could not be read.";

mod policy;
#[cfg(test)]
use policy::Saved;

/// What a waiting operation is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    Once,
    /// The person let this teammate work here for a time.
    Allowed,
    Policy,
    Deny,
    /// The setting became Never allow.
    Off,
    /// The teammate left its desk's roster.
    Left,
}

/// What let an operation run here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Permit {
    /// The person's answer to its own card.
    Card,
    /// The time its teammate was allowed, which must not have ended before
    /// the operation starts.
    Allowance,
    /// The setting, Always allow.
    Setting,
}

/// A teammate let work here for a time, by its answer on a card. Held in
/// memory under the teammate's id for this desk, so a new admission of
/// either desk matches none, and a restart asks again.
struct Allowance {
    view: DeskAllowance,
    binding: Binding,
    window: ConsentWindow,
}

/// How long an answer lets its teammate work here.
fn allows_for(answer: DeskAnswer) -> Option<Duration> {
    match answer {
        DeskAnswer::Minutes15 => Some(Duration::from_mins(15)),
        DeskAnswer::Hour1 => Some(Duration::from_hours(1)),
        DeskAnswer::Hours8 => Some(Duration::from_hours(8)),
        DeskAnswer::Day1 => Some(Duration::from_hours(24)),
        DeskAnswer::Deny | DeskAnswer::Once | DeskAnswer::Always => None,
    }
}

/// Whether work let as far as `given` covers an operation reaching `asked`.
fn covers(given: Reach, asked: Reach) -> bool {
    given == Reach::Machine || asked == Reach::Workspace
}

struct Waiter {
    view: DeskAsk,
    binding: Binding,
    operation: String,
    generation: u64,
    route: CancellationToken,
    cancel: CancellationToken,
    /// Set when this operation becomes the one the card shows, so a card
    /// has its whole five minutes however long it queued.
    window: Option<ConsentWindow>,
    answer: oneshot::Sender<Verdict>,
}

#[derive(Default)]
pub(super) struct Work {
    /// The operations waiting for an answer, by the asking teammate's id
    /// for this desk ([`id`]). The first of each is that teammate's card.
    asks: HashMap<String, VecDeque<Waiter>>,
    /// The teammates allowed to work here for a time, by the same id.
    allowed: HashMap<String, Allowance>,
    watch: tokio::sync::watch::Sender<Vec<DeskAsk>>,
    /// Until when a teammate that was denied, or not answered, raises no
    /// card. Kept in memory: a restart forgets it, and so asks again.
    cooling: HashMap<String, std::time::Instant>,
    /// When the phones were last told about each teammate.
    pushed: HashMap<String, std::time::Instant>,
    /// The cards answered lately, newest last, and who answered each.
    answered: VecDeque<DeskAnswered>,
    answered_watch: tokio::sync::watch::Sender<Vec<DeskAnswered>>,
    /// How many of the person's seats watch the cards now: the wire's
    /// `deskAsks` subscriptions ([`Answering`]).
    answerers: usize,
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

    /// Notes that `by` answered `card` with `answer`, for the seats that
    /// showed it too.
    fn answered(&mut self, card: &DeskAsk, answer: DeskAnswer, by: &str) {
        if self.answered.len() == ANSWERED {
            self.answered.pop_front();
        }
        self.answered.push_back(DeskAnswered {
            id: card.id.clone(),
            desk_id: card.desk_id.clone(),
            persona_id: card.persona_id.clone(),
            answer,
            by: by.to_owned(),
            at: now_ms(),
        });
        self.answered_watch
            .send_replace(self.answered.iter().cloned().collect());
    }

    /// Why an answer to `ask` changes nothing now: who answered it first,
    /// when that is known.
    fn too_late(&self, ask: &str) -> String {
        self.answered
            .iter()
            .rev()
            .find(|done| done.id == ask)
            .map_or_else(
                || MISSING.to_owned(),
                |done| {
                    let given = match done.answer {
                        DeskAnswer::Deny => "Deny",
                        DeskAnswer::Once => "Allow once",
                        DeskAnswer::Minutes15 => "Allow for 15 minutes",
                        DeskAnswer::Hour1 => "Allow for 1 hour",
                        DeskAnswer::Hours8 => "Allow for 8 hours",
                        DeskAnswer::Day1 => "Allow for 1 day",
                        DeskAnswer::Always => "Always allow",
                    };
                    format!("{} answered this already: {given}.", done.by)
                },
            )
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

    /// Whether the person's time for this teammate covers an operation
    /// reaching `reach` now.
    pub(super) fn allows(&self, work: &str, reach: Reach) -> bool {
        self.allowed
            .get(work)
            .is_some_and(|one| covers(one.view.reach, reach) && !one.window.expired())
    }

    /// Lets the teammate on `card` work here for `time`, and lets run what
    /// it has waiting that this covers.
    fn allow(&mut self, work: &str, card: &DeskAsk, binding: Binding, time: Duration, by: &str) {
        self.allowed.retain(|_, one| !one.window.expired());
        self.allowed.insert(
            work.to_owned(),
            Allowance {
                view: DeskAllowance {
                    id: Uuid::new_v4().to_string(),
                    desk_id: card.desk_id.clone(),
                    persona_id: card.persona_id.clone(),
                    name: card.name.clone(),
                    desk_name: card.desk_name.clone(),
                    reach: card.reach,
                    until: now_ms().saturating_add(i64::try_from(time.as_millis()).unwrap_or(0)),
                    by: by.to_owned(),
                },
                binding,
                window: ConsentWindow::new(time),
            },
        );
        let waiting = self.asks.remove(work).unwrap_or_default();
        let (run, wait): (VecDeque<_>, VecDeque<_>) = waiting
            .into_iter()
            .partition(|waiter| covers(card.reach, waiter.view.reach));
        for waiter in run {
            let _ = waiter.answer.send(Verdict::Allowed);
        }
        if !wait.is_empty() {
            self.asks.insert(work.to_owned(), wait);
            self.promote(work);
        }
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

    /// Applies the setting already committed by `by` to
    /// what waits and what runs. Never allow refuses every card and ends
    /// every running operation at once. Always allow lets through what was
    /// waiting on a card. Either answers every card that waited, by `by`. Any
    /// change ends every time a teammate was allowed: the new setting is
    /// what the person means now.
    fn set_mode(&mut self, mode: DeskMode, by: &str) {
        self.work.allowed.clear();
        let answer = match mode {
            DeskMode::Always => Some(DeskAnswer::Always),
            DeskMode::Ask => None,
            DeskMode::Never => Some(DeskAnswer::Deny),
        };
        if let Some(answer) = answer {
            for card in self.work.cards() {
                self.work.answered(&card, answer, by);
            }
        }
        match mode {
            DeskMode::Never => {
                self.work.settle_all(Verdict::Off);
                self.active.clear();
            }
            DeskMode::Always => self.work.settle_all(Verdict::Policy),
            DeskMode::Ask => {}
        }
        self.work.publish();
        self.publish();
    }
}

impl Remote {
    /// The cards, for a test to read without counting as a seat that answers.
    #[cfg(test)]
    pub(crate) fn watch_asks(&self) -> tokio::sync::watch::Receiver<Vec<DeskAsk>> {
        lock(&self.access).work.watch.subscribe()
    }

    /// The cards, for a seat of the person's that shows them and may
    /// answer: while the [`Answering`] it is handed lives, this desk counts
    /// someone as there to answer.
    pub(crate) fn answer_asks(
        self: &Arc<Self>,
    ) -> (tokio::sync::watch::Receiver<Vec<DeskAsk>>, Answering) {
        let mut access = lock(&self.access);
        access.work.answerers += 1;
        (
            access.work.watch.subscribe(),
            Answering(Arc::downgrade(self)),
        )
    }

    /// The cards answered lately, and who answered each.
    pub(crate) fn watch_answered(&self) -> tokio::sync::watch::Receiver<Vec<DeskAnswered>> {
        lock(&self.access).work.answered_watch.subscribe()
    }

    /// Who could answer a card here now, as a `tools/list` answer says it
    /// (`_meta.work.ask`): `connected`, a seat of the person's watches the
    /// cards; `push`, none does but a phone is sent its notifications;
    /// `nobody`.
    pub(in crate::remote) fn who_answers(&self) -> &'static str {
        if lock(&self.access).work.answerers > 0 {
            "connected"
        } else if self.work_phones().is_empty() {
            "nobody"
        } else {
            "push"
        }
    }

    /// Whether a seat of the person's watches the cards now.
    fn watched(&self) -> bool {
        lock(&self.access).work.answerers > 0
    }

    /// The setting as it stands, the same on a desktop and a server.
    pub(super) fn work_mode(&self) -> Result<DeskMode, String> {
        let _access = lock(&self.access);
        Ok(self.policy()?.mode)
    }

    /// Reads the setting, and sets it when `mode` is given, as `by`: the
    /// seat of the person's that chose, by the name this desk knows it by.
    /// Answers it with who last changed it.
    pub(crate) fn desk_work(&self, mode: Option<DeskMode>, by: &str) -> Result<DeskWork, String> {
        self.desk_work_as(mode, by, None)
    }

    pub(in crate::remote) fn desk_work_as(
        &self,
        mode: Option<DeskMode>,
        by: &str,
        owner: Option<&crate::remote::Phone>,
    ) -> Result<DeskWork, String> {
        let mut access = lock(&self.access);
        let _updates = crate::members::hold_updates();
        if owner.is_some_and(|seat| !seat.owns_work()) {
            return Err(DENIED.into());
        }
        let mut policy = self.policy()?;
        if let Some(mode) = mode
            && mode != policy.mode
        {
            policy.change(&self.root, mode, by)?;
            access.set_mode(mode, by);
        }
        let changed = policy.changes.last();
        access.work.allowed.retain(|_, one| !one.window.expired());
        let mut allowed: Vec<DeskAllowance> = access
            .work
            .allowed
            .values()
            .filter(|one| {
                let Binding { key, root, .. } = &one.binding;
                self.desk_binding(&one.view.desk_id, key, root).as_ref() == Some(&one.binding)
            })
            .map(|one| one.view.clone())
            .collect();
        allowed.sort_by(|a, b| (a.until, &a.id).cmp(&(b.until, &b.id)));
        Ok(DeskWork {
            allowed,
            scope: self.work_scope(),
            mode: policy.mode,
            by: changed.map(|change| change.by.clone()),
            at: changed.map(|change| change.at),
        })
    }

    /// Ends the time a teammate was allowed before it is over, and what it
    /// has running here. One already over changes nothing.
    pub(crate) fn end_allowed(
        &self,
        allowance: &str,
        owner: Option<&crate::remote::Phone>,
    ) -> Result<(), String> {
        let mut access = lock(&self.access);
        let _updates = crate::members::hold_updates();
        if owner.is_some_and(|seat| !seat.owns_work()) {
            return Err(DENIED.into());
        }
        let ended = access
            .work
            .allowed
            .iter()
            .find(|(_, one)| one.view.id == allowance)
            .map(|(work, _)| work.clone());
        if let Some(work) = ended {
            access.work.allowed.remove(&work);
            access.stop_work(&work);
            access.publish();
        }
        Ok(())
    }

    /// The person's answer to the card `ask`, from any seat of theirs on
    /// this desk: its own window, an owner's phone or a desktop of the
    /// Space, `by` its name here. It must be the operation the card shows
    /// now, inside its five minutes: an answer never reaches an operation
    /// the person did not see. The first answer wins; a later one, from
    /// the same seat or another, changes nothing and says who answered.
    pub(crate) fn answer_work(
        &self,
        ask: &str,
        answer: DeskAnswer,
        by: &str,
    ) -> Result<(), String> {
        self.answer_work_as(ask, answer, by, None)
    }

    pub(in crate::remote) fn answer_work_as(
        &self,
        ask: &str,
        answer: DeskAnswer,
        by: &str,
        owner: Option<&crate::remote::Phone>,
    ) -> Result<(), String> {
        let mut access = lock(&self.access);
        let _updates = crate::members::hold_updates();
        if owner.is_some_and(|seat| !seat.owns_work()) {
            return Err(DENIED.into());
        }
        let shown = |queue: &VecDeque<Waiter>| {
            queue.front().is_some_and(|w| {
                w.view.id == ask
                    && w.window.is_some_and(|open| !open.expired())
                    && !w.route.is_cancelled()
                    && !w.cancel.is_cancelled()
                    && !w.answer.is_closed()
                    && self
                        .desk_binding(&w.view.desk_id, &w.binding.key, &w.binding.root)
                        .as_ref()
                        == Some(&w.binding)
                    && self.link_registry().is_ok_and(|links| {
                        links.live_generation(&w.view.desk_id) == Some(w.generation)
                            && links.roster(&w.view.desk_id).is_some_and(|rows| {
                                rows.iter().any(|row| row.persona_id == w.view.persona_id)
                            })
                    })
            })
        };
        let Some((work, card, binding)) = access
            .work
            .asks
            .iter()
            .find(|(_, queue)| shown(queue))
            .and_then(|(work, queue)| {
                let first = queue.front()?;
                Some((work.clone(), first.view.clone(), first.binding.clone()))
            })
        else {
            return Err(access.work.too_late(ask));
        };
        match answer {
            DeskAnswer::Deny => {
                access.work.answered(&card, answer, by);
                access.work.settle(&work, Verdict::Deny);
                access.work.allowed.remove(&work);
                access.work.cool(&work);
            }
            DeskAnswer::Once => {
                let first = access
                    .work
                    .asks
                    .get_mut(&work)
                    .and_then(VecDeque::pop_front)
                    .ok_or(MISSING)?;
                access.work.answered(&card, answer, by);
                let _ = first.answer.send(Verdict::Once);
                access.work.promote(&work);
            }
            DeskAnswer::Minutes15 | DeskAnswer::Hour1 | DeskAnswer::Hours8 | DeskAnswer::Day1 => {
                let time = allows_for(answer).ok_or(MISSING)?;
                access.work.answered(&card, answer, by);
                access.work.allow(&work, &card, binding, time, by);
            }
            // Always allow is the setting itself.
            DeskAnswer::Always => {
                let mut policy = self.policy()?;
                if policy.mode != DeskMode::Ask {
                    return Err(MISSING.into());
                }
                policy.change(&self.root, DeskMode::Always, by)?;
                access.set_mode(DeskMode::Always, by);
                return Ok(());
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
            !access.active.is_empty()
                || access
                    .work
                    .allowed
                    .values()
                    .any(|one| one.view.desk_id == desk)
                || access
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
            .chain(
                access
                    .active
                    .values()
                    .filter(|op| op.work == id(&binding, &op.teammate) && !here(&op.teammate))
                    .map(|op| op.work.clone()),
            )
            .chain(
                access
                    .work
                    .allowed
                    .iter()
                    .filter(|(_, one)| one.binding == binding && !here(&one.view.persona_id))
                    .map(|(work, _)| work.clone()),
            )
            .collect();
        if gone.is_empty() {
            return;
        }
        for work in gone {
            access.work.settle(&work, Verdict::Left);
            access.work.allowed.remove(&work);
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

    /// The setting, read or set at this desk's own window.
    #[cfg(test)]
    pub(in crate::remote) fn work_here(&self, mode: Option<DeskMode>) -> Result<DeskMode, String> {
        self.desk_work(mode, HERE).map(|work| work.mode)
    }

    /// An answer given at this desk's own window.
    #[cfg(test)]
    pub(in crate::remote) fn answer_here(
        &self,
        ask: &str,
        answer: DeskAnswer,
    ) -> Result<(), String> {
        self.answer_work(ask, answer, HERE)
    }

    /// The person's window, open on this desk's cards, as a test sets it.
    #[cfg(test)]
    pub(in crate::remote) fn answering(self: &Arc<Self>) -> Answering {
        self.answer_asks().1
    }

    /// As if every time a teammate was allowed had run out.
    #[cfg(test)]
    pub(in crate::remote) fn allowances_over(&self) {
        for one in lock(&self.access).work.allowed.values_mut() {
            one.window = ConsentWindow::new(Duration::ZERO);
        }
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

/// A seat of the person's watching the cards, counted while it lives.
pub(crate) struct Answering(std::sync::Weak<Remote>);

impl Drop for Answering {
    fn drop(&mut self) {
        if let Some(remote) = self.0.upgrade() {
            let mut access = lock(&remote.access);
            access.work.answerers = access.work.answerers.saturating_sub(1);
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
        if !self.takes_work(desk) || policy::privileged_server(self.remote.served.is_some()) {
            return DeskMode::Never;
        }
        self.remote.work_mode().unwrap_or(DeskMode::Never)
    }

    pub(super) fn takes_work(&self, desk: &str) -> bool {
        self.takes(desk, linked::DESK_WORK)
    }

    /// Whether `desk` said it takes `feature`.
    pub(super) fn takes(&self, desk: &str, feature: &str) -> bool {
        self.remote
            .link_registry()
            .is_ok_and(|links| links.takes(desk, feature) == Some(true))
    }

    /// Returns once this operation may run, saying what let it: at once
    /// while the setting is Always allow or the person's time for this
    /// teammate covers it; otherwise when they allow its card. Everything else is a refusal in one fixed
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
    ) -> Result<Permit, String> {
        let work = self::id(binding, who);
        // The peer owns the operation id. Only this desk chooses the card id.
        let card_id = Uuid::new_v4().to_string();
        let scope = self.remote.work_scope();
        let (mut answer, _asking, push) = {
            if !self.takes_work(desk) || policy::privileged_server(self.remote.served.is_some()) {
                return Err(WORK_OFF.into());
            }
            // Check the setting and enqueue under one lock so Never cannot
            // sweep the queue between these two steps.
            let mut access = lock(&self.remote.access);
            match self
                .remote
                .policy()
                .map_or(DeskMode::Never, |saved| saved.mode)
            {
                DeskMode::Never => return Err(WORK_OFF.into()),
                DeskMode::Always => return Ok(Permit::Setting),
                DeskMode::Ask => {}
            }
            if access.work.allows(&work, reach) {
                return Ok(Permit::Allowance);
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
            if queue.len() >= WAITING || queue.iter().any(|w| w.operation == id) {
                return Err(BUSY.into());
            }
            let first = queue.is_empty();
            let (name, desk_name) = names(&self.remote.agents()?.log, desk, who);
            let (tx, rx) = oneshot::channel();
            let shown = call.shown(folder);
            let view = DeskAsk {
                overwrite: shown.overwrite,
                replace_all: shown.replace_all,
                scope,
                id: card_id.clone(),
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
            queue.push_back(Waiter {
                operation: id.to_owned(),
                generation: self.generation,
                route: self.route.clone(),
                cancel: self.cancel.clone(),
                view,
                binding: binding.clone(),
                window: None,
                answer: tx,
            });
            // One push a card, and none close on the last about this teammate.
            let push = first && access.work.may_push(&work);
            access.work.promote(&work);
            access.work.publish();
            let asking = Asking {
                remote: &self.remote,
                work: work.clone(),
                id: card_id.clone(),
            };
            (rx, asking, push)
        };
        if push {
            self.notice();
        }
        // Whether a seat of the person's watched the cards while this one
        // waited: with none, the teammate is told nobody was there to ask.
        let mut watched = self.remote.watched();
        loop {
            watched |= self.remote.watched();
            let verdict = tokio::select! {
                biased;
                () = self.route.cancelled() => return Err(DENIED.into()),
                () = self.cancel.cancelled() => return Err(DENIED.into()),
                verdict = &mut answer => verdict.unwrap_or(Verdict::Off),
                () = tokio::time::sleep(Duration::from_millis(250)) => {
                    if self.unanswered(&work, &card_id) {
                        lock(&self.remote.access).work.cool(&work);
                        // A desk from before the sentence reads only this one.
                        let nobody = !watched && self.takes(desk, linked::DESK_HOST);
                        return Err(if nobody {
                            hands::WORK_NOBODY
                        } else {
                            hands::WORK_UNANSWERED
                        }
                        .into());
                    }
                    continue;
                }
            };
            return match verdict {
                Verdict::Once => Ok(Permit::Card),
                Verdict::Allowed => Ok(Permit::Allowance),
                Verdict::Policy => Ok(Permit::Setting),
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
    fn notice(&self) {
        if let Ok(agents) = self.remote.agents() {
            agents.room.work_notice(self.remote.work_phones());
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
    fn every_desk_starts_on_ask_and_a_file_that_is_no_setting_reads_as_never() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            Saved::read(tmp.path(), policy::Bound::NoSpace)
                .unwrap()
                .mode,
            DeskMode::Ask
        );
        let mut policy = Saved::default();
        policy
            .change(tmp.path(), DeskMode::Always, "Local")
            .unwrap();
        assert_eq!(
            Saved::read(tmp.path(), policy::Bound::NoSpace)
                .unwrap()
                .mode,
            DeskMode::Always
        );
        atomic_write(&tmp.path().join(FILE), br#"{"allowed":true,"always":[]}"#).unwrap();
        assert_eq!(
            Saved::read(tmp.path(), policy::Bound::NoSpace)
                .unwrap()
                .mode,
            DeskMode::Never
        );
    }
}

use super::*;
use crate::contract::{ComputerState, ComputerStatus};
use futures_util::future::join_all;

pub(super) fn why(state: HostState) -> &'static str {
    match state {
        HostState::Available => "",
        HostState::Offline => OFFLINE,
        HostState::Full => "The offered desk needs space, 2 CPUs and 4 GB of memory.",
        HostState::InUse | HostState::Occupied => {
            "The desk is already running another Space computer."
        }
        HostState::Paused => "The host paused this computer. Resume it on that desk.",
        HostState::NotShared => {
            "That desk is not offering to run computers. Turn it on in Settings → Computers there."
        }
        HostState::RuntimeNeeded => "Start a container runtime on the host desk.",
        HostState::StorageUnavailable => STORAGE,
        HostState::Unsupported => {
            "This desk needs a compatible Hotline version and the 0.13.0 computer image."
        }
    }
}

fn matches(h: &ComputeHost, pin: &HostPin) -> bool {
    (&h.id, &h.admission) == (&pin.desk, &pin.admission)
}

/// Round trips this close together are one tie, decided by room.
const TIE: Duration = Duration::from_millis(10);

/// A desk as a host for one of this desk's teammates, with what Automatic
/// chooses between hosts by.
pub(super) struct Seen {
    view: ComputeHost,
    /// The link's smoothed round trip. None for this desk itself, and for
    /// a link nothing has been answered on yet.
    latency: Option<Duration>,
    /// How many more computers it can keep. None from a host that does not
    /// say, which ranks as none.
    places: Option<u8>,
}

/// A pinned computer waits for its exact desk. Automatic takes the
/// teammate's own desk when that can run it; otherwise the desk with the
/// lowest round trip among those with room; desks within [`TIE`] of the
/// lowest, and desks not yet measured, are told apart by the most room
/// and then by id, so the same Space always answers the same desk.
fn choose(hosts: &[Seen], pin: Option<&HostPin>, here: &str) -> Result<HostPin, String> {
    if let Some(pin) = pin {
        let h = hosts
            .iter()
            .find(|h| matches(&h.view, pin))
            .ok_or(INVALID)?;
        return if h.view.state == HostState::Available {
            Ok(pin.clone())
        } else {
            Err(why(h.view.state).into())
        };
    }
    let room = hosts
        .iter()
        .filter(|h| h.view.state == HostState::Available);
    let lowest = room.clone().filter_map(|h| h.latency).min();
    let h = room
        .min_by_key(|h| {
            let link = match (h.latency, lowest) {
                (Some(took), Some(lowest)) if took <= lowest + TIE => (0, Duration::ZERO),
                (Some(took), _) => (1, took),
                (None, _) => (2, Duration::ZERO),
            };
            (
                h.view.id != here,
                link,
                std::cmp::Reverse(h.places.unwrap_or(0)),
                &h.view.id,
            )
        })
        .ok_or(NO_HOST)?;
    Ok(HostPin {
        desk: h.view.id.clone(),
        admission: h.view.admission.clone(),
    })
}

pub(crate) fn profile(workload: &str, enabled: bool) -> PersonaComputer {
    PersonaComputer {
        enabled,
        workload: Some(workload.into()),
        image: None,
        memory: Some("4g".into()),
        cpus: Some(2.),
        pids: None,
        mounts: None,
    }
}

/// The teammate's own computer on the desk it lives on, as its settings
/// first turn one on.
fn own() -> PersonaComputer {
    PersonaComputer {
        enabled: true,
        workload: None,
        image: None,
        memory: None,
        cpus: None,
        pids: None,
        mounts: None,
    }
}

fn compatible(persona: &Persona) -> Option<String> {
    if persona.computer.as_ref().is_some_and(|c| {
        c.workload.is_none()
            && (c.image.is_some() || c.mounts.as_ref().is_some_and(|m| !m.is_empty()))
    }) {
        return Some(
            "This teammate's computer has a custom image or mounted folders, which stay on its own desk. Remove them to run it on another desk."
                .into(),
        );
    }
    if persona.folders.as_ref().is_some_and(|r| !r.is_empty())
        || persona.secrets.as_ref().is_some_and(|r| !r.is_empty())
        || persona
            .secret_grants
            .as_ref()
            .is_some_and(|r| !r.is_empty())
    {
        return Some(
            "A computer on another desk cannot take shared folders or saved credentials.".into(),
        );
    }
    None
}

/// A desk that offers and has a working runtime, whether or not its one
/// running place is taken.
fn runs(state: HostState) -> bool {
    matches!(
        state,
        HostState::Available | HostState::InUse | HostState::Occupied
    )
}

/// A desk this teammate's computer can start on now, or is running on.
fn runs_this(state: HostState) -> bool {
    matches!(state, HostState::Available | HostState::InUse)
}

/// One earlier plan a desk: the disk a teammate left there.
fn keep_earlier(book: &mut Book, plan: Plan) {
    let plans = book.earlier.entry(plan.who.clone()).or_default();
    plans.retain(|kept| kept.assigned != plan.assigned);
    plans.push(plan);
}

/// Where the person asked for a teammate's computer to run.
pub(crate) enum Wanted {
    /// Keep a computer where it is. One that is nowhere yet goes to the
    /// teammate's own desk when that can run it, and otherwise to the desk
    /// [`choose`] answers when it first starts.
    Automatic,
    /// The teammate's own desk, chosen by hand.
    Here,
    /// Another desk of the Space, chosen by hand.
    Desk(HostPin),
}

/// What the book held for one teammate before a placement, to put back
/// if the teammate's record then refuses the change.
pub(crate) struct Kept {
    who: String,
    plan: Option<Plan>,
    earlier: Option<Vec<Plan>>,
    by_hand: bool,
}

pub(crate) struct Placed {
    pub(crate) computer: PersonaComputer,
    pub(crate) before: Kept,
}

impl Remote {
    /// A teammate's computer is placed by the desk the teammate lives on.
    fn controls(&self, root: &str) -> Result<HostPin, String> {
        let (members, me) = self.compute_members()?;
        if members.root() != root {
            return Err(INVALID.into());
        }
        Ok(me)
    }

    /// Whether this desk can run a teammate's own computer: a container
    /// runtime answers here, the chosen one when Settings names one.
    async fn runs_here(&self) -> bool {
        let Ok(prefer) = self.capacity_choice() else {
            return false;
        };
        self.compute
            .machines()
            .runtimes()
            .await
            .iter()
            .any(|r| r.state.ready() && prefer.is_none_or(|chosen| chosen.wire() == r.runtime))
    }

    /// Asks the host of a plan being left to stop. A host that cannot be
    /// reached has stopped already or stops when the link returns: it runs
    /// a computer only for the channel that started it.
    async fn leave(self: &Arc<Self>, plan: &Plan) -> Result<(), String> {
        lock(&self.compute.routes).remove(&plan.who);
        let Some(a) = plan.assignment() else {
            return Ok(());
        };
        let Ok(inspected) = self
            .host_call(&a, &plan.who, &plan.id, Action::Inspect, CHECK)
            .await
        else {
            return Ok(());
        };
        match self
            .host_call(
                &a,
                &plan.who,
                &plan.id,
                Action::Stop {
                    epoch: inspected.epoch,
                },
                Duration::from_secs(25),
            )
            .await
        {
            Err(e) if e != OFFLINE => Err(e),
            _ => Ok(()),
        }
    }

    /// Decides where `person`'s computer runs and commits it to the book.
    /// The caller writes the answer to the teammate's record, and hands
    /// [`Placed::before`] to [`Self::unplace`] if that write is refused.
    ///
    /// A computer's files stay on the desk that ran it. Changing desk by
    /// hand stops it there, keeps that plan under `earlier`, and starts on
    /// the new desk: with the files it left there if it ran there before,
    /// and fresh otherwise. Automatic never changes desk.
    pub(crate) async fn plan_computer(
        self: &Arc<Self>,
        root: &str,
        person: &Persona,
        workload: Option<&str>,
        wanted: Wanted,
        enabled: bool,
    ) -> Result<Placed, String> {
        let _placement = self.compute.placing.lock().await;
        let who = &person.id;
        let current = person.computer.as_ref().and_then(|c| c.workload.as_deref());
        if current != workload {
            return Err(INVALID.into());
        }
        let book = self.catalogue()?;
        let before = Kept {
            who: who.clone(),
            plan: book.plans.get(who).cloned(),
            earlier: book.earlier.get(who).cloned(),
            by_hand: book.by_hand.contains(who),
        };
        if !enabled {
            let computer = profile(current.ok_or(DISABLED)?, false);
            return Ok(Placed { computer, before });
        }
        let me = self.controls(root)?;
        let ours = |plan: &Plan| plan.root == root && plan.controller == me;
        let held = match (&before.plan, current) {
            (Some(plan), Some(id)) if plan.id == id && ours(plan) => Some(plan.clone()),
            (Some(_), Some(_)) => return Err(INVALID.into()),
            (None, Some(_)) => return Err(STORAGE.into()),
            // A plan the teammate's record never took is not a computer.
            (_, None) => None,
        };
        let kept_here = || {
            held.iter()
                .chain(before.earlier.iter().flatten())
                .any(|plan| ours(plan) && plan.assigned.as_ref() == Some(&me))
        };
        // None is the teammate's own computer; a desk is a Space computer
        // pinned there; `Some(None)` is a Space computer Automatic places.
        let (to, by_hand): (Option<Option<HostPin>>, bool) = match wanted {
            Wanted::Desk(pin) => (Some(Some(pin)), false),
            // A Space computer this desk already keeps is the one meant.
            Wanted::Here if kept_here() => (Some(Some(me.clone())), false),
            Wanted::Here => (None, true),
            Wanted::Automatic if held.is_some() => (Some(None), false),
            Wanted::Automatic => {
                let own_desk = person
                    .computer
                    .as_ref()
                    .is_some_and(|c| c.workload.is_none() && c.enabled)
                    || compatible(person).is_some()
                    || self.runs_here().await;
                let elsewhere = !own_desk && {
                    let (members, _) = self.compute_members()?;
                    self.hosts(&members, &me)
                        .await
                        .iter()
                        .any(|h| h.view.id != me.desk && runs(h.view.state))
                };
                (elsewhere.then_some(None), false)
            }
        };
        let Some(pin) = to else {
            if let Some(plan) = &held {
                self.leave(plan).await?;
            }
            // A teammate the book says nothing new about leaves it unwritten.
            if before.plan.is_some() || before.by_hand != by_hand {
                self.edit_book(|book| {
                    if book.plans.get(who) != before.plan.as_ref() {
                        return Err(INVALID.into());
                    }
                    if let Some(plan) = book.plans.remove(who)
                        && held.is_some()
                        && plan.assigned.is_some()
                    {
                        keep_earlier(book, plan);
                    }
                    if by_hand {
                        book.by_hand.insert(who.clone());
                    } else {
                        book.by_hand.remove(who);
                    }
                    Ok(())
                })?;
            }
            let computer = match &person.computer {
                Some(c) if c.workload.is_none() => PersonaComputer {
                    enabled: true,
                    ..c.clone()
                },
                _ => own(),
            };
            return Ok(Placed { computer, before });
        };
        if let Some(reason) = compatible(person) {
            return Err(reason);
        }
        if let Some(target) = &pin {
            self.authority(
                &Authority {
                    root: root.into(),
                    controller: me.clone(),
                    host: target.clone(),
                },
                true,
            )?;
        }
        // The plan this choice keeps: the one held, unless it is on another
        // desk than the one chosen.
        let stays = held
            .as_ref()
            .filter(|plan| pin.is_none() || plan.assigned.is_none() || plan.assigned == pin);
        if stays.is_none() {
            let running_here = person.computer.as_ref().is_some_and(|c| c.enabled);
            let leaves = held.as_ref().is_some_and(|plan| plan.assigned.is_some())
                || (held.is_none() && running_here);
            // Nothing is stopped for a desk that cannot run it now.
            if leaves && pin.is_some() {
                let (members, _) = self.compute_members()?;
                choose(&self.hosts(&members, &me).await, pin.as_ref(), &me.desk)?;
            }
            match &held {
                Some(plan) => self.leave(plan).await?,
                // Its own computer stops here before another desk runs one.
                None if running_here => self.agents()?.room.computer_stop(who).await?,
                None => {}
            }
        }
        let id = self.edit_book(|book| {
            if book.plans.get(who) != before.plan.as_ref() {
                return Err(INVALID.into());
            }
            book.by_hand.remove(who);
            if stays.is_some() {
                let plan = book.plans.get_mut(who).ok_or(INVALID)?;
                plan.pin = pin;
                return Ok(plan.id.clone());
            }
            if let Some(plan) = book.plans.remove(who)
                && held.is_some()
                && plan.assigned.is_some()
            {
                keep_earlier(book, plan);
            }
            // The plan it left on the chosen desk, or a new one.
            let back = book.earlier.get_mut(who).and_then(|plans| {
                let at = plans
                    .iter()
                    .position(|plan| ours(plan) && plan.assigned == pin)?;
                Some(plans.remove(at))
            });
            if book.earlier.get(who).is_some_and(Vec::is_empty) {
                book.earlier.remove(who);
            }
            let plan = Plan {
                pin,
                ..back.unwrap_or_else(|| Plan {
                    root: root.to_owned(),
                    controller: me.clone(),
                    who: who.clone(),
                    id: Uuid::new_v4().to_string(),
                    pin: None,
                    assigned: None,
                })
            };
            let id = plan.id.clone();
            book.plans.insert(who.clone(), plan);
            Ok(id)
        })?;
        Ok(Placed {
            computer: profile(&id, true),
            before,
        })
    }

    /// Puts the book back as it was for one teammate, after its record
    /// refused the computer a placement answered.
    pub(crate) fn unplace(&self, before: Kept) -> Result<(), String> {
        self.edit_book(|book| {
            let who = &before.who;
            match before.plan {
                Some(plan) => book.plans.insert(who.clone(), plan),
                None => book.plans.remove(who),
            };
            match before.earlier {
                Some(plans) => book.earlier.insert(who.clone(), plans),
                None => book.earlier.remove(who),
            };
            if before.by_hand {
                book.by_hand.insert(who.clone());
            } else {
                book.by_hand.remove(who);
            }
            Ok(())
        })
    }

    pub(super) fn plan_for(&self, who: &str, id: &str, live: bool) -> Result<Plan, String> {
        let plan = self
            .catalogue()?
            .plans
            .remove(who)
            .filter(|p| p.id == id && p.who == who)
            .ok_or(STORAGE)?;
        if plan.controller != self.controls(&plan.root)? {
            return Err(INVALID.into());
        }
        if live {
            let persona = crate::room::roster(&self.agents()?.log)
                .into_iter()
                .find(|p| p.id == who)
                .ok_or(DISABLED)?;
            if persona.computer != Some(profile(id, true)) || compatible(&persona).is_some() {
                return Err(DISABLED.into());
            }
        }
        Ok(plan)
    }

    /// Every desk of the Space as a host for this desk's teammates. A
    /// phone never hosts and is not listed.
    async fn hosts(self: &Arc<Self>, members: &Members, me: &HostPin) -> Vec<Seen> {
        let host = |member: &Member| {
            let here = member.subject.id == me.desk;
            let auth = Authority {
                root: members.root().into(),
                controller: me.clone(),
                host: pin(member),
            };
            let mut seen = Seen {
                view: ComputeHost {
                    id: member.subject.id.clone(),
                    name: label(member),
                    admission: member.admission.clone(),
                    state: HostState::Offline,
                },
                latency: None,
                places: None,
            };
            async move {
                let id = Uuid::new_v4().to_string();
                let links = self.link_registry().ok();
                if !here
                    && links
                        .as_ref()
                        .and_then(|l| l.takes(&seen.view.id, linked::SPACE_COMPUTE))
                        == Some(false)
                {
                    seen.view.state = HostState::Unsupported;
                    return seen;
                }
                match self
                    .host_call(&auth, "space", &id, Action::Check, CHECK)
                    .await
                {
                    Ok(report) => {
                        seen.view.state = report.state;
                        seen.places = report.places;
                    }
                    Err(_) if here => seen.view.state = HostState::NotShared,
                    Err(_) => {}
                }
                if !here {
                    seen.latency = links.and_then(|l| l.latency(&seen.view.id));
                }
                seen
            }
        };
        join_all(
            members
                .desks
                .iter()
                .filter(|m| m.kind != SpaceMemberKind::Phone)
                .map(host),
        )
        .await
    }

    /// This desk as a host and the Space's other desks as hosts. It names
    /// no teammate: where a teammate's computer runs is its own settings'
    /// ([`Self::computer_place`]).
    pub(crate) async fn space_computers(self: &Arc<Self>) -> Result<SpaceComputers, String> {
        let (space, members, key) = self.membership().ok_or(INVALID)?;
        let here = pin(members.trusts(&key).ok_or(INVALID)?);
        let home = self.home_member(&members);
        // While Home moves nothing is placed or started, and nothing probed.
        let hosts = if self.compute_members().is_ok() {
            self.hosts(&members, &here).await
        } else {
            vec![]
        };
        let book = self.catalogue()?;
        let offering = book
            .offer
            .as_ref()
            .is_some_and(|o| o.host == here && o.root == members.root());
        let hosted = book
            .disks
            .iter()
            .map(|(id, d)| HostedComputer {
                workload: id.to_owned(),
                controller: d.authority.controller.desk.clone(),
                running: d.started,
                paused: d.paused,
            })
            .collect();
        Ok(SpaceComputers {
            space: space.name,
            root: members.root().into(),
            here: here.desk,
            home: home.map(|p| p.desk),
            offering,
            hosts: hosts.into_iter().map(|h| h.view).collect(),
            hosted,
        })
    }

    /// Where one of this desk's teammates has its computer, and the desks
    /// the person may choose for it. Asked when the teammate's settings
    /// open, never on a timer: each other desk is asked once how it is.
    pub(crate) async fn computer_place(
        self: &Arc<Self>,
        who: &str,
    ) -> Result<ComputerPlace, String> {
        let (space, members, key) = self.membership().ok_or(INVALID)?;
        let here = pin(members.trusts(&key).ok_or(INVALID)?);
        let root = members.root();
        let persona = crate::room::roster(&self.agents()?.log)
            .into_iter()
            .find(|p| p.id == who)
            .ok_or(INVALID)?;
        let computer = persona.computer.as_ref();
        let workload = computer.and_then(|c| c.workload.clone());
        let enabled = computer.is_some_and(|c| c.enabled);
        let book = self.catalogue()?;
        let ours = |plan: &&Plan| plan.root == root && plan.controller == here;
        let plan = book
            .plans
            .get(who)
            .filter(|p| Some(&p.id) == workload.as_ref())
            .filter(ours);
        let assigned = plan.and_then(|p| p.assigned.as_ref());
        // Nothing is probed while Home moves, or for a desk on its own.
        let desks = members
            .desks
            .iter()
            .filter(|m| m.kind != SpaceMemberKind::Phone)
            .count();
        let mut hosts = if desks > 1 && self.compute_members().is_ok() {
            self.hosts(&members, &here).await
        } else {
            vec![]
        };
        let mut reason = None;
        if workload.is_some() && plan.is_none() {
            reason = Some(STORAGE.to_owned());
        } else if let (Some(plan), Some(a)) = (plan, assigned) {
            // A check asks about a computer nobody has yet; only asking
            // about this one says whether it is the one running there.
            let state = match plan.assignment() {
                Some(authority) if hosts.iter().any(|h| matches(&h.view, a)) => self
                    .host_call(&authority, who, &plan.id, Action::Inspect, CHECK)
                    .await
                    .map_or(HostState::Offline, |report| report.state),
                _ => HostState::Offline,
            };
            if let Some(host) = hosts.iter_mut().find(|h| matches(&h.view, a)) {
                host.view.state = state;
            }
            if !runs_this(state) {
                reason = Some(why(state).to_owned());
            }
        } else if let Some(plan) = plan {
            reason = choose(&hosts, plan.pin.as_ref(), &here.desk).err();
        }
        if workload.is_some() && reason.is_none() {
            reason = compatible(&persona);
        }
        let on = match plan {
            Some(_) => assigned.map(|p| p.desk.clone()),
            None => (workload.is_none() && enabled).then(|| here.desk.clone()),
        };
        let chosen = match plan {
            Some(plan) => plan.pin.as_ref().map(|p| p.desk.clone()),
            None => (workload.is_none() && book.by_hand.contains(who)).then(|| here.desk.clone()),
        };
        let files = |h: &ComputeHost| {
            on.as_ref() == Some(&h.id)
                || book
                    .earlier
                    .get(who)
                    .into_iter()
                    .flatten()
                    .filter(ours)
                    .any(|p| p.assigned.as_ref().is_some_and(|a| matches(h, a)))
        };
        // This desk stands for the teammate's own computer unless its
        // Space computer is kept here.
        let space_here = assigned == Some(&here);
        let runs_here = self.runs_here().await;
        let mut listed: Vec<PlaceDesk> = hosts
            .into_iter()
            .map(|h| h.view)
            .map(|mut h| {
                if h.id == here.desk && !space_here {
                    h.state = if runs_here {
                        HostState::Available
                    } else {
                        HostState::RuntimeNeeded
                    };
                }
                PlaceDesk {
                    files: files(&h),
                    id: h.id,
                    name: h.name,
                    admission: h.admission,
                    state: h.state,
                }
            })
            .filter(|d| d.files || runs_this(d.state))
            .collect();
        listed.sort_by_key(|d| d.id != here.desk);
        Ok(ComputerPlace {
            space: space.name,
            root: root.into(),
            here: here.desk,
            workload,
            chosen,
            on,
            reason: reason.filter(|_| enabled),
            desks: listed,
        })
    }

    /// Select at most once. Journal the chosen admission before sending
    /// anything that could create a disk. An uncertain result can only be
    /// reconciled against the same admission.
    async fn reserve(self: &Arc<Self>, who: &str, id: &str) -> Result<Authority, String> {
        let plan = self.plan_for(who, id, true)?;
        if let Some(a) = plan.assignment() {
            self.authority(&a, true)?;
            return Ok(a);
        }
        let (members, me) = self.compute_members()?;
        let hosts = self.hosts(&members, &me).await;
        let selected = choose(&hosts, plan.pin.as_ref(), &me.desk)?;
        let a = Authority {
            root: plan.root.clone(),
            controller: me,
            host: selected,
        };
        self.authority(&a, true)?;
        self.edit_book(|b| {
            let now = b.plans.get_mut(who).ok_or(INVALID)?;
            if *now != plan {
                return Err(INVALID.into());
            }
            now.assigned = Some(a.host.clone());
            Ok(a)
        })
    }

    pub(crate) async fn computer_route(
        self: &Arc<Self>,
        person: &Persona,
        id: &str,
    ) -> Result<Route, String> {
        let _placement = self.compute.placing.lock().await;
        let who = &person.id;
        let a = self.reserve(who, id).await?;
        let generation = self.host_generation(&a)?;
        let inspected = self.host_call(&a, who, id, Action::Inspect, CHECK).await?;
        if !matches!(inspected.state, HostState::InUse | HostState::Available) {
            return Err(why(inspected.state).into());
        }
        self.plan_for(who, id, true)?;
        let answer = self
            .host_call(
                &a,
                who,
                id,
                Action::Start {
                    epoch: inspected.epoch,
                    name: linked::plain(&person.name, 64),
                },
                Duration::from_secs(90),
            )
            .await?;
        let handle = answer
            .handle
            .filter(|h| crate::hands::uuid(h))
            .ok_or(UNAVAILABLE)?;
        if generation != self.host_generation(&a)? || answer.epoch != inspected.epoch {
            return Err(OFFLINE.into());
        }
        self.plan_for(who, id, true)?;
        let route = Route {
            remote: Arc::downgrade(self),
            assignment: a,
            generation,
            who: who.clone(),
            id: id.to_owned(),
            handle,
        };
        lock(&self.compute.routes).insert(who.clone(), route.clone());
        Ok(route)
    }

    pub(crate) async fn stop_assignment(self: &Arc<Self>, who: &str) -> Result<bool, String> {
        if !self
            .root
            .join("space-computers.json")
            .try_exists()
            .map_err(|_| STORAGE)?
        {
            return Ok(false);
        }
        let _placement = self.compute.placing.lock().await;
        lock(&self.compute.routes).remove(who);
        let Some(plan) = self.catalogue()?.plans.remove(who) else {
            return Ok(false);
        };
        let Some(a) = plan.assignment() else {
            return Ok(true);
        };
        let inspected = self
            .host_call(&a, who, &plan.id, Action::Inspect, CHECK)
            .await?;
        self.host_call(
            &a,
            who,
            &plan.id,
            Action::Stop {
                epoch: inspected.epoch,
            },
            Duration::from_secs(25),
        )
        .await?;
        Ok(true)
    }

    /// Where this desk's own window finds the running computer's screen,
    /// when it can be shown: the container's page while it runs here, and
    /// the window's own viewer page while it runs on a desk that relays its
    /// screen. Neither leaves this machine (`wire/socket.rs`).
    fn viewer_of(&self, a: &Authority, who: &str, id: &str) -> Option<String> {
        let handle = lock(&self.compute.routes)
            .get(who)
            .filter(|r| r.id == id && r.assignment == *a)
            .map(|r| r.handle.clone())?;
        if a.controller == a.host {
            let running = lock(&self.compute.running);
            let ready = &running.get(id).filter(|r| r.handle == handle)?.endpoint;
            return Some(format!(
                "http://127.0.0.1:{}/#{}",
                screen::port(ready)?,
                ready.token
            ));
        }
        (self
            .link_registry()
            .ok()?
            .takes(&a.host.desk, linked::SPACE_SCREEN)
            == Some(true))
        .then(|| format!("computer.html#desk=local&persona={who}"))
    }

    pub(crate) async fn assignment_status(
        self: &Arc<Self>,
        who: &str,
        id: &str,
    ) -> Result<ComputerStatus, String> {
        let plan = self.plan_for(who, id, false)?;
        let mut viewer = None;
        let state = match plan.assignment() {
            None => ComputerState::Stopped,
            Some(a) => {
                let report = self.host_call(&a, who, id, Action::Inspect, CHECK).await?;
                if report.state == HostState::InUse {
                    viewer = self.viewer_of(&a, who, id);
                    ComputerState::Running
                } else {
                    ComputerState::Stopped
                }
            }
        };
        Ok(ComputerStatus {
            state,
            url: None,
            viewer,
            release: None,
            available: None,
            update_failed: None,
            limits_changed: false,
            protection: None,
            readable: vec![],
            migration: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn host(id: &str, state: HostState) -> Seen {
        Seen {
            view: ComputeHost {
                id: id.into(),
                name: id.into(),
                admission: format!("admit-{id}"),
                state,
            },
            latency: None,
            places: None,
        }
    }

    fn measured(id: &str, ms: u64, places: u8) -> Seen {
        Seen {
            latency: Some(Duration::from_millis(ms)),
            places: Some(places),
            ..host(id, HostState::Available)
        }
    }

    #[test]
    fn an_offer_to_one_home_now_covers_the_whole_space() {
        let pin = |d: &str| HostPin {
            desk: d.into(),
            admission: format!("admit-{d}"),
        };
        let old: Offer = serde_json::from_value(json!({
            "root": "r", "home": pin("home"), "host": pin("host"),
        }))
        .unwrap();
        assert!(!serde_json::to_string(&old).unwrap().contains("\"home\""));
        for controller in ["home", "server", "host"] {
            assert!(old.covers(&Authority {
                root: "r".into(),
                controller: pin(controller),
                host: pin("host"),
            }));
        }
        assert!(!old.covers(&Authority {
            root: "other".into(),
            controller: pin("home"),
            host: pin("host"),
        }));
    }

    #[test]
    fn an_offline_pin_or_replaced_key_never_falls_back() {
        let hosts = vec![
            host("a", HostState::Available),
            host("b", HostState::Offline),
        ];
        let mut pinned = HostPin {
            desk: "b".into(),
            admission: "admit-b".into(),
        };
        assert_eq!(choose(&hosts, Some(&pinned), "a").unwrap_err(), OFFLINE);
        pinned.admission = "new".into();
        assert_eq!(choose(&hosts, Some(&pinned), "a").unwrap_err(), INVALID);
    }

    #[test]
    fn automatic_takes_its_own_desk_first_and_explains_a_shortage() {
        let mut hosts = vec![
            host("a", HostState::Full),
            host("b", HostState::Unsupported),
            host("c", HostState::NotShared),
        ];
        assert_eq!(choose(&hosts, None, "a").unwrap_err(), NO_HOST);
        hosts[2] = measured("c", 1, 8);
        assert_eq!(choose(&hosts, None, "a").unwrap().desk, "c");
        // Its own desk wins over the fastest other desk once it has room.
        hosts[0].view.state = HostState::Available;
        assert_eq!(choose(&hosts, None, "a").unwrap().desk, "a");
        hosts.reverse();
        assert_eq!(choose(&hosts, None, "a").unwrap().desk, "a");
    }

    #[test]
    fn automatic_takes_the_lowest_round_trip_and_room_breaks_a_tie() {
        let pick = |hosts: &[Seen]| choose(hosts, None, "here").unwrap().desk;
        // The lowest round trip wins whatever the room.
        let mut hosts = vec![measured("far", 80, 8), measured("near", 12, 1)];
        assert_eq!(pick(&hosts), "near");
        hosts.reverse();
        assert_eq!(pick(&hosts), "near");
        // Within ten milliseconds is a tie, and the desk with more room wins.
        let hosts = vec![
            measured("b", 12, 3),
            measured("a", 18, 2),
            measured("c", 15, 7),
        ];
        assert_eq!(pick(&hosts), "c");
        // The same room too: the lower id, in whatever order they are read.
        let mut hosts = vec![measured("b", 12, 4), measured("a", 18, 4)];
        assert_eq!(pick(&hosts), "a");
        hosts.reverse();
        assert_eq!(pick(&hosts), "a");
        // A full desk, or one running a computer, is skipped however near.
        let mut hosts = vec![measured("near", 1, 8), measured("far", 90, 1)];
        hosts[0].view.state = HostState::Full;
        assert_eq!(pick(&hosts), "far");
        hosts[0].view.state = HostState::Occupied;
        assert_eq!(pick(&hosts), "far");
        // A desk not measured yet comes after a measured one, and two such
        // desks are told apart by room; a host that says no room ranks last.
        let unmeasured = |id: &str, places: Option<u8>| Seen {
            places,
            ..host(id, HostState::Available)
        };
        let hosts = vec![unmeasured("a", Some(8)), measured("z", 200, 1)];
        assert_eq!(pick(&hosts), "z");
        let hosts = vec![
            unmeasured("a", None),
            unmeasured("b", Some(2)),
            unmeasured("c", Some(5)),
        ];
        assert_eq!(pick(&hosts), "c");
    }

    #[test]
    fn a_book_nobody_moved_a_computer_in_is_written_as_it_always_was() {
        let book = serde_json::to_value(Book::default()).unwrap();
        let mut keys: Vec<_> = book.as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(keys, ["disks", "fence", "offer", "plans"]);
        // A report with no figure for room is the report an older desk reads.
        let report = serde_json::to_value(Report::new(HostState::Available)).unwrap();
        assert!(report.get("places").is_none());
        let old: Report = serde_json::from_value(json!({"state": "available"})).unwrap();
        assert_eq!(old.places, None);
    }
}

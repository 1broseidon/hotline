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
            "The desk is not offering this computer. Check Space computers there."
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

fn choose(hosts: &[ComputeHost], pin: Option<&HostPin>, here: &str) -> Result<HostPin, String> {
    if let Some(pin) = pin {
        let h = hosts.iter().find(|h| matches(h, pin)).ok_or(INVALID)?;
        return if h.state == HostState::Available {
            Ok(pin.clone())
        } else {
            Err(why(h.state).into())
        };
    }
    let h = hosts
        .iter()
        .filter(|h| h.state == HostState::Available)
        .min_by_key(|h| (h.id == here, &h.id))
        .ok_or(NO_HOST)?;
    Ok(HostPin {
        desk: h.id.clone(),
        admission: h.admission.clone(),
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

/// A teammate's own computer with the standard image and no folders can be
/// swapped for a Space computer; its disk stays on this desk, unused. One
/// with a custom image or folders carries choices a Space computer cannot.
fn own_computer(persona: &Persona) -> bool {
    persona
        .computer
        .as_ref()
        .is_some_and(|c| c.workload.is_none() && c.enabled)
}

fn compatible(persona: &Persona) -> Option<String> {
    if persona.computer.as_ref().is_some_and(|c| {
        c.workload.is_none()
            && (c.image.is_some() || c.mounts.as_ref().is_some_and(|m| !m.is_empty()))
    }) {
        return Some(
            "This teammate's own computer has a custom image or folders. Change it in the teammate's settings first."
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
        return Some("A Space computer cannot take shared folders or saved credentials.".into());
    }
    None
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

    pub(crate) async fn plan_computer(
        &self,
        root: &str,
        person: &Persona,
        workload: Option<&str>,
        wanted: Option<HostPin>,
        enabled: bool,
    ) -> Result<PersonaComputer, String> {
        let _placement = self.compute.placing.lock().await;
        let current = person.computer.as_ref().and_then(|c| c.workload.as_deref());
        if current != workload {
            return Err(INVALID.into());
        }
        if let Some(reason) = compatible(person).filter(|_| enabled) {
            return Err(reason);
        }
        if !enabled && current.is_none() {
            return Err(DISABLED.into());
        }
        if !enabled {
            return Ok(profile(current.ok_or(STORAGE)?, false));
        }
        let controller = self.controls(root)?;
        if let Some(target) = &wanted {
            self.authority(
                &Authority {
                    root: root.into(),
                    controller: controller.clone(),
                    host: target.clone(),
                },
                true,
            )?;
        }
        let id = self.edit_book(|catalog| {
            if let Some(plan) = catalog.plans.get_mut(&person.id) {
                if plan.root != root
                    || plan.controller != controller
                    || current.is_some_and(|id| plan.id != id)
                {
                    return Err(INVALID.into());
                }
                if let Some(assigned) = &plan.assigned
                    && wanted.as_ref().is_some_and(|p| p != assigned)
                {
                    return Err(HELD.into());
                }
                plan.pin = wanted;
                return Ok(plan.id.clone());
            }
            if current.is_some() {
                return Err(STORAGE.into());
            }
            let id = Uuid::new_v4().to_string();
            catalog.plans.insert(
                person.id.clone(),
                Plan {
                    root: root.to_owned(),
                    controller,
                    who: person.id.clone(),
                    id: id.clone(),
                    pin: wanted,
                    assigned: None,
                },
            );
            Ok(id)
        })?;
        Ok(profile(&id, true))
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
    async fn hosts(self: &Arc<Self>, members: &Members, me: &HostPin) -> Vec<ComputeHost> {
        let host = |member: &Member| {
            let here = member.subject.id == me.desk;
            let auth = Authority {
                root: members.root().into(),
                controller: me.clone(),
                host: pin(member),
            };
            let mut view = ComputeHost {
                id: member.subject.id.clone(),
                name: label(member),
                admission: member.admission.clone(),
                state: HostState::Offline,
            };
            async move {
                let id = Uuid::new_v4().to_string();
                view.state = if here {
                    self.capacity_for(&auth, &id)
                        .await
                        .err()
                        .unwrap_or(HostState::Available)
                } else if self
                    .link_registry()
                    .ok()
                    .and_then(|l| l.takes(&view.id, linked::SPACE_COMPUTE))
                    == Some(false)
                {
                    HostState::Unsupported
                } else {
                    self.host_call(&auth, "space", &id, Action::Check, CHECK)
                        .await
                        .map_or(HostState::Offline, |r| r.state)
                };
                view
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

    pub(crate) async fn space_computers(self: &Arc<Self>) -> Result<SpaceComputers, String> {
        let (space, members, key) = self.membership().ok_or(INVALID)?;
        let here = pin(members.trusts(&key).ok_or(INVALID)?);
        let home = self.home_member(&members);
        // While Home moves nothing is placed or started, and nothing probed.
        let settled = self.compute_members().is_ok();
        let hosts = if settled {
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
                name: d.name.clone(),
                running: d.started,
                paused: d.paused,
            })
            .collect();
        let mut teammates = Vec::new();
        if settled {
            for persona in crate::room::roster(&self.agents()?.log) {
                let workload = persona.computer.as_ref().and_then(|c| c.workload.clone());
                let entry = book
                    .plans
                    .get(&persona.id)
                    .filter(|p| Some(&p.id) == workload.as_ref() && p.root == members.root());
                let assigned = entry.and_then(|p| p.assigned.as_ref());
                let pin = entry.and_then(|p| p.pin.as_ref());
                let enabled =
                    workload.is_some() && persona.computer.as_ref().is_some_and(|c| c.enabled);
                let mut reason = compatible(&persona);
                if workload.is_some() && entry.is_none() {
                    reason = Some(STORAGE.into());
                }
                if enabled && reason.is_none() {
                    if let Some(a) = assigned {
                        reason = match hosts.iter().find(|h| matches(h, a)).map(|h| h.state) {
                            Some(HostState::InUse | HostState::Available | HostState::Occupied) => {
                                let Some(plan) = entry else {
                                    return Err(STORAGE.into());
                                };
                                match self
                                    .host_call(
                                        &plan.assignment().ok_or(INVALID)?,
                                        &persona.id,
                                        &plan.id,
                                        Action::Inspect,
                                        CHECK,
                                    )
                                    .await
                                {
                                    Ok(r)
                                        if matches!(
                                            r.state,
                                            HostState::InUse | HostState::Available
                                        ) =>
                                    {
                                        None
                                    }
                                    Ok(r) => Some(why(r.state).into()),
                                    Err(e) => Some(e),
                                }
                            }
                            Some(state) => Some(why(state).into()),
                            None => Some(INVALID.into()),
                        };
                    } else {
                        reason = choose(&hosts, pin, &here.desk).err();
                    }
                }
                let own = workload.is_none() && own_computer(&persona);
                teammates.push(ComputerChoice {
                    id: persona.id,
                    name: persona.name,
                    enabled,
                    pin: pin.map(|v| v.desk.clone()),
                    host: assigned.map(|p| p.desk.clone()),
                    own,
                    workload,
                    reason,
                });
            }
        }
        Ok(SpaceComputers {
            space: space.name,
            root: members.root().into(),
            here: here.desk,
            home: home.map(|p| p.desk),
            offering,
            hosts,
            teammates,
            hosted,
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
    fn host(id: &str, state: HostState) -> ComputeHost {
        ComputeHost {
            id: id.into(),
            name: id.into(),
            admission: format!("admit-{id}"),
            state,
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
    fn automatic_prefers_an_offered_peer_and_explains_a_shortage() {
        let mut hosts = vec![
            host("a", HostState::Full),
            host("b", HostState::Unsupported),
            host("c", HostState::NotShared),
        ];
        assert_eq!(choose(&hosts, None, "a").unwrap_err(), NO_HOST);
        hosts[0].state = HostState::Available;
        hosts[2].state = HostState::Available;
        assert_eq!(choose(&hosts, None, "a").unwrap().desk, "c");
        hosts.reverse();
        assert_eq!(choose(&hosts, None, "a").unwrap().desk, "c");
        hosts[0].state = HostState::InUse;
        assert_eq!(choose(&hosts, None, "a").unwrap().desk, "a");
    }
}

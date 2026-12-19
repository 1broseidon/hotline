//! Local capacity is offered explicitly to one Space. Any admitted desk of
//! it may place its own teammates here. A claim occupies the single running
//! slot until the disk is known to be stopped.
use super::*;
use crate::computer::runtime::Runtime;

const DISKS: usize = 8;

impl Remote {
    /// Turning an offer off never depends on the Space still being valid:
    /// capacity can always be withdrawn.
    #[cfg(all(test, unix))]
    pub(crate) async fn offer_space(
        self: &Arc<Self>,
        root: &str,
        enabled: bool,
    ) -> Result<(), String> {
        let target = if enabled {
            self.here()?
        } else {
            self.catalogue()?.offer.ok_or(INVALID)?
        };
        if target.root != root {
            return Err(INVALID.into());
        }
        self.edit_book(|b| {
            if !enabled {
                if b.offer.as_ref().is_none_or(|o| o.root != target.root) {
                    return Err(INVALID.into());
                }
                b.fence = b.fence.checked_add(1).ok_or(STORAGE)?;
                for disk in b.disks.values_mut() {
                    disk.epoch = disk.epoch.checked_add(1).ok_or(STORAGE)?;
                }
            }
            b.offer = enabled.then_some(Offer {
                home: None,
                ..target
            });
            Ok(())
        })?;
        if !enabled {
            lock(&self.compute.running).clear();
            self.stop_unwanted().await?;
        }
        Ok(())
    }

    fn offered(&self, a: &Authority) -> Result<(), String> {
        self.authority(a, false)?;
        if !self.catalogue()?.offer.is_some_and(|o| o.covers(a)) {
            return Err(DENIED.into());
        }
        if a.controller != a.host {
            self.compute_peer(&a.controller, &a.root)?;
        }
        Ok(())
    }

    fn origin_generation(&self, a: &Authority) -> Result<u64, String> {
        if a.controller == a.host {
            Ok(0)
        } else {
            self.compute_peer(&a.controller, &a.root)
        }
    }

    /// The teammate must still live on the controlling desk, as that desk
    /// last told this one over the link.
    fn can_host(&self, a: &Authority, who: &str) -> bool {
        if self.offered(a).is_err() {
            return false;
        }
        if a.controller == a.host {
            return self
                .agents()
                .is_ok_and(|agents| crate::room::roster(&agents.log).iter().any(|p| p.id == who));
        }
        self.link_registry()
            .ok()
            .and_then(|l| l.roster(&a.controller.desk))
            .is_some_and(|r| r.iter().any(|p| p.persona_id == who))
    }

    pub(super) fn capacity_choice(&self) -> Result<Option<Runtime>, HostState> {
        let agents = self.agents().map_err(|_| HostState::NotShared)?;
        Ok(crate::computer::preferred_runtime(&crate::room::settings(
            &agents.log,
        )))
    }

    pub(super) async fn capacity_for(
        &self,
        a: &Authority,
        id: &str,
    ) -> Result<ComputerRuntime, HostState> {
        self.offered(a).map_err(|_| HostState::NotShared)?;
        let book = self
            .catalogue()
            .map_err(|_| HostState::StorageUnavailable)?;
        if book.disks.iter().any(|(k, v)| k != id && v.started) {
            return Err(HostState::Occupied);
        }
        // Leave room for the journal and the runtime's writable layer.
        // The runtime may keep its own storage on a different volume,
        // whose final reservation is its own operation.
        if crate::backup::free_bytes(&self.root).is_none_or(|free| free < 1024_u64.pow(3)) {
            return Err(HostState::StorageUnavailable);
        }
        let disk = book.disks.get(id);
        if disk.is_none() && book.disks.len() >= DISKS {
            return Err(HostState::Full);
        }
        let prefer = match disk {
            Some(d) => Some(Runtime::from_wire(d.runtime)),
            None => self.capacity_choice()?,
        };
        self.compute.machines().space_capacity(prefer).await
    }

    pub(super) async fn host_request(
        self: &Arc<Self>,
        a: &Authority,
        who: &str,
        id: &str,
        action: Action,
        cancel: CancellationToken,
    ) -> Result<Report, String> {
        self.authority(a, false)?;
        if !crate::hands::uuid(id) || !crate::paths::valid_persona_id(who) || cancel.is_cancelled()
        {
            return Err(DENIED.into());
        }
        if matches!(action, Action::Check) {
            let state = self
                .capacity_for(a, id)
                .await
                .err()
                .unwrap_or(HostState::Available);
            // A controller from before this figure could not read it.
            let reads = a.controller == a.host
                || self
                    .link_registry()?
                    .takes(&a.controller.desk, linked::SPACE_ROOM)
                    == Some(true);
            let places = (reads && state == HostState::Available)
                .then(|| self.catalogue().ok())
                .flatten()
                .map(|book| {
                    u8::try_from(DISKS.saturating_sub(book.disks.len())).unwrap_or(u8::MAX)
                });
            return Ok(Report {
                places,
                ..Report::new(state)
            });
        }
        if let Some(disk) = self.catalogue()?.disks.get(id)
            && (disk.who != who || &disk.authority != a)
        {
            return Err(DENIED.into());
        }
        match action {
            Action::Check => Err(DENIED.into()),
            Action::Inspect => {
                let mut book = self.catalogue()?;
                let disk = book.disks.remove(id);
                if disk
                    .as_ref()
                    .is_some_and(|d| d.who != who || d.authority != *a)
                {
                    return Err(DENIED.into());
                }
                // Stop still needs the current epoch after revoking the offer
                // or retiring a teammate. No new work can start without both.
                let generation = self.origin_generation(a)?;
                let state = match &disk {
                    Some(d) if d.paused => HostState::Paused,
                    _ if !self.can_host(a, who) => HostState::NotShared,
                    Some(_)
                        if lock(&self.compute.running)
                            .get(id)
                            .is_some_and(|r| r.generation == generation) =>
                    {
                        HostState::InUse
                    }
                    _ => self
                        .capacity_for(a, id)
                        .await
                        .err()
                        .unwrap_or(HostState::Available),
                };
                Ok(Report {
                    epoch: disk.map_or(book.fence, |d| d.epoch),
                    ..Report::new(state)
                })
            }
            Action::Stop { epoch } => {
                let _host = self.compute.hosting.lock().await;
                self.authority(a, false)?;
                if let Some(disk) = self.catalogue()?.disks.get(id) {
                    if &disk.authority != a || disk.who != who || disk.epoch != epoch {
                        return Err(INVALID.into());
                    }
                    self.stop_disk(id, false).await?;
                } else {
                    self.edit_book(|b| {
                        if epoch == b.fence {
                            b.fence = b.fence.checked_add(1).ok_or(STORAGE)?;
                        }
                        Ok(())
                    })?;
                }
                Ok(Report::new(HostState::Available))
            }
            Action::Start { epoch, name } => {
                if !self.can_host(a, who) {
                    return Err(DENIED.into());
                }
                let (remote, authority, who, id) =
                    (self.clone(), a.clone(), who.to_owned(), id.to_owned());
                // A socket closing in the middle of create must not abandon
                // the container. This task owns the stop on a failed start.
                tokio::spawn(async move {
                    let _host = remote.compute.hosting.lock().await;
                    remote
                        .start_disk(&authority, &who, &id, epoch, &name, cancel)
                        .await
                })
                .await
                .map_err(|_| STORAGE)?
            }
            Action::Request { handle, packet } => {
                if !self.can_host(a, who) {
                    return Err(DENIED.into());
                }
                let generation = self.origin_generation(a)?;
                let (ready, stop, answers) = lock(&self.compute.running)
                    .get(id)
                    .filter(|r| r.generation == generation && r.handle == handle)
                    .map(|r| (r.endpoint.clone(), r.stop.clone(), r.answers.clone()))
                    .ok_or(OFFLINE)?;
                // A controller from before answers had parts could not
                // read the first one, so it is never sent one.
                let parts = (a.controller == a.host
                    || self
                        .link_registry()?
                        .takes(&a.controller.desk, linked::SPACE_ANSWER)
                        == Some(true))
                .then_some(&answers);
                let answer = tokio::select! {
                    biased;
                    ()=cancel.cancelled()=>return Err(OFFLINE.into()),
                    ()=stop.cancelled()=>return Err(OFFLINE.into()),
                    value=self.forward_computer(&ready,packet,parts)=>value?,
                };
                if !self.can_host(a, who)
                    || self.origin_generation(a)? != generation
                    || stop.is_cancelled()
                {
                    return Err(DENIED.into());
                }
                Ok(Report {
                    payload: Some(answer),
                    ..Report::new(HostState::InUse)
                })
            }
            Action::Rest {
                handle,
                answer,
                offset,
            } => {
                if !self.can_host(a, who) {
                    return Err(DENIED.into());
                }
                let generation = self.origin_generation(a)?;
                let (stop, answers) = lock(&self.compute.running)
                    .get(id)
                    .filter(|r| r.generation == generation && r.handle == handle)
                    .map(|r| (r.stop.clone(), r.answers.clone()))
                    .ok_or(OFFLINE)?;
                if cancel.is_cancelled() || stop.is_cancelled() {
                    return Err(OFFLINE.into());
                }
                Ok(Report {
                    payload: Some(answers.part(&answer, offset)?),
                    ..Report::new(HostState::InUse)
                })
            }
            Action::Screen { handle, call } => {
                if !self.can_host(a, who) {
                    return Err(DENIED.into());
                }
                let generation = self.origin_generation(a)?;
                let (ready, stop, sessions) = lock(&self.compute.running)
                    .get(id)
                    .filter(|r| r.generation == generation && r.handle == handle)
                    .map(|r| (r.endpoint.clone(), r.stop.clone(), r.sessions.clone()))
                    .ok_or(OFFLINE)?;
                let reply = tokio::select! {
                    biased;
                    ()=cancel.cancelled()=>return Err(OFFLINE.into()),
                    ()=stop.cancelled()=>return Err(OFFLINE.into()),
                    reply=self.screen_call(&ready,&stop,&sessions,call)=>reply?,
                };
                if !self.can_host(a, who)
                    || self.origin_generation(a)? != generation
                    || stop.is_cancelled()
                {
                    return Err(DENIED.into());
                }
                Ok(Report {
                    screen: Some(reply),
                    ..Report::new(HostState::InUse)
                })
            }
        }
    }

    async fn start_disk(
        self: &Arc<Self>,
        a: &Authority,
        who: &str,
        id: &str,
        epoch: u64,
        name: &str,
        cancel: CancellationToken,
    ) -> Result<Report, String> {
        if cancel.is_cancelled() || !self.can_host(a, who) {
            return Err(DENIED.into());
        }
        let generation = self.origin_generation(a)?;
        let mut book = self.catalogue()?;
        let existing = book.disks.remove(id);
        if let Some(disk) = &existing {
            if disk.who != who || &disk.authority != a || disk.epoch != epoch || disk.paused {
                return Err(DENIED.into());
            }
            if let Some(r) = lock(&self.compute.running)
                .get(id)
                .filter(|r| r.generation == generation)
            {
                return Ok(Report {
                    epoch,
                    handle: Some(r.handle.clone()),
                    ..Report::new(HostState::InUse)
                });
            }
            if disk.started {
                self.stop_disk(id, false).await?;
                return Err(OFFLINE.into());
            }
        } else if epoch != book.fence {
            return Err(INVALID.into());
        }
        let runtime = self.capacity_for(a, id).await.map_err(|_| NO_HOST)?;
        if !self.can_host(a, who)
            || cancel.is_cancelled()
            || self.origin_generation(a)? != generation
        {
            return Err(DENIED.into());
        }
        let disk = self.edit_book(|book| {
            if !book.offer.as_ref().is_some_and(|o| o.covers(a)) {
                return Err(DENIED.into());
            }
            if existing.is_none() && book.fence != epoch {
                return Err(INVALID.into());
            }
            let disk = book.disks.entry(id.into()).or_insert_with(|| Disk {
                authority: a.clone(),
                who: who.to_owned(),
                name: linked::plain(name, 64),
                runtime,
                proof: String::new(),
                container: format!("hotline-space-{}", Uuid::new_v4().simple()),
                created: false,
                started: false,
                epoch,
                paused: false,
            });
            if disk.authority != *a
                || disk.who != who
                || disk.epoch != epoch
                || disk.paused
                || disk.runtime != runtime
            {
                return Err(INVALID.into());
            }
            disk.started = true;
            Ok(disk.clone())
        })?;
        let ready = self
            .compute
            .machines()
            .space_start(
                runtime,
                &disk.container,
                &disk.proof,
                disk.created,
                |proof| {
                    self.edit_book(|b| {
                        if !b.offer.as_ref().is_some_and(|o| o.covers(a)) {
                            return Err(DENIED.into());
                        }
                        proof.clone_into(&mut b.disks.get_mut(id).ok_or(STORAGE)?.proof);
                        Ok(())
                    })
                },
            )
            .await;
        if ready.is_err()
            || !self.can_host(a, who)
            || cancel.is_cancelled()
            || self.origin_generation(a).ok() != Some(generation)
        {
            self.stop_disk(id, false).await?;
            return Err(UNAVAILABLE.into());
        }
        if self
            .edit_book(|b| {
                if !b.offer.as_ref().is_some_and(|o| o.covers(a)) {
                    return Err(DENIED.into());
                }
                let disk = b.disks.get_mut(id).ok_or(STORAGE)?;
                if disk.epoch != epoch || disk.paused {
                    return Err(DENIED.into());
                }
                disk.created = true;
                Ok(())
            })
            .is_err()
        {
            self.stop_disk(id, false).await?;
            return Err(STORAGE.into());
        }
        let handle = Uuid::new_v4().to_string();
        let stop = CancellationToken::new();
        lock(&self.compute.running).insert(
            id.to_string(),
            Running {
                generation,
                handle: handle.clone(),
                endpoint: ready.map_err(|_| UNAVAILABLE)?,
                stop: stop.clone(),
                sessions: screen::Sessions::default(),
                answers: route::Answers::default(),
            },
        );
        self.watch_disk(a.clone(), id.to_owned(), who.to_owned(), generation, stop);
        Ok(Report {
            epoch,
            handle: Some(handle),
            ..Report::new(HostState::InUse)
        })
    }

    fn watch_disk(
        self: &Arc<Self>,
        a: Authority,
        id: String,
        who: String,
        generation: u64,
        stop: CancellationToken,
    ) {
        let remote = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    ()=stop.cancelled()=>break,
                    ()=tokio::time::sleep(Duration::from_secs(2))=>{}
                }
                let Some(remote) = remote.upgrade() else {
                    break;
                };
                if !remote.can_host(&a, &who)
                    || remote.origin_generation(&a).ok() != Some(generation)
                {
                    let _host = remote.compute.hosting.lock().await;
                    if stop.is_cancelled() {
                        break;
                    }
                    let _ = remote.stop_disk(&id, false).await;
                    break;
                }
            }
        });
    }

    /// Does not rely on the saved disk state being readable to revoke a
    /// live handle. Every stop advances the epoch, even before inspection.
    async fn stop_disk(&self, id: &str, pause: bool) -> Result<(), String> {
        lock(&self.compute.running).remove(id);
        let disk = self.edit_book(|book| {
            let d = book.disks.get_mut(id).ok_or(STORAGE)?;
            d.epoch = d.epoch.checked_add(1).ok_or(STORAGE)?;
            d.paused |= pause;
            Ok(d.clone())
        })?;
        if disk.started {
            self.compute
                .machines()
                .space_stop(disk.runtime, &disk.container, &disk.proof, disk.created)
                .await
                .map_err(
                    |_| "Access stopped. The runtime has not confirmed shutdown. Try Stop again.",
                )?;
        }
        self.edit_book(|b| {
            b.disks.get_mut(id).ok_or(STORAGE)?.started = false;
            Ok(())
        })
    }

    pub(crate) async fn pause_hosted(&self, id: &str) -> Result<(), String> {
        let _host = self.compute.hosting.lock().await;
        self.stop_disk(id, true).await
    }

    pub(crate) async fn resume_hosted(&self, id: &str) -> Result<(), String> {
        let _host = self.compute.hosting.lock().await;
        let here = self.here()?;
        self.edit_book(|b| {
            if b.offer
                .as_ref()
                .is_none_or(|o| (&o.root, &o.host) != (&here.root, &here.host))
            {
                return Err(DENIED.into());
            }
            let d = b.disks.get_mut(id).ok_or(STORAGE)?;
            if !here.covers(&d.authority) || d.started || !d.paused {
                return Err(INVALID.into());
            }
            d.epoch = d.epoch.checked_add(1).ok_or(STORAGE)?;
            d.paused = false;
            Ok(())
        })
    }

    pub(crate) async fn stop_unwanted(&self) -> Result<(), String> {
        if !self
            .root
            .join("space-computers.json")
            .try_exists()
            .map_err(|_| STORAGE)?
        {
            return Ok(());
        }
        let _host = self.compute.hosting.lock().await;
        let mut failure = Ok(());
        for (id, disk) in self.catalogue()?.disks {
            if disk.started
                && (!lock(&self.compute.running).contains_key(&id)
                    || !self.can_host(&disk.authority, &disk.who))
                && let Err(e) = self.stop_disk(&id, false).await
            {
                failure = Err(e);
            }
        }
        failure
    }
}

impl Remote {
    /// The tag uses the same reservation lock as start_disk. A stop in
    /// progress still owns its slot. Removing the offer never deletes a disk.
    pub(in crate::remote) fn computer_tag(&self, change: Option<bool>) -> Result<bool, String> {
        let Some((_, members, me)) = self.membership() else {
            return if change.is_none() {
                Ok(false)
            } else {
                Err("Join a Space before running computers here.".into())
            };
        };
        let host = pin(members.trusts(&me).ok_or(INVALID)?);
        let current = |book: &Book| {
            book.offer
                .as_ref()
                .is_some_and(|o| o.host == host && o.root == members.root())
        };
        let Some(enabled) = change else {
            return Ok(current(&self.catalogue()?));
        };
        let target = if enabled { Some(self.here()?) } else { None };
        self.edit_book(|book| {
            if current(book) == enabled {
                return Ok(enabled);
            }
            if !enabled {
                if book.disks.values().any(|disk| disk.started) {
                    return Err("Stop the computer running on this desk first.".into());
                }
                book.fence = book.fence.checked_add(1).ok_or(STORAGE)?;
                for disk in book.disks.values_mut() {
                    disk.epoch = disk.epoch.checked_add(1).ok_or(STORAGE)?;
                }
            }
            book.offer = target;
            Ok(enabled)
        })
    }
}

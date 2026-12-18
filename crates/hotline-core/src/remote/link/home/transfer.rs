use super::transport::Action;
use super::*;

/// Each move's whole-desk backup, on both desks: `before-home-<id>`.
const CHECKPOINT: &str = "before-home-";
/// How many of them a desk keeps once its moves have finished.
const CHECKPOINTS_KEPT: usize = 3;

/// Write and read back a full local backup before authorizing any
/// retirement. It never enters the link payload or a served path.
async fn checkpoint(log: &crate::log::Log, id: &str) -> Result<String, String> {
    let log = log.clone();
    let name = format!("{CHECKPOINT}{id}.{}", crate::backup::EXTENSION);
    tokio::task::spawn_blocking(move || {
        let mut path = log.root().join(name);
        // A failed previous attempt can have a perfectly valid backup,
        // but edits since then must be recoverable too. Never replace it.
        if path.try_exists().map_err(|_| IO)? {
            path = log.root().join(format!(
                "{CHECKPOINT}{}.{}",
                Uuid::new_v4(),
                crate::backup::EXTENSION
            ));
        }
        // write_backup itself reads back the whole archive and checks its digest.
        crate::backup::write_backup(&log, &path, true).map(|b| b.path)
    })
    .await
    .map_err(|_| IO)?
}

impl Remote {
    fn completed(&self, plan: &HomePlan) -> Result<Certificate, String> {
        if plan.selection.is_some() {
            return history(&self.root)?
                .remove(&plan.id)
                .map(|r| r.proof)
                .ok_or_else(|| IO.into());
        }
        self.certificate()?.ok_or_else(|| IO.into())
    }
    #[cfg(test)]
    pub(crate) async fn preview_home(&self, target: HostPin) -> Result<HomePlan, String> {
        let _gate = self.home.gate.lock().await;
        let status = self.home_status()?;
        if !status.servers.contains(&target)
            || self.certificate()?.is_some()
            || self.journal()?.is_some()
        {
            return Err(INVALID.into());
        }
        let (_, members, key) = self.membership().ok_or(INVALID)?;
        let me = pin(members.trusts(&key).ok_or(INVALID)?);
        let room = self.home_sessions()?;
        let _policy = room.policy_update_lock().lock_owned().await;
        let _idle = quiet(&room).await?;
        let log = &self.agents()?.log;
        let _sealed = log.begin_move().map_err(|_| BUSY)?;
        let plan =
            memory::snapshot(log)?.describe(Uuid::new_v4().to_string(), status.root, me, target)?;
        self.check_plan(&plan, true)?;
        Ok(plan)
    }

    pub(crate) async fn prepare_home(
        self: &Arc<Self>,
        plan: HomePlan,
        permit: String,
    ) -> Result<HomeStatus, String> {
        let _gate = self.home.gate.lock().await;
        self.check_plan(&plan, true)?;
        self.consented(&plan)?;
        self.rotate(&plan)?;
        if self.journal()?.is_some()
            || (plan.selection.is_none() && self.certificate()?.is_some())
            || home_pending(&self.root)
            || permit.len() != 64
        {
            return Err(BUSY.into());
        }
        let bytes = {
            let room = self.home_sessions()?;
            let _policy = room.policy_update_lock().lock_owned().await;
            let _idle = quiet(&room).await?;
            let log = &self.agents()?.log;
            let _sealed = log.begin_move().map_err(|_| BUSY)?;
            let pack = memory::selected(log, plan.selection.as_ref().map(|s| s.ids.as_slice()))?;
            pack.check(&plan)?;
            pack.encoded()?
        };
        let mut record = Journal::new(plan, Phase::Sending);
        self.save_move(&record)?;
        self.upload_home(&record.plan, &permit, &bytes).await?;
        record.phase = Phase::Prepared;
        self.save_move(&record)?;
        #[cfg(test)]
        if self
            .home
            .cut_prepared
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(IO.into());
        }
        self.home_status()
    }

    pub(super) fn transfer(&self, id: &str) -> Result<Journal, String> {
        let record = self.journal()?.filter(|j| j.plan.id == id).ok_or(INVALID)?;
        self.check_plan(&record.plan, true)?;
        Ok(record)
    }

    /// A staged server has no permission to run anything. Cancelling
    /// discards the staged bytes, leaving the source records intact.
    pub(crate) async fn cancel_home(self: &Arc<Self>, id: &str) -> Result<HomeStatus, String> {
        let _gate = self.home.gate.lock().await;
        let record = self.transfer(id)?;
        if !matches!(record.phase, Phase::Sending | Phase::Prepared)
            || (record.plan.selection.is_none() && self.certificate()?.is_some())
        {
            return Err(INVALID.into());
        }
        if self.home_call(&record.plan, Action::Discard).await? != true {
            return Err(OFFLINE.into());
        }
        clear(&self.root, CONTENT)?;
        clear(&self.root, BARRIER)?;
        clear(&self.root, STATE)?;
        self.home_status()
    }

    /// Wait for a quiet room. No socket or scheduler can race the final
    /// digest, and a crash leaves the durable barrier on disk. Reopening a
    /// half-retired desk only finishes those same tombstones.
    async fn retire_home(&self, record: &mut Journal) -> Result<(), String> {
        let room = self.home_sessions()?;
        let _policy = room.policy_update_lock().lock_owned().await;
        let _idle = quiet(&room).await?;
        let log = &self.agents()?.log;
        if record.phase == Phase::Prepared {
            self.check_plan(&record.plan, true)?;
            self.consented(&record.plan)?;
            memory::selected(
                log,
                record.plan.selection.as_ref().map(|s| s.ids.as_slice()),
            )?
            .check(&record.plan)?;
        }
        let held = log.begin_move().map_err(|_| BUSY)?;
        if record.phase == Phase::Prepared {
            let pack = memory::selected(
                log,
                record.plan.selection.as_ref().map(|s| s.ids.as_slice()),
            )?;
            pack.check(&record.plan)?;
            #[cfg(test)]
            if self
                .home
                .cut_backup
                .swap(false, std::sync::atomic::Ordering::SeqCst)
            {
                return Err(IO.into());
            }
            record.backup = Some(checkpoint(log, &record.plan.id).await?);
            let _members = crate::members::hold_updates();
            self.check_plan(&record.plan, true)?;
            self.capable_peer(&record.plan, true)?;
            self.consented(&record.plan)?;
            record.ids = pack.ids();
            save(&self.root, CONTENT, &pack)?;
            save(&self.root, BARRIER, &record.plan.id)?;
            record.phase = Phase::Retiring;
            self.save_move(record)?;
            // The write barrier and idle gate are held. No session loses
            // authority on a reversible failure. Only the selected lose
            // theirs here; the desk-wide barrier holds every sibling still
            // until the release is saved below.
            for id in pack.teammate_ids() {
                room.invalidate(&id)?;
            }
        }
        if record.phase != Phase::Retiring {
            return Err(INVALID.into());
        }
        let _members = crate::members::hold_updates();
        self.finishing(&record.plan)?;
        log.fence_retired(Some(&record.ids));
        self.payload(&record.plan)?.retire(
            log,
            &record.plan,
            &held,
            #[cfg(test)]
            self.home
                .cut_retire
                .swap(false, std::sync::atomic::Ordering::SeqCst),
        )?;
        // The only point at which this signature is made. Losing the
        // reply never hands these teammates back to the old Home.
        record.release = Some(self.sign_home(&record.plan, "release")?);
        record.phase = Phase::Released;
        self.save_move(record)?;
        // Every selected identity is tombstoned and fenced, and the saved
        // journal fences them again at each start before any work
        // (`load_home_fence`). The siblings need not wait on the peer.
        if record.plan.selection.is_some() {
            clear(&self.root, BARRIER)?;
            room.home_changed();
        }
        Ok(())
    }

    /// What finishing a retirement already begun must still prove: this
    /// desk is the plan's source in the same Space. The tombstones are
    /// irreversible and the only way on is this move, so the destination's
    /// presence, the comms switch or a held restore cannot stop it, and a
    /// desk that waited on them would hold every sibling still. A legacy
    /// whole-desk move keeps its full check under its desk-wide barrier.
    fn finishing(&self, plan: &HomePlan) -> Result<(), String> {
        let Some(selection) = &plan.selection else {
            return self.check_plan(plan, true).map(drop);
        };
        let (space, members, key) = self.membership().ok_or(INVALID)?;
        let me = pin(members.trusts(&key).ok_or(INVALID)?);
        if space.id != selection.space
            || members.root() != plan.root
            || me != plan.from
            || me.desk != self.status_desktop_id()
        {
            return Err(INVALID.into());
        }
        Ok(())
    }

    fn complete(&self, record: &Journal, certificate: &Certificate) -> Result<(), String> {
        let members = self.check_plan(&record.plan, record.phase == Phase::Done)?;
        certificate.check(&members)?;
        if certificate.appointment != Appointment::from(&record.plan) {
            return Err(INVALID.into());
        }
        if record.plan.selection.is_some() {
            archive(&self.root, record, certificate, &members)?;
        } else {
            save(&self.root, ACTIVE, certificate)?;
        }
        self.save_move(record)?;
        clear(&self.root, CONTENT)?;
        clear(&self.root, BARRIER)?;
        // The history now holds this move and fences its teammates on
        // every path the live journal did, so the desk is free to show
        // where it stands and to move again.
        if record.plan.selection.is_some() {
            clear(&self.root, STATE)?;
        }
        // Each move leaves a whole-desk backup here. Keep the newest few,
        // and any the live journal still names: a legacy move keeps its
        // journal, and a move under way would be named there.
        let log = &self.agents()?.log;
        let spare: Vec<std::path::PathBuf> = self
            .journal()?
            .and_then(|j| j.backup)
            .map(std::path::PathBuf::from)
            .into_iter()
            .collect();
        crate::backup::keep_newest(log.root(), CHECKPOINT, CHECKPOINTS_KEPT, &spare);
        lock(&self.home.approval).take();
        log.hold_import(false);
        self.home_sessions()?.home_changed();
        self.announce_home();
        Ok(())
    }

    #[cfg(test)]
    pub(crate) async fn finish_home(
        self: &Arc<Self>,
        id: &str,
        resume_background: bool,
    ) -> Result<HomeStatus, String> {
        self.finish_transfer(id, resume_background, false).await
    }

    pub(super) async fn finish_transfer(
        self: &Arc<Self>,
        id: &str,
        resume_background: bool,
        selected: bool,
    ) -> Result<HomeStatus, String> {
        let _gate = self.home.gate.lock().await;
        let mut record = self.transfer(id)?;
        if record.plan.selection.is_some() != selected {
            return Err(INVALID.into());
        }
        if record.phase == Phase::Done {
            let c = self.completed(&record.plan)?;
            self.complete(&record, &c)?;
            return self.home_status();
        }
        if record.phase == Phase::Prepared {
            // Only the prepared transition can retire work. A retry
            // after retirement has to finish the original decision.
            if record.plan.selection.is_none()
                && !resume_background
                && (record.plan.background > 0 || record.plan.schedules > 0)
            {
                return Err(
                    "Confirm that background work may resume on the server before moving teammates."
                        .into(),
                );
            }
            self.confirm_staged(&record.plan).await?;
        }
        if matches!(record.phase, Phase::Prepared | Phase::Retiring) {
            self.retire_home(&mut record).await?;
        }
        if record.phase != Phase::Released {
            return Err(INVALID.into());
        }
        let signature = record.release.clone().ok_or(IO)?;
        let response = self
            .home_call(&record.plan, Action::Release { signature })
            .await?;
        #[cfg(test)]
        if self
            .home
            .cut_ack
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(IO.into());
        }
        let certificate: Certificate = serde_json::from_value(response).map_err(|_| INVALID)?;
        record.phase = Phase::Done;
        self.complete(&record, &certificate)?;
        self.home_status()
    }

    pub(super) async fn activate(
        &self,
        mut record: Journal,
        signature: String,
    ) -> Result<Certificate, String> {
        let members = self.check_plan(&record.plan, false)?;
        let appointment = Appointment::from(&record.plan);
        appointment.check_release(&members, &signature)?;
        if record.phase == Phase::Active {
            let c = self.completed(&record.plan)?;
            if home_pending(&self.root) {
                self.complete(&record, &c)?;
            }
            return Ok(c);
        }
        if !matches!(record.phase, Phase::Staged | Phase::Applying) {
            return Err(INVALID.into());
        }
        let room = self.home_sessions()?;
        let _policy = room.policy_update_lock().lock_owned().await;
        let idle = quiet(&room).await?;
        let log = &self.agents()?.log;
        let held = log.begin_move().map_err(|_| BUSY)?;
        let pack = self.payload(&record.plan)?;
        if record.phase == Phase::Staged {
            self.check_owner(&record.plan, record.owner.as_deref())?;
            pack.preflight(log, &record.plan)?;
            record.ids = pack.ids();
            if record.plan.selection.is_some() {
                record.ids = record
                    .ids
                    .iter()
                    .map(|id| memory::arrival(&record.plan.id, id))
                    .collect();
            }
            record.backup = Some(checkpoint(log, &record.plan.id).await?);
            let _tag = crate::remote::tags::admit_teammate(&self.root)?;
            self.check_owner(&record.plan, record.owner.as_deref())?;
            self.capable_peer(&record.plan, false)?;
            record.release = Some(signature.clone());
            save(&self.root, BARRIER, &record.plan.id)?;
            record.phase = Phase::Applying;
            self.save_move(&record)?;
        }
        log.hold_import(true);
        #[cfg(test)]
        if self
            .home
            .cut_install
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            pack.write_first_line(&held, &record.plan)?;
            return Err(IO.into());
        }
        let membership = crate::remote::tags::admit_teammate(&self.root)?;
        self.check_plan(&record.plan, false)?;
        pack.install(log, &record.plan, &held)?;
        let ids = if record.plan.selection.is_some() {
            pack.teammate_ids()
                .iter()
                .map(|id| memory::arrival(&record.plan.id, id))
                .collect()
        } else {
            pack.teammate_ids()
        };
        room.index_moved(&ids);
        let certificate = Certificate {
            appointment,
            released: signature,
            accepted: self.sign_home(&record.plan, "accept")?,
        };
        record.phase = Phase::Active;
        self.complete(&record, &certificate)?;
        drop(membership);
        drop(held);
        drop(idle);
        room.home_changed();
        Ok(certificate)
    }

    /// Recovery never elects Home or repeats a schedule. Only work
    /// already authorized by the two durable records can finish locally.
    pub(in crate::remote) async fn recover_home(&self) -> Result<(), String> {
        let _gate = self.home.gate.lock().await;
        if !home_pending(&self.root) {
            return self.forget_archived();
        }
        let mut record = self.journal()?.ok_or(IO)?;
        match record.phase {
            Phase::Applying => {
                let signature = record.release.clone().ok_or(IO)?;
                self.activate(record, signature).await.map(|_| ())
            }
            Phase::Retiring => self.retire_home(&mut record).await,
            Phase::Active | Phase::Done => self.complete(&record, &self.completed(&record.plan)?),
            Phase::Prepared | Phase::Staged => {
                // A barrier saved before the intent cannot have changed
                // any stream. Both endpoint journals are still reversible.
                clear(&self.root, BARRIER)
            }
            // Stopped between saving the release and lifting the barrier.
            // The saved journal already fences the moved ids, and the
            // tombstones prove their retirement finished.
            Phase::Released if record.plan.selection.is_some() => {
                let events = self
                    .agents()?
                    .log
                    .try_load_strict(&crate::log::StreamId::Room)
                    .map_err(|_| IO)?;
                if !moves::protects(&events, &record) {
                    return Err(IO.into());
                }
                clear(&self.root, BARRIER)?;
                self.home_sessions()?.home_changed();
                Ok(())
            }
            Phase::Released => Ok(()),
            Phase::Sending => Err(INVALID.into()),
        }
    }
}

impl Remote {
    /// A desk that stopped after its barrier came off but before a finished
    /// selection's journal was cleared: the history already holds it.
    fn forget_archived(&self) -> Result<(), String> {
        let Some(record) = self.journal()? else {
            return Ok(());
        };
        if record.plan.selection.is_some()
            && terminal(&record)
            && history(&self.root)?.contains_key(&record.plan.id)
        {
            clear(&self.root, STATE)?;
        }
        Ok(())
    }
}

#[cfg(test)]
impl Remote {
    pub(in crate::remote) fn proofs_checked(&self, id: &str) -> usize {
        moves::proofs_checked(id)
    }

    /// Stop at the loss-of-authority boundary with no RELEASE sent.
    pub(in crate::remote) async fn retire_for_trial(&self, id: &str) -> Result<(), String> {
        let _gate = self.home.gate.lock().await;
        let mut record = self.transfer(id)?;
        if record.phase != Phase::Prepared {
            return Err(INVALID.into());
        }
        self.retire_home(&mut record).await
    }
}

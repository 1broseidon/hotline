//! A short-lived owner approval belongs to the server, the exact signed
//! source admission and one content digest. Chunks only carry bytes.
//! Only the final, separately signed release can activate the staged copy.
use super::*;
use std::time::Instant;

const PART: usize = 192 * 1024;
const WINDOW: Duration = Duration::from_secs(600);

pub(super) struct Upload {
    secret: String,
    plan: HomePlan,
    bytes: Vec<u8>,
    window: ConsentWindow,
    owner: CancellationToken,
    owner_id: String,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Action {
    Stage {
        permit: String,
        offset: u32,
        data: String,
    },
    Verify,
    Discard,
    Release {
        signature: String,
    },
}

impl Upload {
    pub(super) fn pending(&self) -> bool {
        !self.window.expired() && !self.owner.is_cancelled()
    }
}
impl Phone {
    #[cfg(test)]
    pub(crate) async fn allow_home(&self, plan: HomePlan) -> Result<Value, String> {
        if plan.selection.is_some()
            || self.cancel.is_cancelled()
            || self.role != DeviceRole::Owner
            || self.kind() != Some(PairKind::Desktop)
            || self.member.is_some()
        {
            return Err(DENIED.into());
        }
        self.remote
            .approve_incoming(plan, self.id.clone(), self.pairing_cancel())
            .await
            .map(Value::String)
    }
}

impl Remote {
    // Binding the approval to the paired window is separate from authenticating
    // the desk link. A phone, a Space-only seat and a former owner cannot do it.
    pub(super) fn check_owner(&self, p: &HomePlan, owner: Option<&str>) -> Result<(), String> {
        let id = owner.ok_or(DENIED)?;
        let members = self.check_plan(p, false)?;
        if let Some(s) = &p.selection {
            if id != s.owner {
                return Err(DENIED.into());
            }
            return self.consented(p);
        }
        let (source, _) = Appointment::from(p).check(&members)?;
        let s = lock(&self.state);
        if s.devices.get(id).is_some_and(|c| !c.is_cancelled())
            && s.saved.all_grants().any(|g| {
                g.device.id == id
                    && g.device.role == DeviceRole::Owner
                    && g.device.kind == Some(PairKind::Desktop)
                    && g.device.public_key.is_some()
                    && g.member.as_deref() == Some(&source.subject.key)
            })
        {
            Ok(())
        } else {
            Err(DENIED.into())
        }
    }

    pub(super) async fn approve_incoming(
        &self,
        plan: HomePlan,
        owner_id: String,
        owner: CancellationToken,
    ) -> Result<String, String> {
        // A laptop can already see this server before the first roster
        // arrives here. An empty roster is a valid answer. Wait only for
        // missing information, never for a refusal to change its mind.
        let links = self.link_registry()?;
        let peer = &plan.from.desk;
        for delay in [40, 80, 160, 320, 640, 1200] {
            if links.takes(peer, linked::SPACE_HOME).is_some() && links.theirs(peer).is_some() {
                break;
            }
            self.check_owner(&plan, Some(&owner_id))?;
            tokio::select! {
                biased;
                () = owner.cancelled() => return Err(DENIED.into()),
                () = tokio::time::sleep(Duration::from_millis(delay)) => {}
            }
        }
        // No consent is created while waiting. Check the whole plan,
        // channel and owner again under the handoff lock.
        let _gate = self.home.gate.lock().await;
        self.check_owner(&plan, Some(&owner_id))?;
        let _tag = crate::remote::tags::admit_teammate(&self.root)?;
        self.rotate(&plan)?;
        if owner.is_cancelled()
            || (plan.selection.is_none() && self.certificate()?.is_some())
            || home_pending(&self.root)
        {
            return Err(BUSY.into());
        }
        self.home_peer(&plan.from, &plan.root)?;
        if let Some(mut existing) = self.journal()? {
            if existing.phase != Phase::Staged || existing.plan != plan {
                return Err(BUSY.into());
            }
            existing.owner = Some(owner_id);
            self.save_move(&existing)?;
            return Ok("staged".into());
        }
        let token = secret();
        *lock(&self.home.upload) = Some(Upload {
            secret: token.clone(),
            plan,
            bytes: Vec::new(),
            owner,
            owner_id,
            window: ConsentWindow::new(WINDOW),
        });
        Ok(token)
    }

    pub(super) async fn home_call(
        self: &Arc<Self>,
        p: &HomePlan,
        action: Action,
    ) -> Result<Value, String> {
        // A fresh channel can show the peer's roster before the peer has
        // read ours. Reconcile the same signed release across this brief
        // gap. Never retry uploads, and never re-run source retirement.
        let start = Instant::now();
        for pause in [80, 160, 320, 640, 1200] {
            let result = self.home_attempt(p, &action).await;
            if !matches!(action, Action::Release { .. })
                || result.as_ref().err().is_none_or(|e| e != OFFLINE)
                || start.elapsed() > Duration::from_secs(3)
            {
                return result;
            }
            tokio::time::sleep(Duration::from_millis(pause)).await;
        }
        self.home_attempt(p, &action).await
    }

    async fn home_attempt(
        self: &Arc<Self>,
        p: &HomePlan,
        action: &Action,
    ) -> Result<Value, String> {
        self.check_plan(p, true)?;
        let generation = self.home_peer(&p.to, &p.root)?;
        let id = Uuid::new_v4().to_string();
        let request = json!({"jsonrpc":"2.0","id":id,"method":"hotline/home","params":action});
        let links = self.link_registry()?;
        let reply = tokio::time::timeout(
            Duration::from_secs(55),
            links.desk_request(&p.to.desk, generation, "space", &p.id, request),
        )
        .await
        .map_err(|_| OFFLINE)?
        .map_err(|e| match e {
            CallError::Refused(s) => match s.as_str() {
                OFFLINE => OFFLINE,
                INVALID => INVALID,
                BUSY => BUSY,
                CHANGED => CHANGED,
                IO => IO,
                memory::IN_USE => memory::IN_USE,
                memory::NOT_IDLE => memory::NOT_IDLE,
                crate::desk::TEAMMATES_WORKING => crate::desk::TEAMMATES_WORKING,
                _ => DENIED,
            },
            _ => OFFLINE,
        })?;
        if reply["jsonrpc"] != "2.0"
            || reply["id"] != id
            || generation != self.home_peer(&p.to, &p.root)?
        {
            return Err(OFFLINE.into());
        }
        Ok(reply["result"].clone())
    }

    pub(super) async fn upload_home(
        self: &Arc<Self>,
        p: &HomePlan,
        permit: &str,
        bytes: &[u8],
    ) -> Result<(), String> {
        let mut at = 0u32;
        for chunk in bytes.chunks(PART) {
            let sent = self
                .home_call(
                    p,
                    Action::Stage {
                        permit: permit.into(),
                        offset: at,
                        data: URL_SAFE_NO_PAD.encode(chunk),
                    },
                )
                .await?;
            at = at
                .checked_add(u32::try_from(chunk.len()).map_err(|_| INVALID)?)
                .ok_or(INVALID)?;
            if sent != at {
                return Err(DENIED.into());
            }
        }
        self.confirm_staged(p).await
    }

    pub(super) async fn confirm_staged(self: &Arc<Self>, p: &HomePlan) -> Result<(), String> {
        if self.home_call(p, Action::Verify).await? != p.digest {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    #[cfg(test)]
    pub(in crate::remote) fn sleep_through_upload(&self) {
        lock(&self.home.upload)
            .as_mut()
            .unwrap()
            .window
            .simulate_sleep();
    }

    fn stage_part(
        &self,
        peer: &HostPin,
        transfer: &str,
        permit: &str,
        offset: u32,
        chunk: &str,
    ) -> Result<Value, String> {
        let _tag = crate::remote::tags::admit_teammate(&self.root)?;
        if chunk.len() > PART * 2 || self.journal()?.is_some() {
            return Err(DENIED.into());
        }
        let mut pending = lock(&self.home.upload);
        let upload = pending.as_mut().ok_or(DENIED)?;
        let p = &upload.plan;
        if !crate::wire::same_secret(&upload.secret, permit)
            || upload.window.expired()
            || upload.owner.is_cancelled()
            || &p.from != peer
            || p.id != transfer
            || upload.bytes.len() != offset as usize
        {
            return Err(DENIED.into());
        }
        self.check_plan(p, false)?;
        self.consented(p)?;
        if p.selection.is_none() && self.certificate()?.is_some() {
            return Err(DENIED.into());
        }
        let piece = URL_SAFE_NO_PAD.decode(chunk).map_err(|_| DENIED)?;
        let size = upload.bytes.len() + piece.len();
        if piece.is_empty() || piece.len() > PART || size > p.bytes as usize {
            return Err(DENIED.into());
        }
        upload.bytes.extend_from_slice(&piece);
        if size == p.bytes as usize {
            let ready = pending.take().ok_or(DENIED)?;
            drop(pending);
            if digest(&ready.bytes) != ready.plan.digest {
                return Err(CHANGED.into());
            }
            let pack: Pack = serde_json::from_slice(&ready.bytes).map_err(|_| CHANGED)?;
            pack.preflight(&self.agents()?.log, &ready.plan)?;
            if ready.owner.is_cancelled() || ready.window.expired() {
                return Err(DENIED.into());
            }
            save(&self.root, CONTENT, &pack)?;
            let mut record = Journal::new(ready.plan, Phase::Staged);
            record.owner = Some(ready.owner_id);
            self.save_move(&record)?;
        }
        Ok(json!(size))
    }

    async fn receive(
        self: &Arc<Self>,
        peer: &HostPin,
        transfer: &str,
        action: Action,
    ) -> Result<Value, String> {
        let _gate = self.home.gate.lock().await;
        if let Action::Stage {
            permit,
            offset,
            data,
        } = action
        {
            return self.stage_part(peer, transfer, &permit, offset, &data);
        }
        if let Action::Release { signature } = &action
            && let Some(done) = history(&self.root)?.get(transfer)
        {
            let (_, members, _) = self.membership().ok_or(INVALID)?;
            if done.record.phase != Phase::Active
                || &done.proof.released != signature
                || &done.record.plan.from != peer
                || home_pending(&self.root)
            {
                return Err(DENIED.into());
            }
            done.proof.check(&members)?;
            return Ok(json!(done.proof));
        }
        let Some(record) = self.journal()? else {
            if matches!(action, Action::Discard) {
                let mut pending = lock(&self.home.upload);
                if pending
                    .as_ref()
                    .is_some_and(|u| u.plan.id == transfer && &u.plan.from == peer)
                {
                    pending.take();
                }
                return Ok(json!(true));
            }
            return Err(DENIED.into());
        };
        let plan = &record.plan;
        if plan.id != transfer || &plan.from != peer {
            return Err(DENIED.into());
        }
        self.check_plan(plan, false)?;
        match action {
            Action::Verify if record.phase == Phase::Staged => {
                self.check_owner(plan, record.owner.as_deref())?;
                let room = self.home_sessions()?;
                let _idle = quiet(&room).await?;
                self.payload(plan)?.preflight(&self.agents()?.log, plan)?;
                Ok(json!(plan.digest))
            }
            Action::Discard if record.phase == Phase::Staged && !home_pending(&self.root) => {
                clear(&self.root, CONTENT)?;
                clear(&self.root, STATE)?;
                Ok(json!(true))
            }
            Action::Release { signature } => {
                self.activate(record, signature).await.map(|c| json!(c))
            }
            _ => Err(DENIED.into()),
        }
    }
}

impl ProjectChannel {
    pub(in crate::remote::link) async fn home_request(
        self,
        desk: &str,
        who: &str,
        transfer: &str,
        request: Value,
    ) -> Result<Value, String> {
        let remote = &self.remote;
        if who != "space"
            || request["jsonrpc"] != "2.0"
            || !crate::hands::uuid(transfer)
            || self.cancel.is_cancelled()
            || self.route.is_cancelled()
        {
            return Err(DENIED.into());
        }
        let (_, members, _) = remote.membership().ok_or(INVALID)?;
        let member = members.trusts(&self.key).ok_or(INVALID)?;
        let source = pin(member);
        if self.root != members.root()
            || source.desk != desk
            || remote.home_peer(&source, &self.root)? != self.generation
        {
            return Err(DENIED.into());
        }
        let action: Action =
            serde_json::from_value(request["params"].clone()).map_err(|_| DENIED)?;
        let result = remote.receive(&source, transfer, action).await?;
        if self.route.is_cancelled()
            || self.cancel.is_cancelled()
            || remote.home_peer(&source, &self.root)? != self.generation
        {
            return Err(OFFLINE.into());
        }
        Ok(json!({"jsonrpc":"2.0","id":request["id"],"result":result}))
    }
}

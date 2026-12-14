//! A hosted computer gets an isolated writable disk, the local copy of
//! a pinned release and the same container flags as a personal computer.
//! It cannot acquire a caller-supplied image, host path, secret or token.
use super::*;
use crate::contract::{ComputerCapacitySource, ComputerRuntime, HostState};
use sha2::{Digest, Sha256};

const HOST_IMAGE: &str = "0.13.0";

fn fingerprint(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn verify(inspected: &Inspection, proof: &str) -> Result<(), String> {
    if !inspected.exists
        || proof.is_empty()
        || inspected
            .token
            .as_deref()
            .is_none_or(|t| fingerprint(t) != proof)
        || inspected.release.as_deref() != Some(HOST_IMAGE)
        || !inspected.folders.is_empty()
    {
        return Err("The Space computer could not verify its original disk.".into());
    }
    Ok(())
}

impl Computer {
    /// A cold desk cannot start to fetch an image because another desk
    /// asked. Eligibility requires the correct release to be local already.
    pub(crate) async fn space_capacity(
        &self,
        prefer: Option<Runtime>,
    ) -> Result<ComputerRuntime, HostState> {
        let capacity = self.capacity(prefer).await;
        let runtime = capacity
            .runtime
            .map(Runtime::from_wire)
            .ok_or(HostState::RuntimeNeeded)?;
        if prefer.is_some_and(|x| x != runtime)
            || !self
                .runtimes()
                .await
                .iter()
                .any(|r| r.runtime == runtime.wire() && r.state.ready())
        {
            return Err(HostState::RuntimeNeeded);
        }
        if capacity.source == ComputerCapacitySource::Default
            || capacity.cpus < 2
            || capacity.memory_bytes < 4 * 1024u64.pow(3)
        {
            return Err(HostState::Full);
        }
        let cmd = self
            .bins
            .resolve(runtime.command())
            .ok_or(HostState::RuntimeNeeded)?;
        if !image_present(&cmd, runtime, &image_at(HOST_IMAGE)).await {
            return Err(HostState::Unsupported);
        }
        Ok(runtime.wire())
    }

    pub(crate) async fn space_start(
        &self,
        runtime: ComputerRuntime,
        name: &str,
        proof: &str,
        created: bool,
        record: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<Ready, String> {
        let (runtime, cmd) = pick_runtime(Some(Runtime::from_wire(runtime)), &self.bins).await?;
        let old = inspect(&cmd, runtime, name).await?;
        let digest;
        if old.exists || created {
            verify(&old, proof)?;
            digest = proof.to_owned();
        } else {
            let tag = image_at(HOST_IMAGE);
            if !image_present(&cmd, runtime, &tag).await {
                return Err("Install the Space computer image on this desk.".into());
            }
            // Dots in the volume key keep the local persona namespace disjoint.
            let args = container::creation(runtime, name, &tag, &format!("space.{name}"), None)?;
            let refs: Vec<_> = args.iter().map(String::as_str).collect();
            let token = new_token();
            digest = fingerprint(&token);
            record(&digest)?;
            create(&cmd, &refs, &token).await?;
        }
        if !old.running {
            run(&cmd, &["start", name], COMMAND_TIMEOUT).await?;
        }
        let inspection = inspect(&cmd, runtime, name).await?;
        verify(&inspection, &digest)?;
        let port = inspection.mcp_port.ok_or("Missing Space computer port.")?;
        wait_healthy(port).await?;
        Ok(Ready::new(
            mcp_url(port),
            inspection.token.ok_or("Missing container token.")?,
        ))
    }

    pub(crate) async fn space_stop(
        &self,
        runtime: ComputerRuntime,
        name: &str,
        proof: &str,
        created: bool,
    ) -> Result<(), String> {
        let (runtime, cmd) = pick_runtime(Some(Runtime::from_wire(runtime)), &self.bins).await?;
        let prior = inspect(&cmd, runtime, name).await?;
        if !prior.exists && !created {
            return Ok(());
        }
        verify(&prior, proof)?;
        if prior.running {
            run(&cmd, &["stop", name], STOP_TIMEOUT).await?;
            if inspect(&cmd, runtime, name).await?.running {
                return Err("The computer did not stop.".into());
            }
        }
        Ok(())
    }

    #[cfg(all(test, target_os = "macos"))]
    pub(crate) async fn discard_test_disk(
        &self,
        runtime: ComputerRuntime,
        name: &str,
        proof: &str,
    ) {
        let (runtime, cmd) = pick_runtime(Some(Runtime::from_wire(runtime)), &self.bins)
            .await
            .unwrap();
        assert_eq!(runtime, Runtime::AppleContainer);
        assert!(name.starts_with("hotline-space-"));
        let current = inspect(&cmd, runtime, name).await.unwrap();
        if !current.exists {
            return;
        }
        verify(&current, proof).unwrap();
        assert!(!current.running);
        run(&cmd, &["rm", name], COMMAND_TIMEOUT).await.unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_containers_only_get_private_storage_and_fixed_limits() {
        for runtime in [Runtime::Docker, Runtime::Podman, Runtime::AppleContainer] {
            let args = container::creation(
                runtime,
                "hotline-space-test",
                &image_at(HOST_IMAGE),
                "space.test",
                None,
            )
            .unwrap();
            let mounts: Vec<_> = args
                .windows(2)
                .filter_map(|p| (p[0] == "-v").then_some(&p[1]))
                .collect();
            assert_eq!(
                mounts.len(),
                if runtime == Runtime::AppleContainer {
                    0
                } else {
                    3
                }
            );
            assert!(mounts.iter().all(|m| m.contains("space.test:")
                && !m.starts_with('/')
                && !m.contains(NIX_VOLUME)));
            assert!(args.windows(2).any(|a| a == ["--memory", "4g"]));
            assert!(args.windows(2).any(|a| a == ["--cpus", "2"]));
        }
    }
}

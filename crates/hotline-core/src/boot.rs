//! The desk's boot, once, for the app and for `hotline serve`.
//!
//! The order is what a room needs: the room's lock is already held, so a
//! restore the last run staged is finished, the store is claimed (a room
//! made with one secret store is refused under the other rather than opened
//! empty), the desk opens (which starts its
//! scheduler and settles what the last run left), Remote opens and restores
//! for phones, and the loopback Door binds behind a fresh token and starts
//! serving. Each step that fails is an error for the shell to report and exit
//! on; nothing here starts an empty room or rewrites a file it could not read.
//!
//! What differs between the shells is in the arguments: the store, and for a
//! server its network and whether it runs agents at all. A server that runs
//! only a relay opens Remote and a Door that administers it, and no room.

#[cfg(unix)]
use crate::credentials::FileStore;
use crate::credentials::{Backend, NativeStore, SecretStore, claim_backend};
use crate::desk::Desk;
use crate::remote::{Remote, ServeOptions};
use crate::room_lock::RoomLock;
use crate::wire::{Agents, Door, Parts};
use std::path::Path;
use std::sync::Arc;

/// Why a desk whose Space could not be settled did not open, and what to do.
const UNSETTLED: &str = "this desk's room could not be read whole, so Hotline stopped before joining its Space. Opening Hotline again usually repairs it: a change cut off by a crash is left out as the room opens.";

/// How `hotline serve` differs from the app's desk.
pub struct Served {
    /// Whether the room opens; without it the server runs only a relay.
    pub agents: bool,
    pub options: ServeOptions,
}

/// What a boot stood up. The Door is already serving on `port`.
pub struct Booted {
    /// None only for a server that runs only a relay.
    pub desk: Option<Arc<Desk>>,
    pub remote: Arc<Remote>,
    /// The Door's token, for this process alone.
    pub token: String,
    pub port: u16,
}

/// Boots the room at `root`, whose lock the caller holds for as long as the
/// desk runs. Called inside a Tokio runtime, because the room spawns its
/// background work as it opens.
pub async fn boot(
    root: &Path,
    held: &RoomLock,
    backend: Backend,
    served: Option<Served>,
) -> Result<Booted, String> {
    // A restore the last run staged is finished before anything opens the
    // room it replaces (`backup::apply`).
    if let Some(done) = crate::backup::apply(root, held)? {
        eprintln!("[startup] restored the backup {}", done.file);
    }
    claim_backend(root, backend).map_err(|error| error.to_string())?;
    let store: Arc<dyn SecretStore> = match backend {
        #[cfg(unix)]
        Backend::File => Arc::new(
            FileStore::open(root)
                .map_err(|error| format!("the file store did not open: {error}"))?,
        ),
        // The file store is the headless desk's, and that is Unix only.
        #[cfg(not(unix))]
        Backend::File => return Err("the file store is only on Linux and macOS".into()),
        Backend::Native => Arc::new(NativeStore),
    };
    let agents = served.as_ref().is_none_or(|served| served.agents);
    let desk = if agents {
        Some(Arc::new(
            Desk::open_with_store(root, store.clone())
                .map_err(|error| format!("the desk did not open: {error}"))?,
        ))
    } else {
        None
    };
    // The real desk looks at its agents' models and sign-in as it starts,
    // quietly, so the picker never waits on them.
    if let Some(desk) = &desk {
        // Settling the Space reads the room strictly and may write to it.
        // A desk that cannot is not opened at all: the member list it would
        // run on is not whole, so nothing here may admit, listen, dial or
        // fall back to a route by it. A crash in the middle of an append
        // leaves a torn last line, which holds the room read-only for this
        // run (`load_home_fence`); opening the desk has already left that
        // line out (`Room::settle` compacts the room), so the next start
        // reads the room whole.
        let installed = root
            .join("remote.json")
            .try_exists()
            .map_err(|error| error.to_string())?;
        crate::spaces::bootstrap(
            &desk.log,
            served.is_some(),
            installed,
            &crate::remote::desktop_name(),
        )
        .map_err(|error| format!("{UNSETTLED} ({error})"))?;
        desk.look_at_agents();
        // And at the models it knows: models.dev and the providers' own
        // lists, when the last look is half a day old.
        desk.refresh_models_in_background();
        // A server reads no browser of the machine it runs on.
        if served.is_some() {
            desk.share_no_cookies();
        }
    }
    let room = desk.as_ref().map(|desk| Agents {
        log: desk.log.clone(),
        room: desk.clone(),
        parts: desk.parts(),
    });
    let remote = match (served, room) {
        (Some(served), room) => Remote::open_served_with_store(root, room, store, served.options),
        (None, Some(room)) => Remote::open_with_store(root, room, store),
        (None, None) => unreachable!("a desk that is not served always opens its room"),
    }
    .map_err(|error| format!("remote access settings did not open: {error}"))?;
    remote
        .ensure_solo_root()
        .map_err(|error| format!("{UNSETTLED} ({error})"))?;
    remote
        .migrate_legacy_comms()
        .map_err(|error| format!("{UNSETTLED} ({error})"))?;
    remote
        .ensure_snapshot_for_boot()
        .map_err(|error| format!("{UNSETTLED} ({error})"))?;
    // Not a reason to stay closed: a desk that cannot offer its settings
    // now offers them at its next start, and keeps its own until then.
    if let Err(error) = remote.publish_space_settings() {
        eprintln!("[space] the settings this Space keeps did not settle at start: {error}");
    }
    remote.restore().await;

    let token = token().map_err(|error| format!("no token could be made: {error}"))?;
    let door = match &desk {
        Some(desk) => Door::bind(
            desk.log.clone(),
            token.clone(),
            desk.clone(),
            Parts {
                remote: Arc::downgrade(&remote),
                ..desk.parts()
            },
        ),
        None => Door::bind_relay(token.clone(), remote.clone()),
    }
    .map_err(|error| format!("the door did not bind: {error}"))?;
    let port = door.port();
    tokio::spawn(async move {
        if let Err(error) = door.run().await {
            eprintln!("[door] stopped: {error}");
        }
    });
    Ok(Booted {
        desk,
        remote,
        token,
        port,
    })
}

/// 32 bytes from the OS random source, as hex. When the source fails the
/// boot fails: a weaker token would let another local process into the room.
fn token() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)?;
    Ok(hex::encode(bytes))
}

// On the file store, which keeps a test off the machine's own keychain.
#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A boot over a `remote.json` it cannot read fails, binds nothing, and
    /// leaves the file as it was for the person to look at.
    #[tokio::test(flavor = "multi_thread")]
    async fn unreadable_remote_settings_stop_the_boot_and_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let held = RoomLock::take(root).unwrap();
        let broken = br#"{"enabled": tr"#;
        std::fs::write(root.join("remote.json"), broken).unwrap();
        let Err(error) = boot(root, &held, Backend::File, None).await else {
            panic!("the boot went on over unreadable settings")
        };
        assert!(
            error.starts_with("remote access settings did not open"),
            "{error}"
        );
        assert_eq!(std::fs::read(root.join("remote.json")).unwrap(), broken);
    }

    /// A runtime of a boot's own: shutting it down ends everything that
    /// boot started, as quitting the app does, before the next one opens.
    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
    }

    fn tear(root: &Path) {
        let mut room = std::fs::OpenOptions::new()
            .append(true)
            .open(root.join("room.jsonl"))
            .unwrap();
        std::io::Write::write_all(
            &mut room,
            br#"{"kind":"persona","id":"torn","backendId":"cur"#,
        )
        .unwrap();
    }

    fn room_reads_whole(root: &Path) -> bool {
        crate::log::Log::open(root)
            .try_load_strict(&crate::log::StreamId::Room)
            .is_ok()
    }

    /// A crash in the middle of an append leaves the room's last line torn.
    /// The first start cannot settle a Space over it and stops, saying so;
    /// opening the desk has already left that line out, so the next start
    /// opens.
    #[test]
    fn a_room_with_a_torn_last_line_stops_the_boot_and_the_next_start_opens() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let held = RoomLock::take(root).unwrap();
        std::fs::write(
            root.join("room.jsonl"),
            concat!(r#"{"kind":"setting","id":"theme","value":"dark"}"#, "\n"),
        )
        .unwrap();
        tear(root);
        let first = runtime();
        let Err(error) = first.block_on(boot(root, &held, Backend::File, None)) else {
            panic!("the boot went on over a room it could not settle a Space in")
        };
        first.shutdown_timeout(std::time::Duration::from_secs(5));
        assert!(error.starts_with(UNSETTLED), "{error}");
        assert!(room_reads_whole(root));

        let second = runtime();
        second.block_on(async {
            let booted = boot(root, &held, Backend::File, None).await.unwrap();
            let log = &booted.desk.as_ref().unwrap().log;
            assert!(crate::spaces::stored(log).is_ok());
            assert!(!log.move_blocked());
            std::net::TcpStream::connect(("127.0.0.1", booted.port)).unwrap();
        });
        second.shutdown_timeout(std::time::Duration::from_secs(5));
    }

    /// A desk admitted to its Space, its Relay cleared, whose room the next
    /// start cannot read whole: the boot stops before Remote opens, so it
    /// listens for nobody, admits nobody and dials no route, cached or not.
    /// A room the start could repair opens as it was, the clear and all.
    #[test]
    fn an_admitted_desk_whose_room_cannot_be_read_whole_admits_nobody_and_dials_no_route() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let held = RoomLock::take(root).unwrap();
        let first = runtime();
        let listener = first.block_on(async {
            let booted = boot(root, &held, Backend::File, None).await.unwrap();
            let log = &booted.desk.as_ref().unwrap().log;
            crate::spaces::ensure(log).unwrap();
            let members = booted.remote.found_members().unwrap();
            assert_eq!(members.desks.len(), 1);
            let clear = crate::contract::DeskTagChange::ChooseRelay {
                previous: None,
                route: None,
            };
            booted.remote.desk_tags(Some(&clear), None).unwrap();
            cleared(&booted);
            booted.remote.configure(true, "all").await.unwrap();
            let listener = listening(&booted);
            std::net::TcpStream::connect(listener).unwrap();
            listener
        });
        first.shutdown_timeout(std::time::Duration::from_secs(5));
        assert!(std::net::TcpStream::connect(listener).is_err());

        // Torn, and the start cannot write the room to leave the line out.
        tear(root);
        let room = root.join("room.jsonl");
        let mut permissions = std::fs::metadata(&room).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&room, permissions.clone()).unwrap();
        let second = runtime();
        let Err(error) = second.block_on(async {
            let booted = boot(root, &held, Backend::File, None).await;
            // Nothing came up to listen on the desk's Remote address.
            assert!(std::net::TcpStream::connect(listener).is_err());
            booted.map(drop)
        }) else {
            panic!("an admitted desk went on over a room it could not read whole")
        };
        second.shutdown_timeout(std::time::Duration::from_secs(5));
        assert!(error.starts_with(UNSETTLED), "{error}");
        assert!(!room_reads_whole(root));

        std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o600);
        std::fs::set_permissions(&room, permissions).unwrap();
        let third = runtime();
        third.block_on(async {
            let booted = boot(root, &held, Backend::File, None).await.unwrap();
            assert!(room_reads_whole(root));
            cleared(&booted);
            until_listening(listener).await;
        });
        third.shutdown_timeout(std::time::Duration::from_secs(5));
    }

    /// This desk's Space has a signed Relay choice, and it is a clear: no
    /// Relay is registered with.
    fn cleared(booted: &Booted) {
        let relay = booted
            .remote
            .desk_tags(None, None)
            .unwrap()
            .space_relay
            .unwrap();
        assert!(relay.revision.is_some());
        assert!(!relay.registered);
        assert!(booted.remote.status().relay.is_none());
    }

    /// The loopback address of this desk's Remote listener.
    fn listening(booted: &Booted) -> std::net::SocketAddr {
        let endpoint = booted.remote.status().endpoint.unwrap();
        let port = endpoint.rsplit(':').next().unwrap().parse().unwrap();
        std::net::SocketAddr::from(([127, 0, 0, 1], port))
    }

    async fn until_listening(listener: std::net::SocketAddr) {
        for _ in 0..100 {
            if std::net::TcpStream::connect(listener).is_ok() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("the Remote listener did not come back");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_desk_boots_with_its_door_serving_behind_a_full_token() {
        let dir = tempfile::tempdir().unwrap();
        let held = RoomLock::take(dir.path()).unwrap();
        let booted = boot(dir.path(), &held, Backend::File, None).await.unwrap();
        assert!(booted.desk.is_some());
        assert_eq!(booted.token.len(), 64);
        assert!(booted.token.bytes().all(|byte| byte.is_ascii_hexdigit()));
        std::net::TcpStream::connect(("127.0.0.1", booted.port)).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn solo_space_mints_its_root_on_setup_and_on_boot() {
        // A fresh desktop is rooted before the window opens.
        let dir = tempfile::tempdir().unwrap();
        let held = RoomLock::take(dir.path()).unwrap();
        let booted = boot(dir.path(), &held, Backend::File, None).await.unwrap();
        let log = &booted.desk.as_ref().unwrap().log;
        let status = booted.remote.space_setup(None, None).unwrap();
        assert_eq!(status["space"]["name"], "Personal");
        assert_eq!(status["upgraded"], false);
        let members = crate::members::members(log, &crate::remote::members::verify)
            .unwrap()
            .expect("first boot must immediately pin a root");
        assert_eq!(members.desks.len(), 1);
        drop(booted);
        drop(held);

        // Pre-existing unrooted solo Space -> rooted automatically on boot.
        let dir2 = tempfile::tempdir().unwrap();
        let log2 = crate::log::Log::open(dir2.path());
        crate::spaces::ensure(&log2).unwrap();
        assert!(
            crate::members::members(&log2, &crate::remote::members::verify)
                .unwrap()
                .is_none()
        );
        let held2 = RoomLock::take(dir2.path()).unwrap();
        let booted2 = boot(dir2.path(), &held2, Backend::File, None)
            .await
            .unwrap();
        let members2 = crate::members::members(
            &booted2.desk.as_ref().unwrap().log,
            &crate::remote::members::verify,
        )
        .unwrap()
        .expect("boot must mint root for an unrooted solo Space");
        assert_eq!(members2.desks.len(), 1);
    }
}

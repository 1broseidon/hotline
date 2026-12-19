//! Real Space and encrypted links. All but the opt-in container trial
//! replace only the local runtime executable and its loopback MCP peer.
use super::{
    fixture::{owner_command, pair},
    *,
};
use crate::computer::{Computer, fixtures};
use crate::contract::{ComputerState, HostPin, HostState, Persona};
#[cfg(target_os = "macos")]
use crate::remote::ScreenFrame;
use crate::remote::{ComputeRoute, Wanted};
use axum::http::{HeaderMap, Method};

mod answer;
mod placing;
mod screen;

/// A desk with no container runtime of its own, whatever machine the test
/// runs on, so Automatic looks to the Space.
pub(super) fn no_runtime(desk: &Linked) {
    desk.remote
        .install_host_runtime(Computer::with_path(desk.root.path().join("no-runtime")));
}

/// Places the desk's first teammate on `pin`, or by Automatic on a desk
/// that cannot run a computer itself while another desk offers.
pub(super) async fn configure(
    home: &Linked,
    root: &str,
    pin: Option<HostPin>,
) -> (Persona, String) {
    let mut person = crate::room::roster(&home.log).remove(0);
    let wanted = pin.map_or(Wanted::Automatic, Wanted::Desk);
    let computer = home
        .remote
        .plan_computer(root, &person, None, wanted, true)
        .await
        .unwrap()
        .computer;
    let workload = computer.workload.clone().unwrap();
    person.computer = Some(computer);
    crate::room::append_persona(&home.log, &person).unwrap();
    (person, workload)
}

pub(super) async fn fake(desk: &Linked) -> tokio::task::JoinHandle<()> {
    screen::container(desk).await.0
}

pub(super) async fn list(route: &ComputeRoute) -> Result<String, String> {
    let mut headers = HeaderMap::new();
    headers.insert("authorization", "Bearer home-not-for-host".parse().unwrap());
    headers.insert("x-private", "private".parse().unwrap());
    let reply = route
        .dispatch(
            &Method::POST,
            &headers,
            br#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
        )
        .await?;
    assert!(reply.status().is_success());
    let bytes = axum::body::to_bytes(reply.into_body(), 1024 * 1024)
        .await
        .unwrap();
    String::from_utf8(bytes.to_vec()).map_err(message)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_starts_one_disk_and_a_private_bearer() {
    let (home, host, me, pin, root) = pair().await;
    let runtime = fake(&host).await;
    no_runtime(&home);
    host.remote.offer_space(&root, true).await.unwrap();
    let (ada, work) = configure(&home, &root, None).await;
    host.remote.offer_space(&root, false).await.unwrap();
    let unavailable = home.remote.computer_route(&ada, &work).await.err().unwrap();
    assert!(unavailable.contains("No desk"), "{unavailable}");
    assert!(
        host.remote
            .offer_space("some-other-space", true)
            .await
            .is_err()
    );
    host.remote.offer_space(&root, true).await.unwrap();
    let check = home.remote.space_computers().await.unwrap();
    assert_eq!(
        check
            .hosts
            .iter()
            .find(|h| h.id == id(&host))
            .unwrap()
            .state,
        HostState::Available
    );
    let (one, two) = tokio::join!(
        home.remote.computer_route(&ada, &work),
        home.remote.computer_route(&ada, &work)
    );
    let one = one.unwrap();
    let two = two.unwrap();
    assert!(list(&one).await.unwrap().contains("tools"));
    assert_eq!(
        home.room.computer_status("ada").await.unwrap().state,
        ComputerState::Running
    );
    // This desk's own window is sent to its own viewer page; the address
    // names no container, port or bearer.
    let status = home.room.computer_status("ada").await.unwrap();
    assert_eq!(
        status.viewer.as_deref(),
        Some("computer.html#desk=local&persona=ada")
    );
    assert!(status.url.is_none());
    // A desk that does not offer cannot be chosen, and the computer stays.
    assert!(
        home.remote
            .plan_computer(&root, &ada, Some(&work), Wanted::Desk(me.clone()), true)
            .await
            .is_err()
    );
    assert!(list(&one).await.is_ok());
    assert!(
        home.remote
            .computer_route(&ada, &Uuid::new_v4().to_string())
            .await
            .is_err()
    );
    let commands = || fs::read_to_string(host.root.path().join("argv.log")).unwrap();
    assert_eq!(
        commands()
            .lines()
            .filter(|l| l.starts_with("create "))
            .count(),
        1
    );
    assert!(!commands().contains("hotline-nix-glibc"));
    assert!(!commands().contains(&ada.cwd));
    home.room.computer_stop("ada").await.unwrap();
    assert!(list(&two).await.is_err());
    let restarted = home.remote.computer_route(&ada, &work).await.unwrap();
    assert!(list(&restarted).await.is_ok());
    assert!(list(&one).await.is_err());
    assert_eq!(
        commands()
            .lines()
            .filter(|l| l.starts_with("create "))
            .count(),
        1
    );
    assert!(!commands().lines().any(|l| l.starts_with("rm ")));
    host.remote.pause_hosted(&work).await.unwrap();
    assert!(list(&restarted).await.is_err());
    assert!(home.remote.computer_route(&ada, &work).await.is_err());
    assert!(
        home.remote
            .computer_place("ada")
            .await
            .unwrap()
            .reason
            .as_deref()
            .is_some_and(|r| r.contains("paused"))
    );
    assert!(host.remote.space_computers().await.unwrap().hosted[0].paused);
    host.remote.resume_hosted(&work).await.unwrap();
    let resumed = home.remote.computer_route(&ada, &work).await.unwrap();
    assert!(list(&resumed).await.is_ok());
    host.remote.offer_space(&root, false).await.unwrap();
    assert!(list(&resumed).await.is_err());
    assert!(list(&restarted).await.is_err());
    assert_eq!(
        fs::read_to_string(host.root.path().join("state"))
            .unwrap()
            .trim(),
        "stopped"
    );
    assert!(home.remote.computer_route(&ada, &work).await.is_err());
    assert_eq!(
        home.remote.computer_place("ada").await.unwrap().on,
        Some(pin.desk)
    );
    runtime.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pin_waits_through_sleep_and_the_reservation_survives_reopening_home() {
    let (home, host, _, pin, root) = pair().await;
    let runtime = fake(&host).await;
    host.remote.offer_space(&root, true).await.unwrap();
    let (ada, work) = configure(&home, &root, Some(pin.clone())).await;
    let route = home.remote.computer_route(&ada, &work).await.unwrap();
    assert!(list(&route).await.is_ok());
    home.room.computer_stop("ada").await.unwrap();
    runtime.abort();
    let sleeping = put_to_sleep(host, &[&id(&home)]).await;
    until("offline pin", || {
        home.room.links().live_generation(&pin.desk).is_none()
    })
    .await;
    assert!(home.remote.computer_route(&ada, &work).await.is_err());
    assert!(list(&route).await.is_err());
    let view = home.remote.computer_place("ada").await.unwrap();
    assert_eq!(view.chosen, Some(pin.desk.clone()));
    assert!(view.reason.as_deref().unwrap().contains("reconnect"));
    // The desk that keeps its files is still listed, as offline.
    let kept = view.desks.iter().find(|d| d.id == pin.desk).unwrap();
    assert!(kept.files);
    assert_eq!(kept.state, HostState::Offline);
    let home = put_to_sleep(home, &[&pin.desk]).await.wake().await;
    assert!(home.remote.computer_route(&ada, &work).await.is_err());
    let host = sleeping.wake_server().await;
    until("pin is back", || knows_on(&home, &id(&host), "Bob")).await;
    let runtime = fake(&host).await;
    // The test runtime rebooted with its disk absent. The original
    // assignment must be retained. Recreating it would lose stored work.
    assert!(home.remote.computer_route(&ada, &work).await.is_err());
    assert_eq!(
        home.remote.computer_place("ada").await.unwrap().on,
        Some(pin.desk)
    );
    let args = fs::read_to_string(host.root.path().join("argv.log")).unwrap();
    assert_eq!(args.lines().filter(|l| l.starts_with("create ")).count(), 1);
    runtime.abort();
}

#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires the locally installed 0.13.0 Apple container image and an isolated test workload"]
async fn a_hosted_apple_container_serves_mcp_and_keeps_its_original_disk() {
    let (home, host, me, pin, root) = pair().await;
    std::os::unix::fs::symlink(
        "/usr/local/bin/container",
        host.root.path().join("container"),
    )
    .unwrap();
    host.remote
        .install_host_runtime(Computer::with_path(host.root.path().as_os_str()));
    host.remote.offer_space(&root, true).await.unwrap();
    let (ada, work) = configure(&home, &root, Some(pin.clone())).await;
    let result: Result<(), String> = async {
        let first = home.remote.computer_route(&ada, &work).await?;
        disk_probe(&first, true).await?;
        screen_probe(&home).await?;
        home.room.computer_stop("ada").await?;
        let again = home.remote.computer_route(&ada, &work).await?;
        disk_probe(&again, false).await?;
        if list(&first).await.is_ok() {
            return Err("old handle was still live".into());
        }
        let sleeping = put_to_sleep(home, &[&pin.desk]).await;
        tokio::time::timeout(Duration::from_secs(60), async {
            while !host.remote.fixture_stopped(&work) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .map_err(|_| "Host did not confirm shutdown after losing Home.")?;
        if list(&again).await.is_ok() {
            return Err("disconnected handle was still live".into());
        }
        let home = sleeping.wake().await;
        tokio::time::timeout(ANSWER, async {
            while !knows_on(&host, &me.desk, "Ada") || !knows_on(&home, &pin.desk, "Bob") {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .map_err(|_| "Home did not reconnect.")?;
        let returned = home.remote.computer_route(&ada, &work).await?;
        disk_probe(&returned, false).await?;
        if list(&again).await.is_ok() {
            return Err("stale handle revived on reconnect".into());
        }
        home.room.computer_stop("ada").await?;
        Ok(())
    }
    .await;
    let shutdown = host.remote.offer_space(&root, false).await;
    host.remote.discard_fixture(&work).await;
    shutdown.unwrap();
    result.unwrap();
}

/// The real container's screen socket, opened by the host and read on the
/// desk that controls the teammate: one frame, and a screenshot.
#[cfg(target_os = "macos")]
async fn screen_probe(home: &Linked) -> Result<(), String> {
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
    let mut viewer = home.remote.open_viewer("ada").await?;
    let frame = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match viewer.frames.recv().await {
                Some(ScreenFrame::Binary(frame)) => break Ok(frame),
                Some(ScreenFrame::Text(_)) => {}
                None => break Err("The screen closed before its first frame."),
            }
        }
    })
    .await
    .map_err(|_| "No frame of the real screen arrived.")??;
    if frame.get(12..20) != Some(PNG) {
        return Err(format!("A frame of {} bytes held no picture.", frame.len()));
    }
    let shot = home.remote.space_screenshot("ada", None, None).await?;
    if !shot.starts_with(PNG) {
        return Err(format!(
            "A screenshot of {} bytes was no picture.",
            shot.len()
        ));
    }
    eprintln!(
        "real screen: a frame of {} bytes, a screenshot of {} bytes",
        frame.len(),
        shot.len()
    );
    Ok(())
}

#[cfg(target_os = "macos")]
async fn disk_probe(route: &ComputeRoute, write: bool) -> Result<(), String> {
    let mut headers = HeaderMap::new();
    let command = if write {
        "printf 'retained-%s' 'PrivateDisk' > ~/proof && echo saved"
    } else {
        "cat ~/proof"
    };
    for body in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"trial","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"shell","arguments":{"action":"exec","command":command,"wait_ms":5000}}}),
    ] {
        let reply = route
            .dispatch(&Method::POST, &headers, body.to_string().as_bytes())
            .await?;
        if !reply.status().is_success() {
            return Err(format!(
                "{} failed with HTTP {}",
                body["method"],
                reply.status()
            ));
        }
        if let Some(session) = reply.headers().get("mcp-session-id") {
            headers.insert("mcp-session-id", session.clone());
        }
        headers.insert("mcp-protocol-version", "2025-06-18".parse().unwrap());
        let bytes = axum::body::to_bytes(reply.into_body(), 1024 * 1024)
            .await
            .map_err(message)?;
        let s = String::from_utf8_lossy(&bytes);
        let want = match body["id"].as_i64() {
            Some(1) => "protocolVersion",
            Some(2) => "shell",
            Some(3) if write => "saved",
            Some(3) => "retained-PrivateDisk",
            _ => continue,
        };
        if !s.contains(want) {
            return Err(format!(
                "{} did not return the expected marker ({} bytes)",
                body["method"],
                bytes.len()
            ));
        }
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn losing_the_link_stops_work_even_if_the_host_stays_awake() {
    let (home, host, me, pin, root) = pair().await;
    let runtime = fake(&host).await;
    host.remote.offer_space(&root, true).await.unwrap();
    let (ada, work) = configure(&home, &root, Some(pin.clone())).await;
    let first = home.remote.computer_route(&ada, &work).await.unwrap();
    assert!(list(&first).await.is_ok());
    let sleeping = put_to_sleep(home, &[&pin.desk]).await;
    let state = host.root.path().join("state");
    until("computer stops when Home disappears", || {
        fs::read_to_string(&state).unwrap_or_default().trim() == "stopped"
    })
    .await;
    assert!(list(&first).await.is_err());
    let home = sleeping.wake().await;
    until("Home reconnected", || {
        knows_on(&host, &me.desk, "Ada")
            && knows_on(&home, &pin.desk, "Bob")
            && home.room.links().theirs(&pin.desk) == Some(crate::contract::LinkSide::On)
            && home.room.links().takes(&pin.desk, linked::SPACE_COMPUTE) == Some(true)
    })
    .await;
    let again = home.remote.computer_route(&ada, &work).await.unwrap();
    assert!(list(&again).await.is_ok());
    assert!(list(&first).await.is_err());
    assert_eq!(
        fs::read_to_string(host.root.path().join("argv.log"))
            .unwrap()
            .lines()
            .filter(|l| l.starts_with("create "))
            .count(),
        1
    );
    home.room.computer_stop("ada").await.unwrap();
    runtime.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_the_placement_picker_can_select_the_workload_and_off_stops_it() {
    let (home, host, _, pin, root) = pair().await;
    let runtime = fake(&host).await;
    host.remote.offer_space(&root, true).await.unwrap();
    let place = json!({"root":root,"personaId":"ada","enabled":true,"pin":pin});
    owner_command(&home, "spaces.place", place.clone())
        .await
        .unwrap();
    let view = owner_command(&home, "spaces.placement", json!({"personaId":"ada"}))
        .await
        .unwrap();
    let work = view["workload"].as_str().unwrap();
    // A placement names the computer it changes; one that names none is stale.
    assert!(owner_command(&home, "spaces.place", place).await.is_err());
    assert!(
        owner_command(
            &home,
            "persona.update",
            json!({"id":"ada","patch":{"computer":{"enabled":true}}})
        )
        .await
        .is_err()
    );
    let ada = crate::room::roster(&home.log).remove(0);
    assert!(home.room.computer_up("ada", |_| {}).await.is_err());
    let route = home.remote.computer_route(&ada, work).await.unwrap();
    assert!(list(&route).await.is_ok());
    owner_command(
        &home,
        "spaces.place",
        json!({"root":root,"personaId":"ada","enabled":false,"workload":work}),
    )
    .await
    .unwrap();
    assert!(list(&route).await.is_err());
    assert!(home.remote.computer_route(&ada, work).await.is_err());
    assert_eq!(
        fs::read_to_string(host.root.path().join("state"))
            .unwrap()
            .trim(),
        "stopped"
    );
    runtime.abort();
}

/// Laszlo's case: a teammate lives on a server and its computer runs on
/// the owner's desktop. The server places, starts and stops it; the
/// desktop that is Home only offers the capacity.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_teammate_away_from_home_runs_its_computer_on_an_offered_desk() {
    let (home, host, me, pin, root) = pair().await;
    let runtime = fake(&home).await;
    let before = host.remote.space_computers().await.unwrap();
    assert_eq!(
        before.hosts.iter().find(|h| h.id == me.desk).unwrap().state,
        HostState::NotShared
    );
    // Bob first tried his own computer, on a desk with no runtime.
    no_runtime(&host);
    let mut own = crate::room::roster(&host.log).remove(0);
    own.computer = Some(crate::contract::PersonaComputer {
        enabled: true,
        workload: None,
        image: None,
        memory: None,
        cpus: None,
        pids: None,
        mounts: None,
    });
    crate::room::append_persona(&host.log, &own).unwrap();
    home.remote.offer_space(&root, true).await.unwrap();
    let view = host.remote.space_computers().await.unwrap();
    let place = host.remote.computer_place("bob").await.unwrap();
    assert_eq!(
        (place.workload, place.chosen, place.on, place.reason),
        (None, None, Some(pin.desk.clone()), None)
    );
    assert_eq!(view.home, Some(me.desk.clone()));
    assert_eq!(
        view.hosts.iter().find(|h| h.id == me.desk).unwrap().state,
        HostState::Available
    );
    let (bob, work) = configure(&host, &root, Some(me.clone())).await;
    // Home cannot start a computer for a teammate it does not hold.
    assert!(home.remote.computer_route(&bob, &work).await.is_err());
    let route = host.remote.computer_route(&bob, &work).await.unwrap();
    assert!(list(&route).await.is_ok());
    let hosting = home.remote.space_computers().await.unwrap();
    assert_eq!(hosting.hosted.len(), 1);
    assert!(hosting.hosted[0].running);
    // A hosted computer is named by the desk it belongs to, never by its teammate.
    assert_eq!(hosting.hosted[0].controller, pin.desk);
    assert!(!json!(hosting).to_string().contains("Bob"));
    assert_eq!(
        host.remote.computer_place("bob").await.unwrap().on,
        Some(me.desk.clone())
    );
    // The server's own capacity was never used.
    assert!(!host.root.path().join("argv.log").exists());
    assert_ne!(pin.desk, me.desk);
    home.remote.offer_space(&root, false).await.unwrap();
    assert!(list(&route).await.is_err());
    assert_eq!(
        fs::read_to_string(home.root.path().join("state"))
            .unwrap()
            .trim(),
        "stopped"
    );
    assert!(host.remote.computer_route(&bob, &work).await.is_err());
    runtime.abort();
}

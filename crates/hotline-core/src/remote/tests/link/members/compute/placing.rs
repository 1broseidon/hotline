//! Where Automatic puts a teammate's computer, that it stays there, and
//! what a change of desk made by hand does. Real desks and encrypted
//! links; only the container runtime and its MCP peer are stand-ins.
use super::*;
use crate::contract::ComputerPlace;

/// Ada's desk and two servers of its Space, each with a runtime and an
/// offer. Ada's own desk has no runtime. Each server's one teammate is
/// whichever of Bob and Cleo it was made with.
struct Three {
    home: Linked,
    near: Linked,
    far: Linked,
    root: String,
    runtimes: [tokio::task::JoinHandle<()>; 2],
}

impl Three {
    async fn new() -> Self {
        let home = desk("ada", "Ada").await;
        crate::spaces::ensure(&home.log).unwrap();
        home.remote.found_members().unwrap();
        no_runtime(&home);
        let (one, two) = (server("bob", "Bob").await, server("cleo", "Cleo").await);
        // The slower desk has the lower id, so order alone would pick it.
        let (near, far) = if id(&one) < id(&two) {
            (two, one)
        } else {
            (one, two)
        };
        linked_by(&home, &near).await;
        linked_by(&home, &far).await;
        until("Ada's desk and both servers know each other", || {
            [&near, &far].iter().all(|server| {
                home.room.links().takes(&id(server), linked::SPACE_COMPUTE) == Some(true)
                    && knows_on(server, &id(&home), "Ada")
            })
        })
        .await;
        let root = home.remote.space_computers().await.unwrap().root;
        let runtimes = [fake(&near).await, fake(&far).await];
        near.remote.offer_space(&root, true).await.unwrap();
        far.remote.offer_space(&root, true).await.unwrap();
        let three = Self {
            home,
            near,
            far,
            root,
            runtimes,
        };
        three.slow(&three.far, 300).await;
        three
    }

    /// Makes Ada's link to `desk` read as `ms` slower than it measures.
    async fn slow(&self, desk: &Linked, ms: u64) {
        let links = self.home.room.links();
        let there = id(desk);
        until("the link has been measured", || {
            links.latency(&there).is_some()
        })
        .await;
        let generation = links.live_generation(&there).unwrap();
        for _ in 0..64 {
            links.heard_back(&there, generation, Duration::from_millis(ms));
        }
    }

    async fn place(&self, params: Value) -> Result<Value, String> {
        let mut params = params;
        params["root"] = json!(self.root);
        params["personaId"] = json!("ada");
        owner_command(&self.home, "spaces.place", params).await
    }

    async fn placed(&self) -> ComputerPlace {
        self.home.remote.computer_place("ada").await.unwrap()
    }

    fn ada(&self) -> Persona {
        crate::room::roster(&self.home.log).remove(0)
    }

    async fn start(&self) -> Result<ComputeRoute, String> {
        let ada = self.ada();
        let work = ada.computer.as_ref().unwrap().workload.clone().unwrap();
        self.home.remote.computer_route(&ada, &work).await
    }

    fn created(desk: &Linked) -> usize {
        fs::read_to_string(desk.root.path().join("argv.log"))
            .unwrap_or_default()
            .lines()
            .filter(|l| l.starts_with("create "))
            .count()
    }

    fn pin(&self, desk: &Linked) -> Value {
        json!(self.home.remote.member_pin(&id(desk)))
    }

    fn end(self) {
        for runtime in self.runtimes {
            runtime.abort();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn automatic_keeps_a_computer_on_its_own_desk_when_that_can_run_one() {
    let (home, host, me, _, root) = pair().await;
    let runtimes = [fake(&home).await, fake(&host).await];
    host.remote.offer_space(&root, true).await.unwrap();
    owner_command(
        &home,
        "spaces.place",
        json!({"root":root,"personaId":"ada","enabled":true}),
    )
    .await
    .unwrap();
    let ada = crate::room::roster(&home.log).remove(0);
    let computer = ada.computer.unwrap();
    assert!(computer.enabled && computer.workload.is_none());
    let place = home.remote.computer_place("ada").await.unwrap();
    assert_eq!(
        (place.chosen, place.on, place.reason),
        (None, Some(me.desk.clone()), None)
    );
    // Its own desk is listed first, then the desk that offers.
    assert_eq!(
        place.desks.iter().map(|d| &d.id).collect::<Vec<_>>(),
        [&me.desk, &id(&host)]
    );
    // Nothing was written about a teammate that stayed where it lives.
    assert!(!home.root.path().join("space-computers.json").exists());
    assert_eq!(Three::created(&host), 0);
    for runtime in runtimes {
        runtime.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn automatic_takes_the_desk_with_the_lowest_round_trip_and_stays_there() {
    let t = Three::new().await;
    t.place(json!({"enabled":true})).await.unwrap();
    let before = t.placed().await;
    assert_eq!((before.chosen.clone(), before.on.clone()), (None, None));
    assert!(before.workload.is_some() && before.reason.is_none());
    let route = t.start().await.unwrap();
    assert!(list(&route).await.is_ok());
    let place = t.placed().await;
    assert_eq!((place.chosen, place.on), (None, Some(id(&t.near))));
    assert_eq!((Three::created(&t.near), Three::created(&t.far)), (1, 0));
    // The other desk becomes the faster one. The computer does not move,
    // stopped or started again.
    t.home.room.computer_stop("ada").await.unwrap();
    t.slow(&t.near, 900).await;
    let links = t.home.room.links();
    assert!(links.latency(&id(&t.near)) > links.latency(&id(&t.far)));
    let again = t.start().await.unwrap();
    assert!(list(&again).await.is_ok());
    assert_eq!(t.placed().await.on, Some(id(&t.near)));
    // Choosing Automatic again keeps it there too.
    let work = t.ada().computer.unwrap().workload;
    t.place(json!({"enabled":true,"workload":work}))
        .await
        .unwrap();
    assert_eq!(t.ada().computer.unwrap().workload, work);
    assert_eq!(t.placed().await.on, Some(id(&t.near)));
    assert_eq!((Three::created(&t.near), Three::created(&t.far)), (1, 0));
    t.home.room.computer_stop("ada").await.unwrap();
    t.end();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn automatic_skips_a_desk_with_no_room_however_near() {
    let t = Three::new().await;
    // The near desk already runs a computer for its own teammate.
    let near_pin = t.near.remote.member_pin(&id(&t.near));
    let (theirs, work) = configure(&t.near, &t.root, Some(near_pin)).await;
    let busy = t.near.remote.computer_route(&theirs, &work).await.unwrap();
    assert!(list(&busy).await.is_ok());
    t.place(json!({"enabled":true})).await.unwrap();
    let route = t.start().await.unwrap();
    assert!(list(&route).await.is_ok());
    assert_eq!(t.placed().await.on, Some(id(&t.far)));
    // A desk that cannot run this computer now, and keeps none of its
    // files, is not offered as a choice.
    assert!(t.placed().await.desks.iter().all(|d| d.id != id(&t.near)));
    t.home.room.computer_stop("ada").await.unwrap();
    t.near.room.computer_stop(&theirs.id).await.unwrap();
    t.end();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_that_is_away_refuses_plainly_and_nothing_starts_elsewhere() {
    let t = Three::new().await;
    t.place(json!({"enabled":true})).await.unwrap();
    assert!(list(&t.start().await.unwrap()).await.is_ok());
    assert_eq!(t.placed().await.on, Some(id(&t.near)));
    // A running disk makes tag removal a refusal, preserving the original offer.
    assert!(t.near.remote.computer_tag(None).unwrap());
    assert!(
        t.near
            .remote
            .computer_tag(Some(false))
            .unwrap_err()
            .contains("Stop")
    );
    assert!(t.near.remote.computer_tag(None).unwrap());
    // The desk that keeps its files stops offering. The other still offers.
    t.near.remote.offer_space(&t.root, false).await.unwrap();
    let refused = t.start().await.err().unwrap();
    assert!(refused.contains("not offering"), "{refused}");
    let place = t.placed().await;
    assert_eq!(place.on, Some(id(&t.near)));
    assert!(place.reason.as_deref().unwrap().contains("not offering"));
    let kept = place.desks.iter().find(|d| d.id == id(&t.near)).unwrap();
    assert!(kept.files);
    assert_eq!(kept.state, HostState::NotShared);
    assert_eq!(Three::created(&t.far), 0);
    t.end();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_change_by_hand_starts_fresh_and_going_back_returns_to_the_old_disk() {
    let t = Three::new().await;
    t.place(json!({"enabled":true})).await.unwrap();
    let first = t.start().await.unwrap();
    assert!(list(&first).await.is_ok());
    let old = t.ada().computer.unwrap().workload.unwrap();
    // By hand to the other desk: the old computer stops, its disk stays.
    t.place(json!({"enabled":true,"workload":old,"pin":t.pin(&t.far)}))
        .await
        .unwrap();
    assert!(list(&first).await.is_err());
    let new = t.ada().computer.unwrap().workload.unwrap();
    assert_ne!(new, old);
    let second = t.start().await.unwrap();
    assert!(list(&second).await.is_ok());
    assert_eq!((Three::created(&t.near), Three::created(&t.far)), (1, 1));
    let near_log = fs::read_to_string(t.near.root.path().join("argv.log")).unwrap();
    assert!(!near_log.lines().any(|l| l.starts_with("rm ")));
    let kept = t.near.remote.space_computers().await.unwrap().hosted;
    assert_eq!(kept.len(), 1);
    assert!(!kept[0].running);
    let place = t.placed().await;
    assert_eq!(
        (place.chosen, place.on),
        (Some(id(&t.far)), Some(id(&t.far)))
    );
    assert!(place.desks.iter().all(|d| d.files));
    // Back by hand: the same disk as before, and no third one.
    t.place(json!({"enabled":true,"workload":new,"pin":t.pin(&t.near)}))
        .await
        .unwrap();
    assert_eq!(t.ada().computer.unwrap().workload.unwrap(), old);
    assert!(list(&t.start().await.unwrap()).await.is_ok());
    assert_eq!((Three::created(&t.near), Three::created(&t.far)), (1, 1));
    // To its own desk by hand: its own computer, and both disks stay.
    t.place(json!({"enabled":true,"workload":old,"here":true}))
        .await
        .unwrap();
    let own = t.ada().computer.unwrap();
    assert!(own.enabled && own.workload.is_none());
    let place = t.placed().await;
    assert_eq!(
        (place.chosen, place.on),
        (Some(id(&t.home)), Some(id(&t.home)))
    );
    assert_eq!(place.desks.iter().filter(|d| d.files).count(), 3);
    assert_eq!(
        fs::read_to_string(t.near.root.path().join("state"))
            .unwrap()
            .trim(),
        "stopped"
    );
    t.end();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_placement_saved_before_automatic_stays_exactly_where_it_was() {
    let t = Three::new().await;
    // What the build before this one wrote for a pin to the far desk that
    // had started there, and for a teammate with only its own computer.
    let far = t.home.remote.member_pin(&id(&t.far));
    let me = t.home.remote.member_pin(&id(&t.home));
    let work = Uuid::new_v4().to_string();
    fs::write(
        t.home.root.path().join("space-computers.json"),
        json!({"offer":null,"fence":0,"disks":{},"plans":{"ada":{
            "root":t.root,"home":me,"who":"ada","id":work,"pin":far,"assigned":far,
        }}})
        .to_string(),
    )
    .unwrap();
    let mut ada = t.ada();
    ada.computer = Some(crate::contract::PersonaComputer {
        enabled: true,
        workload: Some(work.clone()),
        image: None,
        memory: Some("4g".into()),
        cpus: Some(2.),
        pids: None,
        mounts: None,
    });
    crate::room::append_persona(&t.home.log, &ada).unwrap();
    let place = t.placed().await;
    assert_eq!(
        (place.chosen, place.on, place.reason),
        (Some(id(&t.far)), Some(id(&t.far)), None)
    );
    assert!(list(&t.start().await.unwrap()).await.is_ok());
    assert_eq!((Three::created(&t.near), Three::created(&t.far)), (0, 1));
    t.home.room.computer_stop("ada").await.unwrap();
    // A teammate with only its own computer: Automatic, on its own desk.
    let mut bob = crate::room::roster(&t.near.log).remove(0);
    bob.computer = Some(crate::contract::PersonaComputer {
        enabled: true,
        workload: None,
        image: None,
        memory: None,
        cpus: None,
        pids: None,
        mounts: None,
    });
    crate::room::append_persona(&t.near.log, &bob).unwrap();
    let place = t.near.remote.computer_place(&bob.id).await.unwrap();
    assert_eq!(
        (place.chosen, place.on, place.workload),
        (None, Some(id(&t.near)), None)
    );
    t.end();
}

/// A desk that says it controls a teammate cannot start a computer on a
/// desk that does not offer, whatever it sends.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_cannot_place_a_computer_on_a_desk_that_does_not_offer() {
    let t = Three::new().await;
    t.far.remote.offer_space(&t.root, false).await.unwrap();
    // Ada's desk pins the far desk in its own book and asks it to start.
    let far = t.home.remote.member_pin(&id(&t.far));
    let (ada, work) = configure(&t.home, &t.root, Some(far)).await;
    let refused = t
        .home
        .remote
        .computer_route(&ada, &work)
        .await
        .err()
        .unwrap();
    assert!(refused.contains("not offering"), "{refused}");
    assert_eq!(Three::created(&t.far), 0);
    let hosted = t.far.remote.space_computers().await.unwrap().hosted;
    assert_eq!(hosted, []);
    // And a hand change to it is refused before anything is stopped.
    t.far.remote.offer_space(&t.root, true).await.unwrap();
    let near = t.pin(&t.near);
    t.place(json!({"enabled":true,"workload":work,"pin":near}))
        .await
        .unwrap();
    assert!(list(&t.start().await.unwrap()).await.is_ok());
    t.far.remote.offer_space(&t.root, false).await.unwrap();
    let now = t.ada().computer.unwrap().workload.unwrap();
    let refused = t
        .place(json!({"enabled":true,"workload":now,"pin":t.pin(&t.far)}))
        .await
        .unwrap_err();
    assert!(refused.contains("not offering"), "{refused}");
    assert_eq!(t.ada().computer.unwrap().workload.unwrap(), now);
    assert_eq!(t.placed().await.on, Some(id(&t.near)));
    t.home.room.computer_stop("ada").await.unwrap();
    t.end();
}

/// Every desk of a Space is linked for as long as it is up. Measuring the
/// link and knowing where a computer is must cost an idle Space nothing:
/// no file written and no frame the link did not already send.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_space_at_rest_writes_and_sends_nothing_about_computers() {
    let t = Three::new().await;
    t.place(json!({"enabled":true})).await.unwrap();
    assert!(list(&t.start().await.unwrap()).await.is_ok());
    t.home.room.computer_stop("ada").await.unwrap();
    let book = |desk: &Linked| {
        fs::metadata(desk.root.path().join("space-computers.json"))
            .and_then(|m| m.modified())
            .ok()
    };
    let asked = |desk: &Linked| {
        fs::read_to_string(desk.root.path().join("argv.log"))
            .unwrap_or_default()
            .lines()
            .count()
    };
    tokio::time::sleep(Duration::from_millis(600)).await;
    let desks = [&t.home, &t.near, &t.far];
    let before = (desks.map(book), desks.map(asked));
    assert!(before.0[0].is_some() && before.0[1].is_some());
    let measured = t.home.room.links().latency(&id(&t.near));
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!((desks.map(book), desks.map(asked)), before);
    // The figure moves only when a frame the link sends anyway is
    // answered: its first roster, then a ping every 25 seconds.
    assert_eq!(t.home.room.links().latency(&id(&t.near)), measured);
    t.end();
}

/// A host says how many more computers it can keep only to a controller
/// that reads the figure; one from before it is answered as it always was.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_older_controller_is_never_sent_a_hosts_room() {
    let t = Three::new().await;
    let here = id(&t.home);
    let near = t.home.remote.member_pin(&id(&t.near));
    assert_eq!(t.home.remote.check_places(&near, &t.root).await, Some(8));
    // The same link, with the hello of a desk from before the figure.
    let links = t.near.room.links();
    let older = linked::FEATURES
        .iter()
        .filter(|feature| **feature != linked::SPACE_ROOM)
        .map(ToString::to_string)
        .collect();
    let roster = links.roster(&here).unwrap();
    links.set_roster(&here, roster, older, Some(crate::contract::LinkSide::On));
    assert_eq!(t.home.remote.check_places(&near, &t.root).await, None);
    // Automatic still places a computer there.
    t.place(json!({"enabled":true})).await.unwrap();
    assert!(list(&t.start().await.unwrap()).await.is_ok());
    assert_eq!(t.placed().await.on, Some(id(&t.near)));
    t.home.room.computer_stop("ada").await.unwrap();
    t.end();
}

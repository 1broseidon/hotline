//! The seat a grant gets from its invitation's kind (task-606 A.3): the
//! desk-only set is the desk's and a paired desktop's, never a phone's. A
//! grant from before kinds keeps what an owner had in 0.52 and is told to
//! pair again only for what is new in 0.53 (task-606, version floor).
use super::*;
use crate::contract::{HumanAnswer, LinkSpaces, PairKind};
use crate::remote::WireRole;

#[test]
fn paired_phones_can_group_their_desks_but_never_change_membership() {
    for seat in [Seat::Phone, Seat::PhoneOwner] {
        assert!(seat.permits(&Command::SpacesStatus {}));
        assert!(!seat.permits(&Command::SpacesRename {
            name: "Work".into()
        }));
    }
    for seat in [Seat::Owner, Seat::Link] {
        assert!(!seat.permits(&Command::SpacesStatus {}));
    }
}

#[test]
fn space_membership_requires_both_the_reserved_id_and_kind() {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    let space = json!({"id": "12345678-1234-4123-8123-123456789abc", "name": "Work"});
    let write = |id, kind, deleted| {
        log.append(
            &StreamId::Room,
            &json!({"id": id, "kind": kind, "space": space, "deleted": deleted}),
        )
        .unwrap();
    };
    write("other", "desk_space", false);
    assert!(crate::spaces::stored(&log).unwrap().is_none());
    write("desk_space", "desk_space", false);
    assert_eq!(crate::spaces::stored(&log).unwrap().unwrap().name, "Work");
    for deleted in [false, true] {
        write("desk_space", "setting", deleted);
        assert!(crate::spaces::stored(&log).is_err());
        assert!(crate::spaces::ensure(&log).is_err());
    }
}

#[tokio::test]
async fn only_a_desk_can_set_or_redirect_a_forced_link_relay() {
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    let room: Arc<dyn RoomHandle> = Arc::new(Quiet::new());
    let agents = crate::wire::Agents {
        log: log.clone(),
        room: room.clone(),
        parts: Parts::default(),
    };
    let store = Arc::new(crate::credentials::MemoryStore::default());
    let remote = crate::remote::Remote::open_with_store(root.path(), agents, store).unwrap();
    let parts = Parts {
        remote: Arc::downgrade(&remote),
        ..Parts::default()
    };
    // Keep Remote off: a saved forced route is protected even while offline.
    std::fs::write(
        root.path().join("relays.json"),
        json!([
            {"deskId":"a", "name":"A", "url":"https://a.invalid", "deskKey":"a"},
            {"deskId":"b", "name":"B", "url":"https://b.invalid", "deskKey":"b"}
        ])
        .to_string(),
    )
    .unwrap();
    let ask = |seat, params: Value| {
        remote_control_answer(
            seat,
            &room,
            &log,
            &parts,
            json!({"id": 1, "cmd": "remote.relay", "params": params}),
        )
    };
    let force = json!({"deskId":"a", "linksRelayOnly":true});
    let change = json!({"deskId":"b"});
    let automatic = json!({"deskId":"b", "linksRelayOnly":false});
    for seat in [Seat::Owner, Seat::PhoneOwner] {
        assert_eq!(ask(seat, change.clone()).await["ok"], true);
        assert_eq!(ask(seat, force.clone()).await["code"], FORBIDDEN);
    }
    assert_eq!(ask(Seat::Desk, force).await["ok"], true);
    for seat in [Seat::Owner, Seat::PhoneOwner, Seat::Phone, Seat::Link] {
        for params in [change.clone(), automatic.clone(), json!({})] {
            let result = ask(seat, params).await;
            assert_eq!(result["code"], FORBIDDEN, "{seat:?}: {result}");
        }
    }
    let saved = remote.status().relay.unwrap();
    assert!(saved.links_relay_only);
    assert_eq!(saved.desk_id, "a");
    assert_eq!(ask(Seat::DesktopOwner, change).await["ok"], true);
    assert!(remote.status().relay.unwrap().links_relay_only);
    assert_eq!(ask(Seat::DesktopOwner, automatic).await["ok"], true);
    assert!(!remote.status().relay.unwrap().links_relay_only);
}

/// Every command of the desk-only set, once each.
fn desk_only() -> Vec<Command> {
    let pairing = |kind| Command::RemotePairing {
        role: None,
        kind: Some(kind),
        id: None,
        cancel: false,
    };
    vec![
        Command::SpacesRename {
            name: "Work".into(),
        },
        Command::SpacesLeave { id: "space".into() },
        Command::SpacesPairPhone {
            id: "space".into(),
            desk_id: "other".into(),
            members: vec![],
        },
        Command::RemoteRelay {
            desk_id: Some("grizzly".into()),
            links_relay_only: Some(true),
        },
        pairing(PairKind::Desktop),
        pairing(PairKind::Desk),
        Command::RemoteConfirm {
            id: "invitation".into(),
            yes: true,
            code: None,
        },
        Command::DesksLink {
            key: "a-key".into(),
            expected: LinkSpaces {
                local: None,
                peer: None,
            },
            desk_id: "grizzly".into(),
        },
        Command::DesksLinkWith {
            link: "hotline://pair?p=x".into(),
        },
        Command::DesksLinkAccept {
            expected: Some(LinkSpaces {
                local: None,
                peer: None,
            }),
            desk_id: "grizzly".into(),
            name: "Grizzly".into(),
            key: "key".into(),
            generation: Some(53),
        },
        Command::DesksUnlink {
            key: "a-key".into(),
            desk_id: "grizzly".into(),
        },
        Command::DesksTakeMessages {
            key: "a-key".into(),
            desk_id: "grizzly".into(),
            on: true,
            quiet: false,
        },
        Command::DesksAnswerComms {
            key: "a-key".into(),
            desk_id: "grizzly".into(),
            allow: true,
        },
        Command::DesksRename {
            key: "a-key".into(),
            desk_id: "grizzly".into(),
            name: "Powerhouse".into(),
        },
        outside_source_answer(),
    ]
}

/// The yes to a teammate's proposal of a standing outside source.
fn outside_source_answer() -> Command {
    Command::HumanAnswer {
        persona_id: "ada".into(),
        action_id: format!("{}card", crate::session::INBOUND_SOURCE_CARD),
        status: HumanAnswer::Done,
        note: None,
    }
}

fn phone_invitation() -> Command {
    Command::RemotePairing {
        role: None,
        kind: Some(PairKind::Phone),
        id: None,
        cancel: false,
    }
}

#[test]
fn owner_phone_is_refused_every_desk_only_command() {
    let phone = Seat::for_device(WireRole::Owner, Some(PairKind::Phone));
    assert_eq!(phone, Seat::PhoneOwner);
    for command in desk_only() {
        assert!(!phone.permits(&command), "{command:?}");
    }
    let link = Command::DesksLink {
        key: "a-key".into(),
        expected: LinkSpaces {
            local: None,
            peer: None,
        },
        desk_id: "grizzly".into(),
    };
    assert_eq!(phone.refusal(&link), "Do this at a desk.");
    // The rest of the owner set stands for both.
    for seat in [phone, Seat::for_device(WireRole::Owner, None)] {
        assert!(seat.permits(&phone_invitation()));
        assert!(seat.permits(&Command::DesksLinks {}));
        assert!(seat.permits(&Command::MobilePushRegister {
            token: "t".into(),
            platform: "ios".into(),
        }));
    }
}

/// The owner set of 0.52, word for word from `Seat::permits` at the tag
/// `desktop-v0.52.0` (`wire/seat.rs`): everything the desk runs but what only
/// a linked desk sends, a backup and an agent's sign-in.
fn owner_in_052(command: &Command) -> bool {
    !matches!(
        command,
        Command::FederationRoster { .. }
            | Command::FederationDeliver { .. }
            | Command::FederationUnlink {}
            | Command::FederationAskComms {}
            | Command::BackupCreate { .. }
            | Command::BackupInspect { .. }
            | Command::BackupStatus {}
            | Command::BackupRelease {}
            | Command::BackendAuthStart { .. }
            | Command::BackendAuthPoll { .. }
            | Command::BackendAuthInput { .. }
            | Command::BackendAuthCancel { .. }
    )
}

/// Each command of the desk-only set, and whether 0.52 had it: at the tag,
/// `remote.pairing` had no kind, and `remote.confirm` and `desks.link_with`
/// did not exist; the link commands and the outside-source card did.
fn desk_only_in_052() -> Vec<(Command, bool)> {
    desk_only()
        .into_iter()
        .map(|command| {
            let new = matches!(
                command,
                Command::RemotePairing { kind: Some(_), .. }
                    | Command::RemoteConfirm { .. }
                    | Command::RemoteRelay {
                        links_relay_only: Some(_),
                        ..
                    }
                    | Command::SpacesRename { .. }
                    | Command::SpacesLeave { .. }
                    | Command::SpacesPairPhone { .. }
                    | Command::DesksLinkWith { .. }
            );
            (command, !new)
        })
        .collect()
}

/// The owner's ruling (task-606, version floor): a pairing made before 0.53
/// keeps what it could do in 0.52, and gets nothing new. Each command of the
/// desk-only set is run as 0.52 ran it for an owner, and what 0.53 added is
/// refused with the same few words.
#[test]
fn a_grant_from_before_kinds_keeps_each_052_command_and_is_refused_each_new_one() {
    let before_kinds = Seat::for_device(WireRole::Owner, None);
    assert_eq!(before_kinds, Seat::Owner);
    let table = desk_only_in_052();
    // Seven of the desk-only set were 0.52's, eight are new, including Space phone pairing.
    assert_eq!(table.iter().filter(|(_, old)| *old).count(), 7);
    assert_eq!(table.iter().filter(|(_, old)| !*old).count(), 8);
    for (command, in_052) in &table {
        let kept = *in_052 && owner_in_052(command);
        assert_eq!(before_kinds.permits(command), kept, "{command:?}");
        if !kept {
            assert_eq!(before_kinds.refusal(command), "Desk only, or pair again.");
        }
    }
    // A phone's invitation, with or without its kind, is 0.52's too.
    assert!(before_kinds.permits(&phone_invitation()));
    assert!(before_kinds.permits(&Command::RemotePairing {
        role: None,
        kind: None,
        id: None,
        cancel: false,
    }));
    // And what an owner never had stays out of reach.
    assert!(!before_kinds.permits(&Command::BackupStatus {}));
    assert!(!before_kinds.permits(&Command::FederationUnlink {}));
}

/// A window keys what it offers on its seat's hello: a grant from before
/// kinds is offered the links it keeps and no invitation, a desktop both, a
/// phone neither.
#[test]
fn a_seats_hello_says_which_link_controls_it_keeps() {
    let has = |seat: Seat, word: &str| seat.capabilities().contains(&word);
    for (seat, links, invitations) in [
        (Seat::Desk, true, true),
        (Seat::DesktopOwner, true, true),
        (Seat::Owner, true, false),
        (Seat::PhoneOwner, false, false),
        (Seat::Phone, false, false),
    ] {
        assert_eq!(has(seat, "deskLinks"), links, "{seat:?}");
        assert_eq!(has(seat, "deskInvitations"), invitations, "{seat:?}");
        assert_eq!(has(seat, "spacePhone"), invitations, "{seat:?}");
    }
}

#[test]
fn desk_and_owner_desktop_run_every_desk_only_command() {
    let desktop = Seat::for_device(WireRole::Owner, Some(PairKind::Desktop));
    assert_eq!(desktop, Seat::DesktopOwner);
    for command in desk_only() {
        assert!(Seat::Desk.permits(&command), "{command:?}");
        assert!(desktop.permits(&command), "{command:?}");
    }
    assert!(desktop.permits(&phone_invitation()));
}

#[test]
fn owner_phone_cannot_make_a_desktop_or_link_invitation() {
    for seat in [Seat::PhoneOwner, Seat::Owner, Seat::Phone, Seat::Link] {
        for kind in [PairKind::Desktop, PairKind::Desk] {
            for role in [None, Some(crate::contract::DeviceRole::Owner)] {
                let invitation = Command::RemotePairing {
                    role,
                    kind: Some(kind),
                    id: None,
                    cancel: false,
                };
                assert!(!seat.permits(&invitation), "{seat:?} {kind:?}");
            }
        }
    }
    // Nor confirm someone else's claim of one.
    let confirm = Command::RemoteConfirm {
        id: "invitation".into(),
        yes: true,
        code: None,
    };
    assert!(!Seat::PhoneOwner.permits(&confirm));
}

#[test]
fn owner_phone_cannot_answer_the_outside_source_card() {
    let answer = outside_source_answer();
    // An owner from before kinds answered it in 0.52, and still does.
    assert!(Seat::Owner.permits(&answer));
    for seat in [Seat::PhoneOwner, Seat::Phone] {
        assert!(!seat.permits(&answer), "{seat:?}");
        assert_eq!(
            seat.refusal(&answer),
            super::super::seat::DESK_ONLY,
            "{seat:?}"
        );
    }
    assert!(Seat::DesktopOwner.permits(&answer));
    assert!(Seat::Desk.permits(&answer));
}

#[test]
fn desktop_grant_cannot_register_for_pushes() {
    let register = Command::MobilePushRegister {
        token: "t".into(),
        platform: "ios".into(),
    };
    assert!(!Seat::DesktopOwner.permits(&register));
    assert!(Seat::PhoneOwner.permits(&register));
}

#[test]
fn companion_phone_is_unchanged() {
    // A companion grant's seat is the phone's, whatever kind it came with.
    for kind in [None, Some(PairKind::Phone), Some(PairKind::Desktop)] {
        assert_eq!(Seat::for_device(WireRole::Companion, kind), Seat::Phone);
    }
    for command in desk_only() {
        assert!(!Seat::Phone.permits(&command), "{command:?}");
    }
    assert_eq!(
        Seat::Phone.refusal(&outside_source_answer()),
        super::super::seat::DESK_ONLY
    );
}

#[test]
fn link_seat_is_unchanged() {
    for command in desk_only() {
        assert!(!Seat::Link.permits(&command), "{command:?}");
    }
    assert!(Seat::Link.permits(&Command::Ping {}));
    assert!(!Seat::Link.permits(&phone_invitation()));
}

/// Security review R1 (task-606): an invitation any remote seat opens with no
/// kind, for an owner or a companion, is a phone's on its window, its link and
/// the grant it makes; only the desk's own seat makes one with no kind.
#[tokio::test]
async fn a_remote_seats_invitation_with_no_kind_is_a_phones() {
    use crate::credentials::MemoryStore;
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryStore::default());
    let desk = Arc::new(crate::desk::Desk::open_with_store(root.path(), store.clone()).unwrap());
    let room: Arc<dyn RoomHandle> = desk.clone();
    let agents = crate::wire::Agents {
        log: desk.log.clone(),
        room: room.clone(),
        parts: desk.parts(),
    };
    let remote = crate::remote::Remote::open_with_store(root.path(), agents, store).unwrap();
    let parts = Parts {
        remote: Arc::downgrade(&remote),
        ..desk.parts()
    };
    let asked = |seat, params: Value| {
        let (room, log, parts) = (room.clone(), desk.log.clone(), parts.clone());
        async move {
            remote_control_answer(
                seat,
                &room,
                &log,
                &parts,
                json!({"id": 1, "cmd": "remote.pairing", "params": params}),
            )
            .await
        }
    };
    let enabled = remote_control_answer(
        Seat::Desk,
        &room,
        &desk.log,
        &parts,
        json!({"id":1,"cmd":"remote.configure","params":{"enabled":true,"host":"all"}}),
    )
    .await;
    assert_eq!(enabled["ok"], true, "{enabled}");
    let kind_of = |answer: &Value| {
        let link = answer["result"]["link"].as_str().unwrap();
        crate::contract::PairingPayload::from_link(link)
            .unwrap()
            .kind
    };
    for seat in [Seat::Owner, Seat::PhoneOwner, Seat::DesktopOwner] {
        for params in [
            json!({}),
            json!({"role": "owner"}),
            json!({"role": "companion"}),
            json!({"kind": "phone"}),
        ] {
            let answer = asked(seat, params.clone()).await;
            assert_eq!(answer["ok"], true, "{seat:?} {params}: {answer}");
            assert_eq!(
                answer["result"]["payload"]["kind"], "phone",
                "{seat:?} {params}"
            );
            assert_eq!(kind_of(&answer), Some(PairKind::Phone), "{seat:?} {params}");
            // Still a phone's QR: a phone reads it as it always has.
            assert!(
                answer["result"]["url"]
                    .as_str()
                    .unwrap()
                    .starts_with("hotline://pair?v=2"),
                "{seat:?} {params}"
            );
        }
    }
    // The desk's own seat keeps the invitation with no kind that a window
    // from before 0.53 pastes; a phone's it names stays a phone's.
    for (params, kind) in [
        (json!({}), None),
        (json!({"role": "owner"}), None),
        (json!({"kind": "phone"}), Some(PairKind::Phone)),
    ] {
        let answer = asked(Seat::Desk, params.clone()).await;
        assert_eq!(answer["ok"], true, "{params}: {answer}");
        assert_eq!(kind_of(&answer), kind, "{params}");
    }
}

#[test]
fn space_phone_only_the_local_window_can_supply_a_registry() {
    let peer = crate::contract::SpacePhoneMember {
        desk_id: "studio".into(),
        url: "secret".into(),
    };
    for (target, members) in [("local", vec![]), ("studio", vec![peer])] {
        let request = Command::SpacesPairPhone {
            id: "space".into(),
            desk_id: target.into(),
            members,
        };
        assert!(!format!("{request:?}").contains("secret"));
        assert!(Seat::Desk.permits(&request));
        for seat in [
            Seat::DesktopOwner,
            Seat::Owner,
            Seat::Phone,
            Seat::PhoneOwner,
            Seat::Link,
        ] {
            assert!(!seat.permits(&request));
        }
    }
}

#[test]
fn space_sync_and_admission_require_opposite_authenticated_seats() {
    let sync = Command::SpacesSyncPhone {};
    let admit = Command::SpacesAdmitPhone {
        id: "space".into(),
        desk_id: "desk".into(),
        public_key: "key".into(),
    };
    for seat in [
        Seat::Desk,
        Seat::Link,
        Seat::Owner,
        Seat::Phone,
        Seat::PhoneOwner,
        Seat::DesktopOwner,
    ] {
        assert_eq!(seat.permits(&sync), seat == Seat::PhoneOwner);
        assert_eq!(seat.permits(&admit), seat == Seat::DesktopOwner);
        assert_eq!(
            seat.capabilities().contains(&"spacePhoneSync"),
            seat == Seat::PhoneOwner
        );
        assert_eq!(
            seat.capabilities().contains(&"spacePhoneAdmission"),
            seat == Seat::DesktopOwner
        );
    }
}

/// Who is in a Space, and whether its desks' teammates reach each other,
/// is changed by the desk and a member's desktop (security review of the
/// member list, MUST 16): never a phone, a companion, a grant from before
/// kinds, or the channel a linked desk's teammates speak over.
#[test]
fn only_the_desk_and_a_desktop_change_a_space_and_only_the_desk_converts_one() {
    let remove = Command::SpacesRemove {
        key: None,
        id: "desk".into(),
        compromised: false,
        dry_run: false,
    };
    let comms = Command::SpacesSetComms { on: true };
    let convert = Command::SpacesConvert {
        dry_run: false,
        expected: None,
    };
    let members = Command::SpacesMembers {};
    let chat = Command::SpacesChatMove {
        persona_id: "ada".into(),
    };
    for seat in [
        Seat::Desk,
        Seat::DesktopOwner,
        Seat::PhoneOwner,
        Seat::Phone,
        Seat::Owner,
        Seat::Link,
    ] {
        assert_eq!(seat.permits(&members), seat.permits(&chat));
    }
    let tie = Command::SpacesTie {
        desk_id: "desk".into(),
        root: None,
        records: None,
    };
    let proof = Command::SpacesConvertProof {
        desk_id: "desk".into(),
    };
    for seat in [Seat::Desk, Seat::DesktopOwner] {
        assert!(seat.permits(&remove) && seat.permits(&comms) && seat.permits(&members));
    }
    // A phone owner reads the list and nothing more; a companion, a grant
    // from before kinds and a linked desk's teammates' channel not even that.
    assert!(Seat::PhoneOwner.permits(&members));
    for seat in [Seat::PhoneOwner, Seat::Phone, Seat::Owner, Seat::Link] {
        for command in [&remove, &comms, &convert, &tie, &proof] {
            assert!(!seat.permits(command), "{seat:?} {command:?}");
        }
    }
    for seat in [Seat::Phone, Seat::Owner, Seat::Link] {
        assert!(!seat.permits(&members), "{seat:?}");
    }
    // Converting is the person's word at the desktop it starts from.
    assert!(Seat::Desk.permits(&convert) && !Seat::DesktopOwner.permits(&convert));
    // The two steps of a conversion speak for a desktop's pairing alone.
    assert!(Seat::DesktopOwner.permits(&tie) && Seat::DesktopOwner.permits(&proof));
    assert!(!Seat::Desk.permits(&tie) && !Seat::Desk.permits(&proof));
}

#[test]
fn only_the_local_window_sees_and_stops_work_and_only_a_link_carries_desk_calls() {
    let local = [
        Command::DesksAccess {},
        Command::DesksStop {
            operation: "x".into(),
        },
    ];
    for op in local {
        assert!(Seat::Desk.permits(&op));
        for seat in [
            Seat::Owner,
            Seat::DesktopOwner,
            Seat::PhoneOwner,
            Seat::Phone,
            Seat::Link,
        ] {
            assert!(!seat.permits(&op));
        }
    }
    let command = Command::FederationMcp {
        teammate: "bob".into(),
        target: "studio".into(),
        turn: "once".into(),
        request: serde_json::Value::Null,
    };
    for seat in [
        Seat::Desk,
        Seat::Owner,
        Seat::DesktopOwner,
        Seat::PhoneOwner,
        Seat::Phone,
    ] {
        assert!(!seat.permits(&command));
    }
    assert!(Seat::Link.permits(&command));
}

/// The switch is set at the desk it is about or from the person's own
/// phone. The card is answered and read by those two and a paired desktop's
/// window. A companion, a grant from before kinds and a link do neither.
#[test]
fn working_on_another_desk_is_set_and_answered_only_by_the_persons_own_seats() {
    use crate::contract::{DeskActivityCursor, DeskAnswer, DeskMode, Target, ViewName};
    let every = [
        Seat::Desk,
        Seat::Owner,
        Seat::DesktopOwner,
        Seat::PhoneOwner,
        Seat::Phone,
        Seat::Link,
    ];
    // The desk's own window, the owner's phone and any desktop of the
    // Space: the person's own seats, each proved by its device. Never a
    // grant from before kinds, a companion or a link.
    let persons = |seat: Seat| matches!(seat, Seat::Desk | Seat::PhoneOwner | Seat::DesktopOwner);
    let mut commands: Vec<Command> = [
        None,
        Some(DeskMode::Always),
        Some(DeskMode::Ask),
        Some(DeskMode::Never),
    ]
    .into_iter()
    .map(|mode| Command::DesksWork { mode })
    .collect();
    for answer in [DeskAnswer::Deny, DeskAnswer::Once, DeskAnswer::Always] {
        commands.push(Command::DesksAnswer {
            ask: "x".into(),
            answer,
        });
    }
    commands.push(Command::DesksActivity { before: None });
    commands.push(Command::DesksActivity {
        before: Some(DeskActivityCursor {
            at: 1,
            id: "x".into(),
        }),
    });
    for command in &commands {
        for seat in every {
            assert_eq!(seat.permits(command), persons(seat), "{seat:?} {command:?}");
        }
    }
    for seat in every {
        for view in [ViewName::DeskAsks, ViewName::DeskAnswers] {
            assert_eq!(
                seat.permits_sub(&Target::View(view)),
                persons(seat),
                "{seat:?} {view:?}"
            );
        }
        for word in ["deskAsks", "deskWork"] {
            assert_eq!(
                seat.capabilities().contains(&word),
                persons(seat),
                "{seat:?} {word}"
            );
        }
    }
    // What runs here now, and its Stop, stay in the desk's own window.
    for seat in every {
        let local = seat == Seat::Desk;
        assert_eq!(seat.permits(&Command::DesksAccess {}), local);
        assert_eq!(
            seat.permits(&Command::DesksStop {
                operation: "x".into()
            }),
            local
        );
    }
}

#[test]
fn only_an_owning_desktop_can_offer_or_assign_space_computers() {
    for command in [
        Command::SpacesComputers {},
        Command::SpacesPlace {
            root: "space".into(),
            persona_id: "ada".into(),
            workload: None,
            pin: None,
            here: false,
            enabled: true,
        },
        Command::SpacesPlacement {
            persona_id: "ada".into(),
        },
        Command::SpacesOffer {
            root: "space".into(),
            enabled: true,
        },
        Command::SpacesStopHosted {
            workload: "one".into(),
        },
        Command::SpacesResumeHosted {
            workload: "one".into(),
        },
    ] {
        for seat in [Seat::Desk, Seat::DesktopOwner] {
            assert!(seat.permits(&command), "{seat:?} {command:?}");
        }
        for seat in [Seat::Phone, Seat::PhoneOwner, Seat::Owner, Seat::Link] {
            assert!(!seat.permits(&command), "{seat:?} {command:?}");
        }
    }
}

#[test]
fn only_an_owning_desktop_can_see_share_or_grant_its_servers_to_the_space() {
    let teammate = crate::contract::DeskTeammate {
        desk_id: "beastie".into(),
        persona_id: "cleo".into(),
        name: "Cleo".into(),
        desk_name: "Beastie".into(),
        stamp: "stamp".into(),
    };
    for command in [
        Command::SpacesTools {},
        Command::SpacesShareTool {
            server: "linear".into(),
            shared: true,
        },
        Command::SpacesGrantTool {
            tool: "shared".into(),
            teammate,
        },
        Command::SpacesRevokeTool {
            grant: "grant".into(),
        },
    ] {
        for seat in [Seat::Desk, Seat::DesktopOwner] {
            assert!(seat.permits(&command), "{seat:?} {command:?}");
        }
        for seat in [Seat::Phone, Seat::PhoneOwner, Seat::Owner, Seat::Link] {
            assert!(!seat.permits(&command), "{seat:?} {command:?}");
        }
    }
}

#[test]
fn only_the_local_window_can_move_home_and_only_a_desktop_owner_can_approve_the_server() {
    use crate::contract::{HomePlan, HostPin};
    let target = HostPin {
        desk: "server".into(),
        admission: "b".into(),
    };
    let plan = Box::new(HomePlan {
        selection: None,
        id: "once".into(),
        root: "a".into(),
        from: HostPin {
            desk: "desk".into(),
            admission: "a".into(),
        },
        to: target.clone(),
        digest: "hash".into(),
        bytes: 1,
        teammates: vec![],
        messages: 0,
        memories: 0,
        schedules: 0,
        background: 0,
    });
    for seat in [
        Seat::Phone,
        Seat::PhoneOwner,
        Seat::Owner,
        Seat::Link,
        Seat::Desk,
        Seat::DesktopOwner,
    ] {
        for command in [
            Command::SpacesHome {},
            Command::SpacesPreviewHome {
                target: target.clone(),
            },
            Command::SpacesPrepareHome {
                plan: plan.clone(),
                permit: "once".into(),
            },
            Command::SpacesFinishHome {
                transfer: "once".into(),
                resume_background: false,
            },
            Command::SpacesCancelHome {
                transfer: "once".into(),
            },
        ] {
            assert_eq!(
                seat.permits(&command),
                seat == Seat::Desk,
                "{seat:?} {command:?}"
            );
        }
        assert_eq!(
            seat.permits(&Command::SpacesAllowHome { plan: plan.clone() }),
            seat == Seat::DesktopOwner
        );
    }
}

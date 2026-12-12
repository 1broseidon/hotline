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
        pairing(PairKind::Desktop),
        pairing(PairKind::Desk),
        Command::RemoteConfirm {
            id: "invitation".into(),
            yes: true,
            code: None,
        },
        Command::DesksLink {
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
            desk_id: "grizzly".into(),
        },
        Command::DesksTakeMessages {
            desk_id: "grizzly".into(),
            on: true,
            quiet: false,
        },
        Command::DesksAnswerComms {
            desk_id: "grizzly".into(),
            allow: true,
        },
        Command::DesksRename {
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
                    | Command::SpacesRename { .. }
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
    // Seven of the desk-only set were 0.52's, five are new.
    assert_eq!(table.iter().filter(|(_, old)| *old).count(), 7);
    assert_eq!(table.iter().filter(|(_, old)| !*old).count(), 5);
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

//! The seat a grant gets from its invitation's kind (task-606 A.3): the
//! desk-only set is the desk's and a paired desktop's, never a phone's nor a
//! grant from before kinds, which is told to pair again.
use super::*;
use crate::contract::{HumanAnswer, PairKind};
use crate::remote::WireRole;

/// Every command of the desk-only set, once each.
fn desk_only() -> Vec<Command> {
    let pairing = |kind| Command::RemotePairing {
        role: None,
        kind: Some(kind),
        id: None,
        cancel: false,
    };
    vec![
        pairing(PairKind::Desktop),
        pairing(PairKind::Desk),
        Command::RemoteConfirm {
            id: "invitation".into(),
            yes: true,
        },
        Command::DesksLink {
            desk_id: "grizzly".into(),
        },
        Command::DesksLinkWith {
            link: "hotline://pair?p=x".into(),
        },
        Command::DesksLinkAccept {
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
    let before_kinds = Seat::for_device(WireRole::Owner, None);
    assert_eq!(phone, Seat::PhoneOwner);
    assert_eq!(before_kinds, Seat::Owner);
    for command in desk_only() {
        assert!(!phone.permits(&command), "{command:?}");
        assert!(!before_kinds.permits(&command), "{command:?}");
    }
    let link = Command::DesksLink {
        desk_id: "grizzly".into(),
    };
    assert_eq!(phone.refusal(&link), "Do this at a desk.");
    assert_eq!(before_kinds.refusal(&link), "Desk only, or pair again.");
    // The rest of the owner set stands for both.
    for seat in [phone, before_kinds] {
        assert!(seat.permits(&phone_invitation()));
        assert!(seat.permits(&Command::DesksLinks {}));
        assert!(seat.permits(&Command::MobilePushRegister {
            token: "t".into(),
            platform: "ios".into(),
        }));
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
    };
    assert!(!Seat::PhoneOwner.permits(&confirm));
}

#[test]
fn owner_phone_cannot_answer_the_outside_source_card() {
    let answer = outside_source_answer();
    for seat in [Seat::PhoneOwner, Seat::Owner, Seat::Phone] {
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

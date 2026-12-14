use super::{Action, Caller, ProjectGrant, Request, Target};
use crate::{capability::CapabilityEpoch, path_identity};
use std::fs;
use tempfile::TempDir;

const FILE: &str = "Header.swift";
const ORIGINAL: &str = ".padding(8)";

fn setup() -> (TempDir, ProjectGrant) {
    let base = tempfile::tempdir().unwrap();
    for desk in ["studio", "server"] {
        let root = base.path().join(desk).join("ios");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(FILE), ORIGINAL).unwrap();
    }
    let root = base.path().join("studio/ios");
    let grant = ProjectGrant {
        caller: Caller {
            space: "personal".into(),
            home_desk: "server".into(),
            teammate: "designer".into(),
        },
        target: Target {
            desk: "studio".into(),
            grant: "ios-1".into(),
        },
        identity: path_identity(&root).unwrap(),
        root,
        writable: true,
        lease: CapabilityEpoch::default().lease(),
    };
    (base, grant)
}

fn read(g: &ProjectGrant) -> Request {
    Request {
        target: g.target.clone(),
        path: FILE.into(),
        action: Action::Read {},
    }
}

fn edit(g: &ProjectGrant) -> Request {
    Request {
        action: Action::Edit {
            old_text: ORIGINAL.into(),
            new_text: ".padding(16)".into(),
        },
        ..read(g)
    }
}

#[test]
fn same_project_on_two_desks_changes_only_the_granted_copy() {
    let (base, g) = setup();
    let apply = |r: Request| {
        let bytes = serde_json::to_vec(&r).unwrap();
        g.apply(&g.caller, serde_json::from_slice(&bytes).unwrap())
    };
    assert_eq!(apply(read(&g)).unwrap().text.as_deref(), Some(ORIGINAL));
    let receipt = apply(edit(&g)).unwrap();
    assert_eq!(receipt.target, g.target);
    assert_eq!(receipt.path, FILE);
    assert!(receipt.text.is_none());
    assert!(apply(edit(&g)).is_err());
    assert_eq!(
        apply(read(&g)).unwrap().text.as_deref(),
        Some(".padding(16)")
    );
    assert_eq!(
        fs::read_to_string(base.path().join("server/ios").join(FILE)).unwrap(),
        ORIGINAL
    );
}

#[test]
fn caller_and_destination_must_match_the_local_grant() {
    let (_base, g) = setup();
    let mut wrong = g.caller.clone();
    wrong.space = "work".into();
    assert!(g.apply(&wrong, read(&g)).is_err());
    wrong = g.caller.clone();
    wrong.home_desk = "laptop".into();
    assert!(g.apply(&wrong, edit(&g)).is_err());
    wrong = g.caller.clone();
    wrong.teammate = "colleague".into();
    assert!(g.apply(&wrong, edit(&g)).is_err());
    let mut r = edit(&g);
    r.target.desk = "server".into();
    assert!(g.apply(&g.caller, r).is_err());
    let mut r = read(&g);
    r.target.grant = "old-grant".into();
    assert!(g.apply(&g.caller, r).is_err());
    assert_eq!(fs::read_to_string(g.root.join(FILE)).unwrap(), ORIGINAL);
}

#[test]
fn read_only_and_revoke_are_enforced_at_the_receiver() {
    let (_base, mut g) = setup();
    let epoch = CapabilityEpoch::default();
    g.lease = epoch.lease();
    g.writable = false;
    assert!(g.apply(&g.caller, read(&g)).is_ok());
    assert!(g.apply(&g.caller, edit(&g)).is_err());
    g.writable = true;
    epoch.invalidate();
    epoch.activate();
    assert!(g.apply(&g.caller, edit(&g)).is_err());
    assert!(g.apply(&g.caller, read(&g)).is_err());
    assert_eq!(fs::read_to_string(g.root.join(FILE)).unwrap(), ORIGINAL);
}

#[test]
fn a_path_cannot_select_a_different_checkout_or_a_replacement_directory() {
    let (base, g) = setup();
    for path in [
        "../../server/ios/Header.swift".into(),
        base.path()
            .join("server/ios")
            .join(FILE)
            .display()
            .to_string(),
    ] {
        assert!(g.apply(&g.caller, Request { path, ..edit(&g) }).is_err());
    }
    fs::rename(&g.root, base.path().join("previous")).unwrap();
    fs::create_dir(&g.root).unwrap();
    fs::write(g.root.join(FILE), ORIGINAL).unwrap();
    assert!(g.apply(&g.caller, edit(&g)).is_err());
    assert_eq!(fs::read_to_string(g.root.join(FILE)).unwrap(), ORIGINAL);
}

#[cfg(unix)]
#[test]
fn a_link_to_the_other_checkout_is_refused() {
    let (base, g) = setup();
    std::os::unix::fs::symlink(base.path().join("server/ios"), g.root.join("other")).unwrap();
    for mut r in [read(&g), edit(&g)] {
        r.path = format!("other/{FILE}");
        assert!(g.apply(&g.caller, r).is_err());
    }
}

#[test]
fn the_request_cannot_supply_its_own_caller_or_a_shell_command() {
    let (_base, g) = setup();
    let mut body = serde_json::to_value(read(&g)).unwrap();
    body["caller"] = "somebody".into();
    assert!(serde_json::from_value::<Request>(body).is_err());
    let mut body = serde_json::to_value(read(&g)).unwrap();
    body["action"]["kind"] = "shell".into();
    assert!(serde_json::from_value::<Request>(body).is_err());
}

#[test]
fn a_stopped_session_cannot_use_an_existing_grant() {
    let (_base, g) = setup();
    let pending = edit(&g);
    g.lease.revoke();
    assert!(g.apply(&g.caller, pending).is_err());
    assert_eq!(fs::read_to_string(g.root.join(FILE)).unwrap(), ORIGINAL);
}

#[test]
fn refuse_ambiguous_edits_binary_data_and_oversized_results() {
    let (_base, g) = setup();
    let file = g.root.join(FILE);
    let repeated = ORIGINAL.repeat(2);
    fs::write(&file, &repeated).unwrap();
    assert!(g.apply(&g.caller, edit(&g)).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), repeated);
    fs::write(&file, [0xff]).unwrap();
    assert!(g.apply(&g.caller, read(&g)).is_err());
    fs::write(&file, vec![b'x'; super::LIMIT + 1]).unwrap();
    assert!(g.apply(&g.caller, read(&g)).is_err());
}

#[test]
fn empty_authority_never_matches_even_when_both_sides_agree() {
    let (_base, mut g) = setup();
    g.caller.space.clear();
    assert!(g.apply(&g.caller, read(&g)).is_err());
    g.caller.space = "personal".into();
    g.target.grant.clear();
    assert!(g.apply(&g.caller, edit(&g)).is_err());
}

#[test]
fn browsing_and_search_use_the_same_directory_and_lease_as_edits() {
    let (base, g) = setup();
    fs::write(base.path().join("server/ios/Decoy.swift"), ORIGINAL).unwrap();
    let list = |path: &str| {
        g.apply(
            &g.caller,
            Request {
                path: path.to_string(),
                action: Action::List {},
                ..read(&g)
            },
        )
    };
    let search = |path: &str| {
        g.apply(
            &g.caller,
            Request {
                path: path.to_string(),
                action: Action::Search {
                    pattern: ORIGINAL.into(),
                },
                ..read(&g)
            },
        )
    };
    assert_eq!(list(".").unwrap().text.as_deref(), Some(FILE));
    assert_eq!(
        search(".").unwrap().text.unwrap(),
        format!("{FILE}:1:{ORIGINAL}")
    );
    assert!(list("../").is_err());
    assert!(search("/").is_err());
    g.lease.revoke();
    assert!(list(".").is_err());
    assert!(search(".").is_err());
}

#[test]
fn a_small_edit_cannot_open_or_create_an_oversized_project_file() {
    let (_base, g) = setup();
    let p = g.root.join(FILE);
    for extra in [super::LIMIT - ORIGINAL.len(), super::LIMIT] {
        let contents = format!("{ORIGINAL}{}", "x".repeat(extra));
        fs::write(&p, &contents).unwrap();
        assert!(g.apply(&g.caller, edit(&g)).is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), contents);
    }
}

#[test]
fn listing_and_search_cannot_reveal_what_a_read_cannot_see() {
    let (base, g) = setup();
    fs::create_dir_all(g.root.join(".ssh")).unwrap();
    let mut excluded = vec![
        ".ssh/id_rsa",
        ".env",
        "credentials.json",
        "certificate.p12",
        "secret.key",
    ];
    for name in &excluded {
        fs::write(g.root.join(name), ORIGINAL).unwrap();
    }
    if cfg!(unix) {
        fs::hard_link(
            base.path().join("server/ios").join(FILE),
            g.root.join("outside.swift"),
        )
        .unwrap();
        excluded.push("outside.swift");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(".ssh", g.root.join("alias")).unwrap();
        excluded.push("alias/id_rsa");
    }
    for name in excluded {
        for mut req in [read(&g), edit(&g)] {
            req.path = name.into();
            assert!(g.apply(&g.caller, req).is_err(), "{name}");
        }
    }
    let call = |action| {
        g.apply(
            &g.caller,
            Request {
                action,
                path: ".".into(),
                ..read(&g)
            },
        )
        .unwrap()
        .text
        .unwrap()
    };
    assert_eq!(call(Action::List {}), FILE);
    assert_eq!(
        call(Action::Search {
            pattern: ORIGINAL.into()
        }),
        format!("{FILE}:1:{ORIGINAL}")
    );
}

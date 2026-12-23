use super::*;
use serde_json::Map;

#[tokio::test]
async fn human_answer_is_a_command_the_wire_can_read() {
    let (_root, _log, port) = door("human-answer");
    let mut socket = desk(port).await;

    ask(
        &mut socket,
        json!({
            "id": 1,
            "cmd": "human.answer",
            "params": { "personaId": "ada", "actionId": "act-1", "status": "done" },
        }),
    )
    .await;
    let answered = heard(&mut socket).await;
    assert_eq!(answered["id"], 1);
    assert_eq!(answered["ok"], true, "{answered}");

    ask(
        &mut socket,
        json!({
            "id": 2,
            "cmd": "human.answer",
            "params": { "personaId": "ada", "actionId": "act-1", "status": "declined", "note": "not now" },
        }),
    )
    .await;
    let declined = heard(&mut socket).await;
    assert_eq!(declined["ok"], true, "{declined}");
}

/// An id off the wire is not a teammate this room has, and one with no
/// characters in it names the transcripts directory rather than a tape in it.
/// It is answered like any other stranger, because a command that panics is a
/// command that is never answered at all — and it takes the socket with it.
#[tokio::test]
async fn a_command_naming_a_teammate_with_no_id_is_answered() {
    let (_root, log, port) = door("blank-id");
    let _indexer = crate::store::search::Indexer::open(&log).unwrap();
    let mut socket = desk(port).await;

    // A teammate's chapters and search are refused for one the room does
    // not keep, an empty id included; the rest answer as they always have.
    for (id, cmd, params, kept) in [
        (1, "chapter.list", json!({ "personaId": "" }), false),
        (2, "peers.list", json!({ "personaId": "" }), true),
        (
            3,
            "search.thread",
            json!({ "personaId": "", "query": "crane" }),
            false,
        ),
        (4, "teammate.tools", json!({ "personaId": "" }), true),
    ] {
        ask(
            &mut socket,
            json!({ "id": id, "cmd": cmd, "params": params }),
        )
        .await;
        let answer = answered(&mut socket, id).await;
        if kept {
            assert_eq!(answer["ok"], true, "{cmd}: {answer}");
        } else {
            assert_eq!(answer["error"], "There is no teammate .", "{cmd}: {answer}");
        }
    }

    // The socket is still the one that answered the first of them.
    let created = create(&mut socket, 5, "Ada").await;
    assert_eq!(created["name"], "Ada");
}

/// A tape no teammate the room keeps could own is no conversation to read:
/// a subscription to it is refused as a teammate's schedules or inbox are,
/// with `unknown_teammate`, never acknowledged and snapshotted empty.
#[tokio::test]
async fn a_tape_subscription_for_a_teammate_with_no_id_is_refused() {
    let (_root, _log, port) = door("blank-id-sub");
    let mut socket = desk(port).await;

    ask(&mut socket, json!({ "id": 1, "sub": { "tape": "" } })).await;
    let refused = answered(&mut socket, 1).await;
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(refused["code"], "unknown_teammate", "{refused}");
}

#[test]
fn the_desk_seat_may_do_everything_the_room_can_do() {
    assert!(Seat::Desk.permits(&Command::ModelsList {}));
    assert!(Seat::Desk.permits(&Command::ModelsCatalog {
        provider_id: "anthropic".to_string()
    }));
    assert!(Seat::Desk.permits(&Command::PersonaDelete {
        id: "ada".to_string()
    }));
    assert!(Seat::Desk.permits_sub(&Target::Room));
    let active = Target::View(ViewName::ComputerAccess);
    for allowed in [Seat::Desk, Seat::PhoneOwner, Seat::DesktopOwner] {
        assert!(allowed.permits_sub(&active), "{allowed:?}");
    }
    for refused in [Seat::Owner, Seat::Phone, Seat::Link] {
        assert!(!refused.permits_sub(&active), "{refused:?}");
    }
    assert!(Seat::Desk.permits_sub(&Target::View(ViewName::Roster)));
}

#[test]
fn the_phone_seat_may_watch_start_and_stop_a_computer_but_not_remove_or_remake_it() {
    let persona_id = "ada".to_string();
    assert!(Seat::Phone.permits(&Command::ComputerStatus {
        persona_id: persona_id.clone()
    }));
    assert!(Seat::Phone.permits(&Command::ComputerStart {
        persona_id: persona_id.clone()
    }));
    assert!(Seat::Phone.permits(&Command::ComputerStop {
        persona_id: persona_id.clone()
    }));
    assert!(!Seat::Phone.permits(&Command::ComputerRestart {
        persona_id: persona_id.clone()
    }));
    assert!(!Seat::Phone.permits(&Command::ComputerRemove { persona_id }));
    assert!(!Seat::Phone.permits(&Command::ComputerRuntimes {}));
}

/// A process a teammate left running is the desk's and the owner's to read
/// and stop; a companion phone has neither, as it has no `session.stop`.
#[test]
fn process_chip_only_the_desk_and_the_owner_reach_a_process() {
    let commands = [
        Command::ProcessStop {
            persona_id: "ada".to_string(),
            id: "call_serve".to_string(),
        },
        Command::ProcessOutput {
            persona_id: "ada".to_string(),
            id: "call_serve".to_string(),
        },
    ];
    for command in &commands {
        assert!(Seat::Desk.permits(command), "{command:?}");
        assert!(Seat::Owner.permits(command), "{command:?}");
        assert!(!Seat::Phone.permits(command), "{command:?}");
        assert!(!Seat::Link.permits(command), "{command:?}");
    }
}

/// A failed turn is tried again from wherever the person is: the line is
/// already on the tape, so the phone resends nothing it had not sent.
#[test]
fn the_phone_seat_may_try_a_failed_turn_again() {
    assert!(Seat::Phone.permits(&Command::SessionRetry {
        persona_id: "ada".to_string()
    }));
}

/// Who a teammate is — its name and goal — and whether it stays are the
/// person's to change from anywhere; the patch that reaches its grants is
/// not, so the phone gets a narrow edit and never `persona.update`.
#[test]
fn the_phone_seat_renames_and_deletes_a_teammate_but_never_patches_one() {
    assert!(Seat::Phone.permits(&Command::MobilePersonaUpdate {
        id: "ada".to_string(),
        name: Some("Ada Lovelace".to_string()),
        goal: None,
    }));
    assert!(Seat::Phone.permits(&Command::PersonaDelete {
        id: "ada".to_string()
    }));
    assert!(!Seat::Phone.permits(&Command::PersonaUpdate {
        id: "ada".to_string(),
        patch: json!({ "name": "Ada Lovelace" }),
    }));
}

/// A teammate's standing access is the owner phone's to change and never a
/// companion's, and only through the narrow command.
#[test]
fn only_the_owner_phone_changes_a_teammates_access() {
    let access = Command::MobilePersonaAccess {
        id: "ada".to_string(),
        reach: Some(Reach::Machine),
        mode_id: None,
        background_work: Some(true),
    };
    assert!(Seat::Owner.permits(&access));
    assert!(!Seat::Phone.permits(&access));
    {
        let seat = Seat::Phone;
        assert!(!seat.permits(&Command::PersonaUpdate {
            id: "ada".to_string(),
            patch: json!({ "reach": "machine" }),
        }));
        assert!(!seat.permits(&Command::SessionSetMode {
            persona_id: "ada".to_string(),
            mode_id: "bypassPermissions".to_string(),
        }));
    }
    assert!(Seat::Owner.capabilities().contains(&"personaAccess"));
    assert!(!Seat::Phone.capabilities().contains(&"personaAccess"));
}

/// Which agent a teammate runs on is the owner's, as its reach is: a harness
/// runs its own shell outside the wall, so a companion that could move a
/// teammate onto one would widen what it reaches. Through the real handler a
/// companion is refused with where to do it and the record keeps its agent;
/// the desk's same command moves it. A companion's hello does not offer it.
#[tokio::test]
async fn a_companion_may_not_move_a_teammate_to_another_agent() {
    let quiet = Arc::new(Quiet::new());
    let (_root, log, port) = door_with("companion-set-backend", quiet.clone());
    let mut socket = desk(port).await;
    let id = create(&mut socket, 1, "Ada").await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let room: Arc<dyn RoomHandle> = quiet.clone();
    let frame = json!({"id": 2, "cmd": "session.set_backend", "params": {"personaId": id, "backendId": "codex"}});

    let refused =
        remote_control_answer(Seat::Phone, &room, &log, &Parts::default(), frame.clone()).await;
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(refused["code"], FORBIDDEN, "{refused}");
    assert_eq!(
        refused["error"],
        super::super::seat::AGENT_AT_THE_DESK,
        "{refused}"
    );
    assert_eq!(
        room::roster(&log)[0].backend_id,
        crate::driver::HOTLINE_BACKEND_ID
    );
    assert!(quiet.reattached().is_empty(), "nothing restarted");

    let set_backend = Command::SessionSetBackend {
        persona_id: id.clone(),
        backend_id: "codex".to_string(),
        model_id: None,
    };
    assert!(!Seat::Phone.permits(&set_backend));
    assert!(Seat::Owner.permits(&set_backend));
    assert!(Seat::Desk.permits(&set_backend));
    assert!(!Seat::Phone.capabilities().contains(&"agentSwitch"));
    assert!(Seat::Owner.capabilities().contains(&"agentSwitch"));
    assert!(Seat::Desk.capabilities().contains(&"agentSwitch"));
    // A phone offers Sign in only where the desk says it may.
    for (seat, may) in [
        (Seat::PhoneOwner, cfg!(unix)),
        (Seat::Owner, false),
        (Seat::Phone, false),
    ] {
        assert_eq!(
            seat.capabilities().contains(&"agentSignIn"),
            may,
            "{seat:?}"
        );
    }

    ask(&mut socket, frame).await;
    let moved = answered(&mut socket, 2).await;
    assert_eq!(moved["ok"], true, "{moved}");
    assert_eq!(room::roster(&log)[0].backend_id, "codex");
}

/// Reach and background work are written for a Hotline Agent teammate, and
/// a mode is refused for one; a harness teammate keeps a mode for its next
/// start, and is refused a reach. Nothing to change is refused too.
#[tokio::test]
async fn mobile_persona_access_sets_reach_mode_and_background_work() {
    let (_root, log, port) = door("mobile-access");
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await["id"]
        .as_str()
        .unwrap()
        .to_string();
    ask(
        &mut socket,
        json!({
            "id": 2,
            "cmd": "mobile.persona_access",
            "params": { "id": ada, "reach": "machine", "backgroundWork": true },
        }),
    )
    .await;
    let answer = answered(&mut socket, 2).await;
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["result"]["reach"], "machine");
    assert_eq!(answer["result"]["backgroundWork"], true);

    ask(
        &mut socket,
        json!({
            "id": 3,
            "cmd": "persona.create",
            "params": { "draft": { "name": "Bea", "backendId": "claude-acp" } },
        }),
    )
    .await;
    let bea = answered(&mut socket, 3).await["result"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    ask(
        &mut socket,
        json!({
            "id": 4,
            "cmd": "mobile.persona_access",
            "params": { "id": bea, "modeId": "plan", "backgroundWork": true },
        }),
    )
    .await;
    let answer = answered(&mut socket, 4).await;
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["result"]["modeId"], "plan");
    assert_eq!(answer["result"]["backgroundWork"], true);

    for (n, params, needle) in [
        (5, json!({ "id": ada, "modeId": "plan" }), "no mode"),
        (6, json!({ "id": bea, "reach": "machine" }), "has a reach"),
        (7, json!({ "id": ada }), "Nothing to change"),
        (8, json!({ "id": bea, "modeId": " " }), "needs an id"),
    ] {
        ask(
            &mut socket,
            json!({ "id": n, "cmd": "mobile.persona_access", "params": params }),
        )
        .await;
        let refused = answered(&mut socket, n).await;
        assert_eq!(refused["ok"], false, "{refused}");
        assert!(
            refused["error"].as_str().unwrap().contains(needle),
            "{refused}"
        );
    }
    let kept = room::roster(&log);
    let ada = kept.iter().find(|persona| persona.name == "Ada").unwrap();
    assert_eq!(ada.reach, Some(Reach::Machine));
    assert!(ada.mode_id.is_none());
}

/// The phone's edit writes a name and a goal and nothing else, whatever
/// else its JSON carries; a blank name, an empty edit and a teammate the
/// room does not hold are each refused with a sentence.
#[tokio::test]
async fn mobile_persona_update_changes_only_the_name_and_goal() {
    let (_root, log, port) = door("mobile-update");
    let mut socket = desk(port).await;
    let created = create(&mut socket, 1, "Ada").await;
    let id = created["id"].as_str().unwrap().to_string();

    ask(
        &mut socket,
        json!({
            "id": 2,
            "cmd": "mobile.persona_update",
            "params": {
                "id": id,
                "name": "  Ada Lovelace ",
                "goal": "Keep the harbour running",
                "reach": "machine",
                "cwd": "/etc",
                "backgroundWork": true,
                "computer": { "enabled": true },
            },
        }),
    )
    .await;
    let answer = answered(&mut socket, 2).await;
    assert_eq!(answer["ok"], true, "{answer}");
    let updated = &answer["result"];
    assert_eq!(updated["name"], "Ada Lovelace");
    assert_eq!(updated["goal"], "Keep the harbour running");
    assert!(updated.get("reach").is_none(), "{updated}");
    assert!(updated.get("computer").is_none(), "{updated}");
    assert_eq!(updated["backgroundWork"], false);
    assert_eq!(updated["cwd"], created["cwd"]);

    // An absent field is left alone; an empty goal clears it.
    ask(
        &mut socket,
        json!({ "id": 3, "cmd": "mobile.persona_update", "params": { "id": id, "goal": " " } }),
    )
    .await;
    let cleared = answered(&mut socket, 3).await["result"].clone();
    assert_eq!(cleared["name"], "Ada Lovelace");
    assert_eq!(cleared["goal"], "");

    for (n, params, needle) in [
        (4, json!({ "id": id, "name": "   " }), "needs a name"),
        (5, json!({ "id": id }), "Nothing to change"),
        (6, json!({ "id": "nobody", "name": "Bob" }), ""),
    ] {
        ask(
            &mut socket,
            json!({ "id": n, "cmd": "mobile.persona_update", "params": params }),
        )
        .await;
        let refused = answered(&mut socket, n).await;
        assert_eq!(refused["ok"], false, "{refused}");
        assert!(
            refused["error"].as_str().unwrap().contains(needle),
            "{refused}"
        );
    }
    let kept = room::roster(&log);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].name, "Ada Lovelace");
}

/// The phone gets a narrow create of its own, and a read of what harnesses
/// this desk can run — but never the full `persona.create`, which can name
/// a reach, a path and a computer the phone posture must not touch.
#[test]
fn the_phone_seat_creates_a_teammate_narrowly_but_not_with_persona_create() {
    assert!(Seat::Phone.permits(&Command::MobilePersonaCreate {
        request_id: "3fbb7d63-0a3e-4c6a-9c0e-8f6f8e8e6b39".to_string(),
        name: "Ada".to_string(),
        goal: None,
        backend_id: None,
        model_id: None,
        effort_id: None,
    }));
    assert!(Seat::Phone.permits(&Command::BackendsList {}));
    assert!(!Seat::Phone.permits(&Command::PersonaCreate {
        draft: PersonaDraft {
            name: "Ada".to_string(),
            goal: None,
            team: None,
            backend_id: None,
            cwd: None,
            reach: None,
            folders: None,
            model_id: None,
            effort_id: None,
            computer: None,
            background_work: None,
            face_seed: None,
        }
    }));
}

/// A face preview is part of making a teammate with `persona.create`, so
/// it is asked from exactly the seats that may: the desk and an owner, never
/// the phone, whose narrow create draws no face of its choosing.
#[test]
fn a_face_preview_is_for_the_seats_that_may_create_a_teammate() {
    let preview = Command::AvatarPreview {
        seed: "3fbb7d63-0a3e-4c6a-9c0e-8f6f8e8e6b39".to_string(),
    };
    let create = Command::PersonaCreate {
        draft: serde_json::from_value(json!({ "name": "Ada", "faceSeed": "3fbb7d63" })).unwrap(),
    };
    for seat in [Seat::Desk, Seat::Owner, Seat::Phone, Seat::Link] {
        assert_eq!(
            seat.permits(&preview),
            seat.permits(&create),
            "{seat:?} previews a face only where it may create a teammate"
        );
    }
    assert!(!Seat::Phone.permits(&preview));
    assert!(Seat::Owner.permits(&preview));
}

/// Sharing cookies reads the person's own machine, so it is the desk's
/// alone: the phone cannot list the sources or switch one, list the sites,
/// share one, change a share's options, or see who holds what, and there is
/// no agent tool for any of it. This is the enforcement point behind the
/// promise that the agent can never pull cookies itself.
#[test]
fn only_the_desk_seat_may_share_host_cookies() {
    let persona_id = || "ada".to_string();
    let commands = [
        Command::ComputerCookieSources {},
        Command::ComputerCookieSourceSet {
            browser_id: "chrome".into(),
            profile_id: "Default".into(),
            on: true,
        },
        Command::ComputerCookieLendable {},
        Command::ComputerCookieLend {
            persona_id: persona_id(),
            site: "example.com".into(),
        },
        Command::ComputerCookieLends {
            persona_id: persona_id(),
        },
        Command::ComputerCookieLendSet {
            persona_id: persona_id(),
            id: "lend".into(),
            keep_fresh: Some(true),
            ends: None,
        },
        Command::ComputerCookieHolders {},
        // The local addresses a desk browser may open are the person's
        // answers, listed and taken back from the desk alone.
        Command::BrowserLocalList {
            persona_id: persona_id(),
        },
        Command::BrowserLocalRemove {
            persona_id: persona_id(),
            origin: "localhost:5173".into(),
        },
    ];
    for command in &commands {
        assert!(Seat::Desk.permits(command), "{command:?}");
        assert!(Seat::Owner.permits(command), "{command:?}");
        assert!(!Seat::Phone.permits(command), "{command:?}");
    }
}

/// Stored secrets are the desk's alone: the phone can neither list, store
/// nor delete one, and there is no agent tool for any of it. With the grant
/// itself living on `persona.update`, which the phone may not send either,
/// nothing a model says can put a secret in front of a teammate.
#[test]
fn only_the_desk_seat_may_touch_stored_secrets() {
    let list = Command::SecretsList {};
    let set = Command::SecretsSet {
        name: "GITHUB_TOKEN".to_string(),
        value: "ghp_notarealtoken0001".to_string(),
        used_with: None,
    };
    let delete = Command::SecretsDelete {
        name: "GITHUB_TOKEN".to_string(),
    };
    let login = Command::SecretsLoginSet {
        r#use: None,
        name: "GITHUB_LOGIN".to_string(),
        sites: vec!["https://github.com".to_string()],
        username: "george".to_string(),
        password: "correct-horse-battery".to_string(),
        totp: None,
    };
    let register = Command::SecretsPasskeyRegister {
        name: "GITHUB_PASSKEY".to_string(),
        persona_id: "ada".to_string(),
        rp_id: "github.com".to_string(),
    };
    let registration = Command::SecretsPasskeyRegistration {
        persona_id: "ada".to_string(),
    };
    let cancel = Command::SecretsPasskeyCancel {
        persona_id: "ada".to_string(),
    };
    for command in [
        &list,
        &set,
        &delete,
        &login,
        &register,
        &registration,
        &cancel,
    ] {
        assert!(Seat::Desk.permits(command), "{command:?}");
        assert!(!Seat::Phone.permits(command), "{command:?}");
    }
    assert!(!Seat::Phone.permits(&Command::PersonaUpdate {
        id: "ada".to_string(),
        patch: serde_json::json!({"computer": {"enabled": true, "secrets": ["GITHUB_TOKEN"]}}),
    }));
}

/// Only person seats stop or resume automatic exchanges.
#[test]
fn the_phone_seat_resumes_and_stops_exchanges_for_the_person() {
    let (a, b) = ("ada".to_string(), "bob".to_string());
    for command in [
        Command::TeammatesExchangeStop {
            a: a.clone(),
            b: b.clone(),
        },
        Command::TeammatesExchangeResume { a, b },
    ] {
        assert!(Seat::Desk.permits(&command), "{command:?}");
        assert!(Seat::Phone.permits(&command), "{command:?}");
    }
}

/// A phone answers what a teammate is waiting on and sets how it thinks.
/// What it may reach, and any standing posture, stay at the desk.
#[test]
fn the_phone_seat_answers_for_the_person_but_never_grants_a_standing_one() {
    let persona_id = "ada".to_string();
    assert!(Seat::Phone.permits(&Command::HumanAnswer {
        persona_id: persona_id.clone(),
        action_id: "act".to_string(),
        status: crate::contract::HumanAnswer::Done,
        note: None,
    }));
    // A passkey card is one answer to one request the person armed for at
    // the desk; the arming, and the register that starts it, stay there.
    assert!(Seat::Phone.permits(&Command::SecretsPasskeyAnswer {
        persona_id: persona_id.clone(),
        ask_id: "ask-1".to_string(),
        approved: true,
    }));
    assert!(Seat::Phone.permits(&Command::SessionSetModel {
        persona_id: persona_id.clone(),
        model_id: "anthropic/claude".to_string(),
    }));
    // Opening the picker reads the plan, wherever the picker is.
    let refresh = Command::PlanRefresh {
        persona_id: persona_id.clone(),
    };
    assert!(Seat::Phone.permits(&refresh));
    assert!(Seat::Owner.permits(&refresh));
    assert!(Seat::Desk.permits(&refresh));
    assert!(!Seat::Link.permits(&refresh));
    assert!(Seat::Phone.permits(&Command::SessionSetConfig {
        persona_id: persona_id.clone(),
        config_id: "effort".to_string(),
        value: "high".to_string(),
    }));
    // One answer to one request, wherever the person is standing.
    assert!(Seat::Phone.permits(&Command::SessionAnswerPermission {
        persona_id: persona_id.clone(),
        request_id: "req".to_string(),
        option_id: "allow".to_string(),
    }));
    // What a resting teammate could be set to is a list, not a grant.
    assert!(Seat::Phone.permits(&Command::ModelsList {}));
    assert!(Seat::Phone.permits(&Command::ModelsEfforts {
        model_id: "anthropic/claude".to_string(),
    }));
    // A standing grant is a different thing, and a harness mode is one.
    assert!(!Seat::Phone.permits(&Command::SessionSetMode {
        persona_id: persona_id.clone(),
        mode_id: "bypassPermissions".to_string(),
    }));
    assert!(!Seat::Phone.permits(&Command::PersonaUpdate {
        id: persona_id,
        patch: Value::default(),
    }));
}

/// A file handed to a teammate by its path is opened by the desk itself, so
/// a phone never names one: in a work thread, under either name, it attaches
/// only what it uploaded, by the ids `mobile.prompt` resolves among its own
/// uploads. Words alone, or an empty list, still go; the desk and an owner
/// still attach by path. The phone is told where its files go.
#[test]
fn a_companion_names_no_desk_path_as_an_attachment() {
    let file = || {
        Some(vec![crate::contract::Attachment {
            created: None,
            kind: crate::contract::AttachmentKind::Image,
            name: "Screenshot.png".into(),
            path: "/Users/someone/Desktop/Screenshot.png".into(),
            mime_type: None,
            size: None,
            width: None,
            height: None,
            origin: None,
        }])
    };
    let side = |attachments| Command::SidePrompt {
        side_id: "s1".to_string(),
        text: "transcribe this".to_string(),
        attachments,
    };
    let thread = |attachments| Command::ThreadPrompt {
        thread: ThreadId::side("s1"),
        text: "transcribe this".to_string(),
        reply_to: None,
        attachments,
    };
    for named in [side(file()), thread(file())] {
        assert!(!Seat::Phone.permits(&named), "{named:?}");
        assert_eq!(Seat::Phone.refusal(&named), super::super::seat::OWN_UPLOADS);
        assert!(Seat::Owner.permits(&named), "{named:?}");
        assert!(Seat::Desk.permits(&named), "{named:?}");
    }
    for words in [side(None), side(Some(Vec::new())), thread(None)] {
        assert!(Seat::Phone.permits(&words), "{words:?}");
    }
    assert!(Seat::Phone.permits(&Command::MobilePrompt {
        operation_id: "3fbb7d63-0a3e-4c6a-9c0e-8f6f8e8e6b39".to_string(),
        persona_id: "ada".to_string(),
        text: "here it is".to_string(),
        attachment_ids: vec!["5d0c6a2e-8d1b-4b7e-9c55-3a1f4f8e0b11".to_string()],
        reply_to: None,
        thread: Some(ThreadId::side("s1")),
        about_item: None,
    }));
}

/// The voice dispatcher's old tape is a file, and a case-insensitive disk
/// (APFS, NTFS) opens it under any case, as Windows does with a trailing dot
/// or an 8.3 short name. A companion is refused it under every spelling, as
/// a tape and as a thread, while a teammate's tape still opens.
#[tokio::test]
async fn a_companion_cannot_reach_the_dispatcher_tape_by_another_spelling() {
    let log = Log::open(scratch("companion-dispatcher-spelling"));
    for teammate in ["ada", "3fbb7d63-0a3e-4c6a-9c0e-8f6f8e8e6b39"] {
        crate::session::tests::enrol(&log, &crate::session::tests::persona(teammate));
    }
    log.append(
        &StreamId::Tape("voice-dispatcher".into()),
        &json!({"id": "said", "kind": "user", "ts": 1, "text": "what was said on a call"}),
    )
    .unwrap();
    let room: Arc<dyn RoomHandle> = Arc::new(Quiet::new());
    for spelling in [
        "voice-dispatcher",
        "Voice-Dispatcher",
        "VOICE-DISPATCHER",
        "voice-dispatcher.",
        "voice-dispatcher ",
        "VOICE-~1",
        ".",
        "..",
    ] {
        for target in [
            json!({"tape": spelling}),
            json!({"threadId": {"kind": "dm", "key": spelling}}),
        ] {
            let frame = json!({"id": 1, "sub": target});
            let refused =
                remote_control_answer(Seat::Phone, &room, &log, &Parts::default(), frame).await;
            assert_eq!(refused["ok"], false, "{spelling:?}: {refused}");
            assert_eq!(refused["code"], FORBIDDEN, "{spelling:?}: {refused}");
        }
        let page = Command::ThreadPage {
            thread: ThreadId::dm(spelling),
            before: String::new(),
            limit: None,
            through: None,
        };
        assert!(!Seat::Phone.permits(&page), "{spelling:?}");
    }
    for target in [
        json!({"tape": "ada"}),
        json!({"threadId": {"kind": "dm", "key": "3fbb7d63-0a3e-4c6a-9c0e-8f6f8e8e6b39"}}),
    ] {
        let frame = json!({"id": 1, "sub": target});
        let opened =
            remote_control_answer(Seat::Phone, &room, &log, &Parts::default(), frame).await;
        assert_eq!(opened["ok"], true, "{opened}");
    }
    // The desk reads it, as it always has.
    let frame = json!({"id": 1, "sub": {"tape": "voice-dispatcher"}});
    let desk = remote_control_answer(Seat::Desk, &room, &log, &Parts::default(), frame).await;
    assert_eq!(desk["ok"], true, "{desk}");
}

/// Paging is reading too, and needs no subscription first: a companion's
/// `tape.page` and `thread.page` on a DM are held to the rule its
/// subscription is, so the dispatcher's tape under another spelling, and a
/// linked desk's teammate by its node-qualified id (which has no tape here),
/// are refused at the seat on every route, while a teammate's own tape still
/// pages.
#[tokio::test]
async fn a_companion_pages_no_tape_it_could_not_subscribe_to() {
    let log = Log::open(scratch("companion-page-without-subscribing"));
    crate::session::tests::enrol(&log, &crate::session::tests::persona("ada"));
    log.append(
        &StreamId::Tape("voice-dispatcher".into()),
        &json!({"id": "said", "kind": "user", "ts": 1, "text": "what was said on a call"}),
    )
    .unwrap();
    let room: Arc<dyn RoomHandle> = Arc::new(Quiet::new());
    let phone = async |frame: Value| {
        remote_control_answer(Seat::Phone, &room, &log, &Parts::default(), frame).await
    };
    for name in [
        "voice-dispatcher",
        "Voice-Dispatcher",
        "voice-dispatcher.",
        "VOICE-~1",
        "..",
        "desk-1/ada",
        "../ada",
    ] {
        for frame in [
            json!({"id": 1, "cmd": "tape.page", "params": {"personaId": name, "before": ""}}),
            json!({"id": 1, "cmd": "thread.page", "params": {"thread": {"kind": "dm", "key": name}, "before": ""}}),
            json!({"id": 1, "sub": {"tape": name}}),
            json!({"id": 1, "sub": {"threadId": {"kind": "dm", "key": name}}}),
        ] {
            let refused = phone(frame.clone()).await;
            assert_eq!(refused["ok"], false, "{frame}: {refused}");
            assert_eq!(refused["code"], FORBIDDEN, "{frame}: {refused}");
        }
    }
    for frame in [
        json!({"id": 1, "cmd": "tape.page", "params": {"personaId": "ada", "before": ""}}),
        json!({"id": 1, "cmd": "thread.page", "params": {"thread": {"kind": "dm", "key": "ada"}, "before": ""}}),
    ] {
        let paged = phone(frame.clone()).await;
        assert_eq!(paged["ok"], true, "{frame}: {paged}");
    }
}

/// A phone reads one teammate's schedules and nothing it could change them
/// or the room with: no job made, cancelled or quieted, and no room stream,
/// which is where a setting would reach it. A thread between two teammates
/// and a subagent's run are read like a tape: they hold what was said.
#[test]
fn the_phone_seat_reads_a_teammates_schedules_but_changes_none_of_them() {
    use crate::contract::ScheduleKind;
    assert!(Seat::Phone.permits_sub(&Target::Schedules("ada".to_string())));
    assert!(Seat::Phone.permits_sub(&Target::Tape("ada".to_string())));
    assert!(Seat::Phone.permits_sub(&Target::Thread("ada~bob".to_string())));
    assert!(Seat::Phone.permits_sub(&Target::View(ViewName::Roster)));
    assert!(Seat::Phone.permits_sub(&Target::Run("run-1".to_string())));
    assert!(!Seat::Phone.permits_sub(&Target::Room));
    let create = Command::ScheduleCreate {
        persona_id: "ada".to_string(),
        kind: ScheduleKind::Loop,
        when: None,
        every: Some(60_000),
        at: None,
        days: None,
        prompt: "sweep the inbox".to_string(),
        quiet: None,
        reminder: None,
    };
    let cancel = Command::ScheduleCancel {
        id: "job-1".to_string(),
    };
    let quiet = Command::ScheduleSetQuiet {
        id: "job-1".to_string(),
        quiet: true,
    };
    // The whole room's list is every teammate's; a phone asks for one.
    let list = Command::ScheduleList {};
    let settings = Command::SettingsUpdate {
        patch: Map::default(),
    };
    for command in [&create, &cancel, &quiet, &list, &settings] {
        assert!(Seat::Desk.permits(command), "{command:?}");
        assert!(!Seat::Phone.permits(command), "{command:?}");
    }
    assert!(Seat::Desk.permits_sub(&Target::Schedules("ada".to_string())));
}

/// Open loops are a teammate's live carry-overs: desk, owner and phone can
/// read, watch and dismiss them; a read-only link cannot.
#[test]
fn open_loops_are_visible_and_dismissable_from_desk_owner_and_phone_but_not_link() {
    let target = Target::Loops("ada".to_string());
    let list = Command::LoopsList {
        persona_id: "ada".to_string(),
    };
    let dismiss = Command::LoopsDismiss {
        persona_id: "ada".to_string(),
        id: "loop-1".to_string(),
    };
    for seat in [Seat::Desk, Seat::Owner, Seat::Phone] {
        assert!(seat.permits_sub(&target), "{seat:?}");
        assert!(seat.permits(&list), "{seat:?}");
        assert!(seat.permits(&dismiss), "{seat:?}");
    }
    assert!(!Seat::Link.permits_sub(&target));
    assert!(!Seat::Link.permits(&list));
    assert!(!Seat::Link.permits(&dismiss));
}

/// The seat lets `session.set_config` through, so the narrowing happens where
/// the categories are known: effort is the one a phone may set, whatever a
/// harness happens to call it, and anything else a harness serves is not.
#[test]
fn only_a_config_the_session_calls_effort_is_a_phones_to_set() {
    use crate::contract::{SessionConfig, SessionConfigCategory};
    let room = Arc::new(Quiet::new());
    let mut info = idle("ada");
    info.configs = vec![
        SessionConfig {
            id: "reasoning".to_string(),
            name: "Reasoning".to_string(),
            category: Some(SessionConfigCategory::Effort),
            current_id: Some("high".to_string()),
            options: Vec::new(),
            note: None,
        },
        SessionConfig {
            id: "approval".to_string(),
            name: "Approvals".to_string(),
            category: None,
            current_id: Some("ask".to_string()),
            options: Vec::new(),
            note: None,
        },
    ];
    room.set_info(info);
    let handle: Arc<dyn RoomHandle> = room;
    let log = Log::open(scratch("phone-effort-config"));
    assert!(super::effort_config(&log, &handle, "ada", "reasoning"));
    assert!(!super::effort_config(&log, &handle, "ada", "approval"));
    assert!(!super::effort_config(
        &log,
        &handle,
        "ada",
        "nothing-by-that-name"
    ));
    assert!(!super::effort_config(&log, &handle, "bob", "reasoning"));
}

/// A frame the phone can afford travels as a small JPEG; one it cannot
/// decode is stripped as before, and text is untouched either way.
#[test]
fn a_computer_frame_reaches_the_phone_as_a_small_jpeg_or_not_at_all() {
    use base64::{Engine, prelude::BASE64_STANDARD};
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_fn(1600, 900, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 90])
    })
    .write_to(&mut png, image::ImageFormat::Png)
    .unwrap();
    let frame = json!({
        "kind": "computer_frame", "id": "f1", "ts": 1,
        "dataUrl": format!("data:image/png;base64,{}", BASE64_STANDARD.encode(png.into_inner())),
    });
    let small = phone_event(frame);
    let data_url = small["dataUrl"].as_str().unwrap();
    assert!(data_url.starts_with("data:image/jpeg;base64,"));
    let jpeg = BASE64_STANDARD
        .decode(&data_url["data:image/jpeg;base64,".len()..])
        .unwrap();
    assert!(jpeg.len() <= 96 * 1024);
    let decoded = image::load_from_memory(&jpeg).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (720, 405));
    assert!(small.get("mobileTruncated").is_none());

    let junk = json!({"kind": "computer_frame", "id": "f2", "ts": 2, "dataUrl": "data:image/png;base64,AAAA"});
    let stripped = phone_event(junk);
    assert!(stripped.get("dataUrl").is_none());
    assert_eq!(stripped["mobileTruncated"], true);

    // A frame whose capture the desk kept already carries a thumbnail
    // smaller than the phone's copy: the phone is sent the line as it is.
    let kept = json!({
        "kind": "computer_frame", "id": "f3", "ts": 3, "dataUrl": "data:image/jpeg;base64,/9j/",
        "whole": {"mimeType": "image/png", "size": 900_000, "width": 1568, "height": 882},
    });
    assert_eq!(phone_event(kept.clone()), kept);
}

#[tokio::test]
async fn auth_wire_allows_only_desktop_and_disconnect_revokes_its_owner() {
    let quiet = Arc::new(Quiet::new());
    let (_root, log, port) = door_with("auth-wire", quiet.clone());
    let room = crate::wire::Agents {
        log: log.clone(),
        room: quiet.clone(),
        parts: Parts::default(),
    };
    let (tx, mut frames) = mpsc::unbounded_channel();
    let outbox = Outbox {
        work_owner: None,
        client_desk: None,
        call_owner: "desk".into(),
        call_writer: crate::remote::space_settings::Writer::Seat(None),
        pairing_cancel: tokio_util::sync::CancellationToken::new(),
        auth_attempts: Arc::default(),
        backend_auth: Arc::default(),
        pairing: Arc::default(),
        uploads: Arc::default(),
        threads2: Arc::default(),
        roster_options: Arc::default(),
        lean: Arc::default(),
        sender: Outgoing::Desk(tx),
        cancel: tokio_util::sync::CancellationToken::new(),
        max: usize::MAX,
    };
    let commands = [
        (
            "agent.auth.start",
            json!({"personaId":"ada","methodId":"fixture", "command":"ignored-ui-command", "args":["ignored"]}),
        ),
        (
            "agent.auth.poll",
            json!({"personaId":"ada","id":"fixture-attempt"}),
        ),
        (
            "agent.auth.input",
            json!({"personaId":"ada","id":"fixture-attempt","input":"fixture input"}),
        ),
        (
            "agent.auth.cancel",
            json!({"personaId":"ada","id":"fixture-attempt"}),
        ),
    ];
    for (cmd, params) in &commands {
        let frame = json!({"id":1,"cmd":cmd,"params":params});
        answer(
            &frame,
            Seat::Phone,
            &room,
            &outbox,
            &mut HashMap::new(),
            None,
        )
        .await;
        let response: Value = serde_json::from_str(&frames.recv().await.unwrap()).unwrap();
        assert_eq!(response["ok"], false, "{response}");
        assert_eq!(response["code"], FORBIDDEN, "{response}");
    }
    assert!(
        quiet.auth_owner.lock().unwrap().is_none(),
        "phone never reached auth"
    );
    // Or that its account takes no code.
    let frame = json!({"id":1,"cmd":"backend.auth.start","params":{"backendId":"codex-acp","cols":64,"rows":24,"withoutCode":true}});
    answer(
        &frame,
        Seat::DesktopOwner,
        &room,
        &outbox,
        &mut HashMap::new(),
        None,
    )
    .await;
    assert_eq!(
        *quiet.backend_auth_from.lock().unwrap(),
        Some(crate::wire::SigningFrom::Away { code: false })
    );
    let mut socket = desk(port).await;
    for (index, (cmd, params)) in commands.iter().enumerate() {
        let id = index as i64 + 1;
        ask(&mut socket, json!({"id":id,"cmd":cmd,"params":params})).await;
        let response = heard_where(&mut socket, |frame| frame["id"] == id).await;
        assert_eq!(response["ok"], true, "{response}");
        if index == 0 {
            assert_eq!(response["result"]["id"], "fixture-attempt");
        }
        if index == 1 {
            assert_eq!(response["result"]["output"], "ephemeral fixture output");
        }
    }
    // A second authenticated desk knows the UUID but cannot use it as authority.
    let mut other = desk(port).await;
    for (index, (cmd, params)) in commands.iter().enumerate().skip(1) {
        let id = index as i64 + 10;
        ask(&mut other, json!({"id":id,"cmd":cmd,"params":params})).await;
        let response = answered(&mut other, id).await;
        assert_eq!(response["ok"], false, "{response}");
        assert!(
            response["error"]
                .as_str()
                .unwrap()
                .contains("another connection")
        );
    }
    ask(&mut socket, json!({"id":20,"cmd":"agent.auth.poll","params":{"personaId":"ada","id":"fixture-attempt"}})).await;
    let response = answered(&mut socket, 20).await;
    assert_eq!(response["result"]["output"], "ephemeral fixture output");
    let owner = quiet.auth_owner.lock().unwrap().clone().unwrap();
    assert!(!owner.is_cancelled());
    socket.close(None).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), owner.cancelled())
        .await
        .unwrap();
    assert_eq!(log.load(&StreamId::Tape("ada".into())), [] as [Value; 0]);
}

/// An agent's sign-in from its row is the desk's own, a paired desktop's and
/// the owner's phone's, the last two said to be away. Every other seat is
/// told to sign in there, and no other socket can drive this one's attempt.
/// A desktop's ends with the socket that started it, and a phone's with its
/// pairing.
#[tokio::test]
async fn an_agents_sign_in_is_an_owners_and_ends_with_its_socket_or_its_phone() {
    let quiet = Arc::new(Quiet::new());
    let (_root, log, port) = door_with("backend-auth-wire", quiet.clone());
    let room = crate::wire::Agents {
        log: log.clone(),
        room: quiet.clone(),
        parts: Parts::default(),
    };
    let (tx, mut frames) = mpsc::unbounded_channel();
    let outbox = Outbox {
        work_owner: None,
        client_desk: None,
        call_owner: "phone".into(),
        call_writer: crate::remote::space_settings::Writer::Seat(None),
        pairing_cancel: tokio_util::sync::CancellationToken::new(),
        auth_attempts: Arc::default(),
        backend_auth: Arc::default(),
        pairing: Arc::default(),
        uploads: Arc::default(),
        threads2: Arc::default(),
        roster_options: Arc::default(),
        lean: Arc::default(),
        sender: Outgoing::Desk(tx),
        cancel: tokio_util::sync::CancellationToken::new(),
        max: usize::MAX,
    };
    let commands = [
        (
            "backend.auth.start",
            json!({"backendId":"codex-acp","cols":64,"rows":24,"command":"ignored","args":["ignored"],"env":{"X":"ignored"}}),
        ),
        (
            "backend.auth.poll",
            json!({"backendId":"codex-acp","id":"fixture-sign-in"}),
        ),
        (
            "backend.auth.input",
            json!({"backendId":"codex-acp","id":"fixture-sign-in","input":"fixture input"}),
        ),
        (
            "backend.auth.return",
            json!({"backendId":"codex-acp","id":"fixture-sign-in","callbackUrl":"fixture return"}),
        ),
        (
            "backend.auth.cancel",
            json!({"backendId":"codex-acp","id":"fixture-sign-in"}),
        ),
    ];
    for seat in [Seat::Phone, Seat::Owner] {
        for (cmd, params) in &commands {
            let frame = json!({"id":1,"cmd":cmd,"params":params});
            answer(&frame, seat, &room, &outbox, &mut HashMap::new(), None).await;
            let response: Value = serde_json::from_str(&frames.recv().await.unwrap()).unwrap();
            assert_eq!(response["code"], FORBIDDEN, "{seat:?} {cmd}: {response}");
            assert_eq!(response["error"], "Sign in at the desk.", "{seat:?} {cmd}");
        }
    }
    assert!(
        quiet.backend_auth_owner.lock().unwrap().is_none(),
        "neither reached the sign-in"
    );
    // The owner's phone: the socket it began on closes as it opens the page,
    // and the next one it opens goes on with the same attempt.
    let paired = Outbox {
        backend_auth: Arc::default(),
        cancel: tokio_util::sync::CancellationToken::new(),
        ..outbox.clone()
    };
    let back = Outbox {
        cancel: tokio_util::sync::CancellationToken::new(),
        ..paired.clone()
    };
    for (index, (cmd, params)) in commands.iter().enumerate() {
        let on = if index == 0 { &paired } else { &back };
        let frame = json!({"id":1,"cmd":cmd,"params":params});
        answer(
            &frame,
            Seat::PhoneOwner,
            &room,
            on,
            &mut HashMap::new(),
            None,
        )
        .await;
        let response: Value = serde_json::from_str(&frames.recv().await.unwrap()).unwrap();
        assert_eq!(response["ok"], true, "{cmd}: {response}");
        paired.cancel.cancel();
    }
    assert_eq!(
        *quiet.backend_auth_from.lock().unwrap(),
        Some(crate::wire::SigningFrom::Away { code: true })
    );
    let owner = quiet.backend_auth_owner.lock().unwrap().take().unwrap();
    assert!(!owner.is_cancelled(), "it outlives the socket");
    // The phone starting again ends the one it left running, whose cancel
    // never arrived, so its own next try is not refused as already running.
    let mut told = Vec::new();
    for _ in 0..2 {
        let frame = json!({"id":1,"cmd":commands[0].0,"params":commands[0].1});
        answer(
            &frame,
            Seat::PhoneOwner,
            &room,
            &back,
            &mut HashMap::new(),
            None,
        )
        .await;
        let response: Value = serde_json::from_str(&frames.recv().await.unwrap()).unwrap();
        assert_eq!(response["ok"], true, "{response}");
        told.push(quiet.backend_auth_cancels.load(Ordering::SeqCst));
    }
    assert_eq!(told[1], told[0] + 1, "the second ended the first");
    paired.pairing_cancel.cancel();
    assert!(owner.is_cancelled(), "and ends with the pairing");
    // A paired desktop's window signs an agent in as the desk's own does,
    // and the desk is told the person is not at it.
    for (cmd, params) in &commands {
        let frame = json!({"id":1,"cmd":cmd,"params":params});
        answer(
            &frame,
            Seat::DesktopOwner,
            &room,
            &outbox,
            &mut HashMap::new(),
            None,
        )
        .await;
        let response: Value = serde_json::from_str(&frames.recv().await.unwrap()).unwrap();
        assert_eq!(response["ok"], true, "{cmd}: {response}");
    }
    assert_eq!(
        *quiet.backend_auth_from.lock().unwrap(),
        Some(crate::wire::SigningFrom::Away { code: true })
    );
    let mut socket = desk(port).await;
    for (index, (cmd, params)) in commands.iter().enumerate() {
        let id = index as i64 + 1;
        ask(&mut socket, json!({"id":id,"cmd":cmd,"params":params})).await;
        let response = heard_where(&mut socket, |frame| frame["id"] == id).await;
        assert_eq!(response["ok"], true, "{cmd}: {response}");
        if index == 0 {
            assert_eq!(response["result"]["id"], "fixture-sign-in");
        }
        if index == 1 {
            assert_eq!(response["result"]["output"], "ephemeral login output");
            assert_eq!(response["result"]["method"], "terminal");
        }
    }
    // Another desktop that knows the id has no authority over it.
    let mut other = desk(port).await;
    for (index, (cmd, params)) in commands.iter().enumerate().skip(1) {
        let id = index as i64 + 10;
        ask(&mut other, json!({"id":id,"cmd":cmd,"params":params})).await;
        let response = answered(&mut other, id).await;
        assert_eq!(response["ok"], false, "{response}");
        assert!(
            response["error"]
                .as_str()
                .unwrap()
                .contains("another connection")
        );
    }
    assert_eq!(
        *quiet.backend_auth_from.lock().unwrap(),
        Some(crate::wire::SigningFrom::TheDesk)
    );
    let owner = quiet.backend_auth_owner.lock().unwrap().clone().unwrap();
    assert!(!owner.is_cancelled());
    socket.close(None).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), owner.cancelled())
        .await
        .unwrap();
}

#[tokio::test]
async fn remote_controls_are_denied_to_companions() {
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

    {
        let seat = Seat::Phone;
        for (cmd, params) in [
            ("remote.status", json!({})),
            ("remote.configure", json!({"enabled":true,"host":"all"})),
            ("remote.devices", json!({})),
            ("remote.revoke", json!({"deviceId":"any"})),
            ("remote.relay", json!({"deskId":"any"})),
            ("remote.relays", json!({})),
            (
                "remote.public_url",
                json!({"url":"https://desk.example.com"}),
            ),
            ("remote.pairing", json!({})),
            ("remote.pairing", json!({"role":"companion"})),
            ("remote.pairing", json!({"id":"any"})),
            ("remote.pairing", json!({"id":"any","cancel":true})),
            (
                "persona.update",
                json!({"id":"any","patch":{"reach":"machine"}}),
            ),
            ("settings.update", json!({"patch":{"remote":true}})),
        ] {
            let response = remote_control_answer(
                seat,
                &room,
                &desk.log,
                &parts,
                json!({"id":1,"cmd":cmd,"params":params}),
            )
            .await;
            assert_eq!(response["code"], FORBIDDEN, "{seat:?} {cmd}: {response}");
        }
        let response =
            remote_control_answer(seat, &room, &desk.log, &parts, json!({"id":1,"sub":"room"}))
                .await;
        assert_eq!(response["code"], FORBIDDEN, "{seat:?}: {response}");
        // Both roles retain the same useful, read-only phone command.
        let response = remote_control_answer(
            seat,
            &room,
            &desk.log,
            &parts,
            json!({"id":1,"cmd":"models.list"}),
        )
        .await;
        assert_eq!(response["ok"], true, "{seat:?}: {response}");
    }
    assert!(
        !remote.status().enabled,
        "denied configure must not reach Remote"
    );
    assert!(remote.devices().is_empty());

    for (cmd, params) in [
        ("remote.status", json!({})),
        ("remote.configure", json!({"enabled":false,"host":"all"})),
        ("remote.devices", json!({})),
        ("remote.revoke", json!({"deviceId":"already-absent"})),
    ] {
        let response = remote_control_answer(
            Seat::Desk,
            &room,
            &desk.log,
            &parts,
            json!({"id":1,"cmd":cmd,"params":params}),
        )
        .await;
        assert_eq!(response["ok"], true, "{cmd}: {response}");
    }
    let weak = Arc::downgrade(&remote);
    drop(remote);
    assert!(
        weak.upgrade().is_none(),
        "desk controls must not form a strong cycle"
    );
    assert!(parts.remote.upgrade().is_none());
    let response = remote_control_answer(
        Seat::Desk,
        &room,
        &desk.log,
        &parts,
        json!({"id":1,"cmd":"remote.status"}),
    )
    .await;
    assert_eq!(response["ok"], false);
    assert!(
        response["error"]
            .as_str()
            .unwrap()
            .contains("not available")
    );
}

#[tokio::test]
async fn desk_pairing_commands_start_poll_and_cancel_sealed_pairing() {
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
    let response = remote_control_answer(
        Seat::Desk,
        &room,
        &desk.log,
        &parts,
        json!({"id":1,"cmd":"remote.configure","params":{"enabled":true,"host":"all"}}),
    )
    .await;
    assert_eq!(response["ok"], true, "{response}");
    for params in [json!({}), json!({"role":"companion"})] {
        let response = remote_control_answer(
            Seat::Desk,
            &room,
            &desk.log,
            &parts,
            json!({"id":1,"cmd":"remote.pairing","params":params}),
        )
        .await;
        assert_eq!(response["ok"], true, "{response}");
        assert!(
            response["result"]["url"]
                .as_str()
                .unwrap()
                .starts_with("hotline://pair?v=2")
        );
        assert!(response["result"].get("manual").is_none());
        let id = response["result"]["id"].as_str().unwrap();
        let pending = remote_control_answer(
            Seat::Desk,
            &room,
            &desk.log,
            &parts,
            json!({"id":1,"cmd":"remote.pairing","params":{"id":id}}),
        )
        .await;
        assert_eq!(pending, json!({"id":1,"ok":true,"result":null}));
        let cancelled = remote_control_answer(
            Seat::Desk,
            &room,
            &desk.log,
            &parts,
            json!({"id":1,"cmd":"remote.pairing","params":{"id":id,"cancel":true}}),
        )
        .await;
        assert_eq!(cancelled, json!({"id":1,"ok":true}));
    }
    for params in [json!({"cancel":true}), json!({"id":"any","role":"owner"})] {
        let refused = remote_control_answer(
            Seat::Desk,
            &room,
            &desk.log,
            &parts,
            json!({"id":1,"cmd":"remote.pairing","params":params}),
        )
        .await;
        assert_eq!(refused["ok"], false, "{refused}");
    }
    remote.configure(false, "all").await.unwrap();
}

#[tokio::test]
async fn a_desktop_disconnect_does_not_drop_an_inflight_mutation() {
    let pending = Arc::new(PendingStop::default());
    let mut room = Quiet::new();
    room.pending_stop = Some(pending.clone());
    let (_root, _log, port) = door_with("desk-pending-stop", Arc::new(room));
    let mut socket = desk(port).await;
    let persona = create(&mut socket, 0, "Ada").await;
    ask(
        &mut socket,
        json!({"id":1,"cmd":"computer.stop","params":{"personaId":persona["id"]}}),
    )
    .await;
    tokio::time::timeout(Duration::from_secs(3), pending.entered.cancelled())
        .await
        .unwrap();
    socket.close(None).await.unwrap();
    drop(socket);
    // Unlike a revoked phone, the local desk's mutation must finish.
    assert!(
        tokio::time::timeout(Duration::from_millis(50), pending.dropped.cancelled())
            .await
            .is_err()
    );
    pending.release.cancel();
    tokio::time::timeout(Duration::from_secs(3), pending.dropped.cancelled())
        .await
        .unwrap();
    assert!(pending.completed.is_cancelled());
}

#[tokio::test]
async fn space_setup_belongs_to_the_desk_and_only_a_paired_desktop_can_ask_a_server_to_switch() {
    for seat in [
        Seat::Desk,
        Seat::Phone,
        Seat::Owner,
        Seat::PhoneOwner,
        Seat::DesktopOwner,
        Seat::Link,
    ] {
        assert_eq!(
            seat.permits(&Command::SpacesSetup {
                name: None,
                ack: None
            }),
            seat == Seat::Desk
        );
        assert_eq!(
            seat.capabilities().contains(&"spaceSetup"),
            seat == Seat::Desk
        );
        assert_eq!(
            seat.permits(&Command::SpacesReleaseStarter {
                key: "a-key".into(),
                id: "starter".into()
            }),
            seat == Seat::DesktopOwner
        );
    }
    let (_root, log, port) = door("space-setup");
    let mut socket = desk(port).await;
    ask(
        &mut socket,
        json!({"id":1,"cmd":"spaces.setup","params":{}}),
    )
    .await;
    let status = heard(&mut socket).await;
    assert_eq!(status["result"], json!({"space":null,"upgraded":false}));
    ask(
        &mut socket,
        json!({"id":2,"cmd":"spaces.setup","params":{"name":"Studio"}}),
    )
    .await;
    let answer = heard(&mut socket).await;
    assert_eq!(answer["result"]["space"]["name"], "Studio");
    assert_eq!(
        crate::spaces::stored(&log).unwrap().unwrap().id,
        answer["result"]["space"]["id"]
    );
}

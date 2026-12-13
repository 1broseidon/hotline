use super::*;

#[tokio::test]
async fn a_new_teammate_takes_the_rooms_defaults() {
    let (root, log, port) = door("defaults");
    let mut socket = desk(port).await;

    let created = create(&mut socket, 1, "  Ada  ").await;
    let id = created["id"].as_str().unwrap();
    assert_eq!(created["name"], "Ada");
    assert_eq!(created["goal"], "");
    assert_eq!(created["backendId"], "hotline");
    assert_eq!(
        created["cwd"],
        json!(paths::default_workspace(&root, id).to_string_lossy())
    );
    assert_eq!(
        created["mcpPolicy"],
        json!({ "mode": "none", "serverIds": [] })
    );
    assert_eq!(created["sessionCheckpoints"], json!([]));
    assert_eq!(created["createdAt"], created["updatedAt"]);
    // Absent, not null: the workspace is the wall, and a teammate that never
    // asked for the machine says nothing about reach at all.
    assert!(created.get("reach").is_none(), "{created}");
    assert!(created.get("team").is_none(), "{created}");
    // No room default and no last model used: the driver picks at start.
    assert!(created.get("modelId").is_none(), "{created}");

    // And it is the room's own record, not a value the door made up, as a
    // client is served it.
    let served: Vec<Value> = room::roster(&log).iter().map(Persona::served).collect();
    assert_eq!(json!(served), json!([created]));
}

#[tokio::test]
async fn a_draft_that_names_things_keeps_them() {
    let (_root, _log, port) = door("draft");
    let mut socket = desk(port).await;

    let draft = PersonaDraft {
        name: "Bob".to_string(),
        goal: Some("  Keep the harbour running.  ".to_string()),
        team: Some("harbour".to_string()),
        backend_id: Some("cursor".to_string()),
        cwd: Some("/tmp/harbour".to_string()),
        reach: Some(crate::contract::Reach::Machine),
        folders: None,
        model_id: Some("gpt-5".to_string()),
        effort_id: None,
        computer: None,
        background_work: Some(true),
        face_seed: None,
    };
    ask(
        &mut socket,
        json!({ "id": 1, "cmd": "persona.create", "params": { "draft": draft } }),
    )
    .await;
    let created = heard(&mut socket).await["result"].clone();
    assert_eq!(created["goal"], "Keep the harbour running.");
    assert_eq!(created["team"], "harbour");
    // `cursor` is Grok Build's old id: the teammate is made on Grok Build.
    assert_eq!(created["backendId"], "grok-build");
    assert_eq!(created["cwd"], "/tmp/harbour");
    assert_eq!(created["reach"], "machine");
    assert_eq!(created["modelId"], "gpt-5");
    assert_eq!(created["backgroundWork"], true);
}

/// A working directory the person chooses that is itself a link is kept as
/// the folder it leads to now, since a teammate on workspace reach is never
/// opened through a link at its root later. Folders above it are kept as
/// spelled, links or not, and a link to no folder is refused.
#[cfg(unix)]
#[tokio::test]
async fn a_chosen_working_directory_that_is_a_link_is_kept_as_its_folder() {
    let (root, log, port) = door("cwd-link");
    let mut socket = desk(port).await;
    let real = root.join("real");
    std::fs::create_dir_all(real.join("project")).unwrap();
    let alias = root.join("alias");
    std::os::unix::fs::symlink(&real, &alias).unwrap();
    let linked = root.join("linked");
    std::os::unix::fs::symlink(real.join("project"), &linked).unwrap();
    let resolved = dunce::canonicalize(real.join("project")).unwrap();
    let draft = |cwd: &std::path::Path| PersonaDraft {
        name: "Bob".to_string(),
        goal: None,
        team: None,
        backend_id: None,
        cwd: Some(cwd.to_string_lossy().into_owned()),
        reach: None,
        folders: None,
        model_id: None,
        effort_id: None,
        computer: None,
        background_work: None,
        face_seed: None,
    };

    ask(
        &mut socket,
        json!({ "id": 1, "cmd": "persona.create", "params": { "draft": draft(&linked) } }),
    )
    .await;
    let created = heard(&mut socket).await["result"].clone();
    assert_eq!(created["cwd"], json!(resolved.to_string_lossy()));

    let through = alias.join("project");
    ask(
        &mut socket,
        json!({ "id": 2, "cmd": "persona.create", "params": { "draft": draft(&through) } }),
    )
    .await;
    let kept = heard(&mut socket).await["result"].clone();
    assert_eq!(kept["cwd"], json!(through.to_string_lossy()));

    let id = kept["id"].as_str().unwrap().to_string();
    ask(
        &mut socket,
        json!({ "id": 3, "cmd": "persona.update", "params": { "id": id, "patch": { "cwd": linked } } }),
    )
    .await;
    let updated = heard(&mut socket).await["result"].clone();
    assert_eq!(updated["cwd"], json!(resolved.to_string_lossy()));

    let dangling = root.join("dangling");
    std::os::unix::fs::symlink(root.join("gone"), &dangling).unwrap();
    ask(
        &mut socket,
        json!({ "id": 4, "cmd": "persona.update", "params": { "id": id, "patch": { "cwd": dangling } } }),
    )
    .await;
    let refused = heard(&mut socket).await;
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(
        updated,
        room::roster(&log)
            .into_iter()
            .find(|p| p.id == id)
            .unwrap()
            .served()
    );

    // Which directory it is, the desk reads when the folder is chosen and
    // never takes from a client; choosing the same path again reads it anew.
    let identity = |path: &std::path::Path| json!(crate::tools::path_identity(path).unwrap());
    assert_eq!(created["cwdIdentity"], identity(&resolved));
    ask(
        &mut socket,
        json!({ "id": 5, "cmd": "persona.update", "params": { "id": id, "patch": { "cwdIdentity": "1:1", "name": "Bobby" } } }),
    )
    .await;
    let named = heard(&mut socket).await["result"].clone();
    assert_eq!(named["cwdIdentity"], identity(&resolved));
    std::fs::rename(&resolved, root.join("project-was")).unwrap();
    std::fs::create_dir(&resolved).unwrap();
    ask(
        &mut socket,
        json!({ "id": 6, "cmd": "persona.update", "params": { "id": id, "patch": { "cwd": resolved } } }),
    )
    .await;
    let chosen = heard(&mut socket).await["result"].clone();
    assert_eq!(chosen["cwd"], json!(resolved.to_string_lossy()));
    assert_eq!(chosen["cwdIdentity"], identity(&resolved));
    assert_ne!(chosen["cwdIdentity"], named["cwdIdentity"]);
}

#[tokio::test]
async fn a_patch_is_folded_over_the_teammate_and_the_whole_record_is_written_again() {
    let (_root, log, port) = door("update");
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let id = ada["id"].as_str().unwrap().to_string();

    ask(
        &mut socket,
        json!({ "id": 2, "cmd": "persona.update", "params": { "id": id, "patch": { "name": "Ada Lovelace" } } }),
    )
    .await;
    let updated = heard(&mut socket).await["result"].clone();
    assert_eq!(updated["name"], "Ada Lovelace");
    assert_eq!(updated["goal"], ada["goal"]);
    assert_eq!(updated["createdAt"], ada["createdAt"]);
    let served: Vec<Value> = room::roster(&log).iter().map(Persona::served).collect();
    assert_eq!(json!(served), json!([updated]));

    ask(
        &mut socket,
        json!({ "id": 3, "cmd": "persona.update", "params": { "id": "nobody", "patch": {} } }),
    )
    .await;
    let refused = heard(&mut socket).await;
    assert_eq!(refused["ok"], false);
    assert_eq!(refused["error"], "There is no teammate nobody.");
}

#[tokio::test]
async fn a_teammates_bubble_is_one_of_the_named_colours_or_grey_and_null_puts_its_own_back() {
    let (_root, log, port) = door("bubble");
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let id = ada["id"].as_str().unwrap().to_string();
    assert!(ada.get("bubble").is_none(), "{ada}");

    ask(
        &mut socket,
        json!({ "id": 2, "cmd": "persona.update", "params": { "id": id, "patch": { "bubble": "violet" } } }),
    )
    .await;
    let violet = heard(&mut socket).await["result"].clone();
    assert_eq!(violet["bubble"], "violet");
    assert_eq!(json!(room::roster(&log))[0]["bubble"], "violet");

    // Gold is a face's hue but not a bubble's: it sits beside a waiting card's amber.
    ask(
        &mut socket,
        json!({ "id": 3, "cmd": "persona.update", "params": { "id": id, "patch": { "bubble": "gold" } } }),
    )
    .await;
    let refused = heard(&mut socket).await;
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(json!(room::roster(&log))[0]["bubble"], "violet");

    ask(
        &mut socket,
        json!({ "id": 4, "cmd": "persona.update", "params": { "id": id, "patch": { "bubble": "grey" } } }),
    )
    .await;
    let grey = heard(&mut socket).await["result"].clone();
    assert_eq!(grey["bubble"], "grey");

    ask(
        &mut socket,
        json!({ "id": 5, "cmd": "persona.update", "params": { "id": id, "patch": { "bubble": null } } }),
    )
    .await;
    let own = heard(&mut socket).await["result"].clone();
    assert!(own.get("bubble").is_none(), "{own}");
}

#[tokio::test]
async fn a_setting_is_one_event_per_key_and_null_puts_the_default_back() {
    let (_root, log, port) = door("settings");
    let mut socket = desk(port).await;

    ask(
        &mut socket,
        json!({ "id": 1, "cmd": "settings.update", "params": { "patch": { "theme": "dark", "chapterIdleHours": 2 } } }),
    )
    .await;
    let settings = heard(&mut socket).await["result"].clone();
    assert_eq!(settings["theme"], "dark");
    assert_eq!(settings["chapterIdleHours"], 2);

    ask(
        &mut socket,
        json!({ "id": 2, "cmd": "settings.update", "params": { "patch": { "chapterIdleHours": null } } }),
    )
    .await;
    let cleared = heard(&mut socket).await["result"].clone();
    assert_eq!(cleared["chapterIdleHours"], 8);
    assert_eq!(json!(room::settings(&log)), cleared);
}

/// The owner's "Use initial" clears a picture, and can set nothing else there.
#[tokio::test]
async fn a_patch_can_clear_a_picture_but_not_invent_one() {
    let (root, _log, port) = door("avatar-clear");
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let id = ada["id"].as_str().unwrap();
    let kept = paths::avatar_path(&root, id, &"ab".repeat(32)).unwrap();
    std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
    std::fs::write(&kept, b"png").unwrap();

    ask(
        &mut socket,
        json!({ "id": 2, "cmd": "persona.update", "params": { "id": id, "patch": {
            "avatar": { "hash": "ab".repeat(32), "by": "person", "updatedAt": "now" } } } }),
    )
    .await;
    let refused = answered(&mut socket, 2).await;
    assert_eq!(refused["ok"], false, "{refused}");

    ask(
        &mut socket,
        json!({ "id": 3, "cmd": "persona.update", "params": { "id": id, "patch": { "avatar": null } } }),
    )
    .await;
    let cleared = answered(&mut socket, 3).await;
    assert_eq!(cleared["ok"], true, "{cleared}");
    assert!(!kept.exists());
}

/// The phone's own create builds exactly the draft it cannot express: a
/// workspace reach, this desk's default workspace, no computer and no
/// background work — proved by reading the fields back off the written
/// persona, not by trusting the params the phone sent. Unknown fields the
/// phone JSON might carry, `reach`, `cwd` and `computer` among them, are
/// ignored on this command the same way they are on every other mobile one:
/// none of the `Command` variants sets `deny_unknown_fields`.
#[tokio::test]
async fn mobile_persona_create_builds_a_confined_draft_the_phone_could_not_express() {
    let (root, log, port) = door("mobile-create-confined");
    let mut socket = desk(port).await;
    let request_id = "b1f0c8b2-1c2b-4e2a-9a3d-6e4b5b6a7c8d";
    ask(
        &mut socket,
        json!({
            "id": 1,
            "cmd": "mobile.persona_create",
            "params": {
                "requestId": request_id,
                "name": "Ada",
                "goal": "Keep the harbour running",
                "reach": "machine",
                "cwd": "/etc",
                "computer": { "enabled": true },
            },
        }),
    )
    .await;
    let answer = answered(&mut socket, 1).await;
    assert_eq!(answer["ok"], true, "{answer}");
    let created = answer["result"].clone();
    assert_eq!(created["id"], request_id);
    assert_eq!(created["name"], "Ada");
    assert_eq!(created["goal"], "Keep the harbour running");
    assert_eq!(created["backendId"], "hotline");
    assert!(created.get("reach").is_none(), "{created}");
    assert!(created.get("computer").is_none(), "{created}");
    assert_eq!(created["backgroundWork"], false);
    assert_eq!(
        created["cwd"],
        json!(paths::default_workspace(&root, request_id).to_string_lossy())
    );
    assert_eq!(room::roster(&log).len(), 1);
}

/// A retried `requestId` after a lost acknowledgement returns the teammate
/// already made rather than a second one.
#[tokio::test]
async fn a_repeated_request_id_does_not_duplicate_the_teammate() {
    let (_root, log, port) = door("mobile-create-idempotent");
    let mut socket = desk(port).await;
    let request_id = "c2a1d9c3-2d3c-4f3b-8b4e-7f5c6c7b8d9e";
    let make = json!({
        "id": 1,
        "cmd": "mobile.persona_create",
        "params": { "requestId": request_id, "name": "Ada" },
    });
    ask(&mut socket, make.clone()).await;
    let first = answered(&mut socket, 1).await["result"].clone();

    let mut retry = make.clone();
    retry["id"] = json!(2);
    ask(&mut socket, retry).await;
    let second = answered(&mut socket, 2).await["result"].clone();

    assert_eq!(first, second);
    assert_eq!(room::roster(&log).len(), 1);
}

/// Why a harness is unavailable can name the machine's accounts and folders:
/// the owner reads it, a companion reads only that it is unavailable.
#[tokio::test]
async fn a_companion_reads_that_a_harness_is_unavailable_not_why() {
    let handle: Arc<dyn RoomHandle> = Arc::new(Quiet::new());
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    let request = json!({"id": 1, "cmd": "backends.list", "params": {}});
    let reason = |answer: &Value| answer["result"][1]["unavailable"].clone();
    let owner = remote_control_answer(
        Seat::Owner,
        &handle,
        &log,
        &Parts::default(),
        request.clone(),
    )
    .await;
    assert_eq!(reason(&owner), "Not signed in.");
    assert!(owner["result"][0].get("modes").is_none());
    assert_eq!(owner["result"][2]["modes"][0]["id"], "auto");
    let phone = remote_control_answer(Seat::Phone, &handle, &log, &Parts::default(), request).await;
    assert_eq!(phone["ok"], true, "{phone}");
    assert_eq!(reason(&phone), super::PRIVATE_REASON);
    assert!(phone["result"][2].get("modes").is_none());
    assert!(phone["result"][0].get("unavailable").is_none());
}

/// A bad uuid, a blank name, an unknown backend and one `backends.list`
/// reports unavailable are each refused with a sentence a phone can show.
#[tokio::test]
async fn mobile_persona_create_refuses_a_bad_uuid_a_blank_name_and_a_backend_that_is_not_ready() {
    let (_root, _log, port) = door("mobile-create-refusals");
    let mut socket = desk(port).await;
    for (n, params, needle) in [
        (
            1,
            json!({ "requestId": "not-a-uuid", "name": "Ada" }),
            "requestId must be a uuid",
        ),
        (
            2,
            json!({ "requestId": "d3b2e0d4-3e4d-405c-9c5f-8a6d7d8c9e0f", "name": "   " }),
            "needs a name",
        ),
        (
            3,
            json!({
                "requestId": "e4c3f1e5-4f5e-416d-ad6a-9b7e8e9dafa0",
                "name": "Ada",
                "backendId": "nope",
            }),
            "no harness nope",
        ),
        (
            4,
            json!({
                "requestId": "f5d4a2f6-5a6f-427e-be7b-ac8f9fabab11",
                "name": "Ada",
                "backendId": "cursor",
            }),
            "not ready",
        ),
    ] {
        ask(
            &mut socket,
            json!({ "id": n, "cmd": "mobile.persona_create", "params": params }),
        )
        .await;
        let refused = answered(&mut socket, n).await;
        assert_eq!(refused["ok"], false, "{refused}");
        let error = refused["error"].as_str().unwrap();
        assert!(error.contains(needle), "{error}");
    }
}

/// With a session up, a harness's setting goes to it, and is kept on the
/// teammate as well, so the next session opens on it.
#[tokio::test]
async fn session_set_config_on_an_acp_teammate_goes_to_the_room() {
    let quiet = Arc::new(Quiet::new());
    let (_root, log, port) = door_with("set-config-acp", quiet.clone());
    let mut socket = desk(port).await;
    let draft = PersonaDraft {
        name: "Bob".to_string(),
        goal: None,
        team: None,
        backend_id: Some("cursor".to_string()),
        cwd: None,
        reach: None,
        folders: None,
        model_id: None,
        effort_id: None,
        computer: None,
        background_work: None,
        face_seed: None,
    };
    ask(
        &mut socket,
        json!({ "id": 1, "cmd": "persona.create", "params": { "draft": draft } }),
    )
    .await;
    let created = answered(&mut socket, 1).await["result"].clone();
    let id = created["id"].as_str().unwrap();
    let mut running = idle(id);
    running.state = SessionState::Ready;
    running.session_id = Some("live".to_string());
    quiet.set_info(running);

    ask(
        &mut socket,
        json!({
            "id": 2,
            "cmd": "session.set_config",
            "params": { "personaId": id, "configId": "effort", "value": "high" },
        }),
    )
    .await;
    let answer = answered(&mut socket, 2).await;
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["result"]["configs"][0]["id"], "effort");
    assert_eq!(answer["result"]["configs"][0]["currentId"], "high");
    assert_eq!(room::roster(&log)[0].effort_id.as_deref(), Some("high"));
}

#[tokio::test]
async fn persona_create_fills_model_id_from_the_room_default() {
    let (_root, _log, port) = door("create-default-model");
    let mut socket = desk(port).await;
    ask(
        &mut socket,
        json!({
            "id": 1,
            "cmd": "settings.update",
            "params": { "patch": { "defaultModelId": "anthropic/claude" } },
        }),
    )
    .await;
    assert_eq!(answered(&mut socket, 1).await["ok"], true);

    let created = create(&mut socket, 2, "Ada").await;
    assert_eq!(created["modelId"], "anthropic/claude");
}

#[tokio::test]
async fn persona_create_fills_model_id_from_the_last_used_when_no_default() {
    let (_root, _log, port) = door("create-last-model");
    let mut socket = desk(port).await;
    ask(
        &mut socket,
        json!({
            "id": 1,
            "cmd": "settings.update",
            "params": { "patch": { "lastModelId": "openai/gpt" } },
        }),
    )
    .await;
    assert_eq!(answered(&mut socket, 1).await["ok"], true);

    let created = create(&mut socket, 2, "Ada").await;
    assert_eq!(created["modelId"], "openai/gpt");
}

#[tokio::test]
async fn persona_create_leaves_model_id_absent_when_the_room_has_no_preference() {
    let (_root, _log, port) = door("create-no-model");
    let mut socket = desk(port).await;
    let created = create(&mut socket, 1, "Ada").await;
    assert!(created.get("modelId").is_none(), "{created}");
}

/// The fake room's start reports a model, which is enough for the wire to
/// remember it as the last one used.
#[tokio::test]
async fn session_start_writes_last_model_id_from_the_sessions_info() {
    let (_root, log, port) = door("start-last-model");
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let id = ada["id"].as_str().unwrap();

    ask(
        &mut socket,
        json!({ "id": 2, "cmd": "session.start", "params": { "personaId": id } }),
    )
    .await;
    let answer = answered(&mut socket, 2).await;
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(room::settings(&log)["lastModelId"], "anthropic/claude");
}

/// A harness picks its own model and only says so once running, so what a
/// start reports is written to a teammate that has none: the band can name
/// it before the child is started again. The room's last model is Hotline Agent's alone.
#[tokio::test]
async fn session_start_writes_the_reported_model_on_an_acp_teammate() {
    let (_root, log, port) = door("start-acp-model");
    let mut socket = desk(port).await;
    let draft = PersonaDraft {
        name: "Bob".to_string(),
        goal: None,
        team: None,
        backend_id: Some("cursor".to_string()),
        cwd: None,
        reach: None,
        folders: None,
        model_id: None,
        effort_id: None,
        computer: None,
        background_work: None,
        face_seed: None,
    };
    ask(
        &mut socket,
        json!({ "id": 1, "cmd": "persona.create", "params": { "draft": draft } }),
    )
    .await;
    let id = answered(&mut socket, 1).await["result"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    ask(
        &mut socket,
        json!({ "id": 2, "cmd": "session.start", "params": { "personaId": id } }),
    )
    .await;
    let answer = answered(&mut socket, 2).await;
    assert_eq!(answer["ok"], true, "{answer}");
    let bob = room::roster(&log)
        .into_iter()
        .find(|persona| persona.id == id)
        .unwrap();
    assert_eq!(bob.model_id.as_deref(), Some("anthropic/claude"));
    assert!(
        room::settings(&log).get("lastModelId").is_none(),
        "a harness's model is the teammate's, not the room's last"
    );
}

/// The teammate's own choices win over what its harness reports: a start
/// reporting another model leaves the model, mode and effort the teammate
/// has as they are, for its next session to be set to again.
#[tokio::test]
async fn session_start_keeps_the_model_mode_and_effort_an_acp_teammate_has() {
    let (_root, log, port) = door("start-acp-keeps");
    let mut socket = desk(port).await;
    let draft = PersonaDraft {
        name: "Bob".to_string(),
        goal: None,
        team: None,
        backend_id: Some("cursor".to_string()),
        cwd: None,
        reach: None,
        folders: None,
        model_id: Some("composer-1".to_string()),
        effort_id: Some("high".to_string()),
        computer: None,
        background_work: None,
        face_seed: None,
    };
    ask(
        &mut socket,
        json!({ "id": 1, "cmd": "persona.create", "params": { "draft": draft } }),
    )
    .await;
    let id = answered(&mut socket, 1).await["result"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    ask(
        &mut socket,
        json!({ "id": 2, "cmd": "session.set_mode", "params": { "personaId": id, "modeId": "plan" } }),
    )
    .await;
    let mode = answered(&mut socket, 2).await;
    assert_eq!(mode["ok"], true, "{mode}");

    ask(
        &mut socket,
        json!({ "id": 3, "cmd": "session.start", "params": { "personaId": id } }),
    )
    .await;
    let answer = answered(&mut socket, 3).await;
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["result"]["currentModelId"], "anthropic/claude");
    let bob = room::roster(&log)
        .into_iter()
        .find(|persona| persona.id == id)
        .unwrap();
    assert_eq!(bob.model_id.as_deref(), Some("composer-1"));
    assert_eq!(bob.mode_id.as_deref(), Some("plan"));
    assert_eq!(bob.effort_id.as_deref(), Some("high"));
}

/// A patch that changes what a teammate can use restarts it; a patch of
/// only the name does not, because the driver is not built from the name.
#[tokio::test]
async fn persona_update_of_reach_reattaches_and_a_name_patch_does_not() {
    let quiet = Arc::new(Quiet::new());
    let (_root, _log, port) = door_with("reattach-persona", quiet.clone());
    let mut socket = desk(port).await;
    let ada = create(&mut socket, 1, "Ada").await;
    let id = ada["id"].as_str().unwrap().to_string();

    ask(
        &mut socket,
        json!({
            "id": 2,
            "cmd": "persona.update",
            "params": { "id": id, "patch": { "reach": "machine" } },
        }),
    )
    .await;
    assert_eq!(answered(&mut socket, 2).await["ok"], true);
    assert_eq!(quiet.reattached(), vec![id.clone()]);
    assert_eq!(*quiet.invalidations.lock().unwrap(), vec![id.clone()]);

    ask(
        &mut socket,
        json!({
            "id": 3,
            "cmd": "persona.update",
            "params": { "id": id, "patch": { "name": "Ada Lovelace" } },
        }),
    )
    .await;
    assert_eq!(answered(&mut socket, 3).await["ok"], true);
    assert_eq!(
        quiet.reattached(),
        vec![id.clone()],
        "a name patch reattached a second time"
    );
    assert_eq!(*quiet.invalidations.lock().unwrap(), vec![id.clone()]);

    ask(
        &mut socket,
        json!({
            "id": 4,
            "cmd": "persona.update",
            "params": { "id": id, "patch": { "reach": "invalid" } },
        }),
    )
    .await;
    assert_eq!(answered(&mut socket, 4).await["ok"], false);
    assert_eq!(
        *quiet.invalidations.lock().unwrap(),
        vec![id],
        "an invalid patch must not revoke a working session"
    );
}

/// A face seed is the draft's, checked as `avatar.preview` checks it: a
/// plain seed is kept on the teammate with the bubble its face wears, a
/// seed that is empty, long, or not plain is refused before anything is
/// written, and `persona.update` never changes one.
#[tokio::test]
async fn a_draft_keeps_a_plain_face_seed_and_refuses_any_other() {
    let (_root, log, port) = door("face-seed");
    let mut socket = desk(port).await;
    let seed = "3fbb7d63-0a3e-4c6a-9c0e-8f6f8e8e6b39";

    ask(
        &mut socket,
        json!({ "id": 1, "cmd": "avatar.preview", "params": { "seed": seed } }),
    )
    .await;
    let preview = answered(&mut socket, 1).await;
    assert_eq!(preview["ok"], true, "{preview}");
    let svg = preview["result"]["svg"].as_str().unwrap();
    assert!(svg.starts_with("<svg"), "{svg}");
    assert!(!svg.contains("<script") && !svg.contains("<image"), "{svg}");
    assert!(room::roster(&log).is_empty(), "a preview writes nothing");

    ask(
        &mut socket,
        json!({ "id": 2, "cmd": "persona.create", "params": { "draft": { "name": "Ada", "faceSeed": seed } } }),
    )
    .await;
    let made = answered(&mut socket, 2).await["result"].clone();
    assert_eq!(made["faceSeed"], seed);
    let id = made["id"].as_str().unwrap().to_string();
    let worn = crate::session::avatar::face::own_bubble(seed).name;
    if worn == crate::session::avatar::face::own_bubble(&id).name {
        assert!(made.get("bubble").is_none(), "{made}");
    } else {
        assert_eq!(made["bubble"], worn);
    }

    let long = "a".repeat(65);
    for (n, bad) in [
        "",
        long.as_str(),
        "a b",
        "../ada",
        "ada.png",
        "ädä",
        "<svg>",
    ]
    .into_iter()
    .enumerate()
    {
        let n = i64::try_from(n).unwrap();
        ask(
            &mut socket,
            json!({ "id": 10 + n, "cmd": "avatar.preview", "params": { "seed": bad } }),
        )
        .await;
        let refused = answered(&mut socket, 10 + n).await;
        assert_eq!(refused["ok"], false, "{bad:?} previewed: {refused}");
        ask(
            &mut socket,
            json!({ "id": 30 + n, "cmd": "persona.create", "params": { "draft": { "name": "Bea", "faceSeed": bad } } }),
        )
        .await;
        let refused = answered(&mut socket, 30 + n).await;
        assert_eq!(refused["ok"], false, "{bad:?} made a teammate: {refused}");
    }
    assert_eq!(
        room::roster(&log).len(),
        1,
        "a refused seed makes no teammate"
    );

    ask(
        &mut socket,
        json!({ "id": 50, "cmd": "persona.update", "params": { "id": id, "patch": { "faceSeed": "other" } } }),
    )
    .await;
    assert_eq!(answered(&mut socket, 50).await["ok"], true);
    assert_eq!(room::roster(&log)[0].face_seed.as_deref(), Some(seed));
}

/// The phone asks for a model with the draft. Only the owner's follow-up
/// can grant a mode, including when this agent has no running session.
#[tokio::test]
async fn a_mobile_model_survives_the_owners_separate_mode_choice() {
    let handle: Arc<dyn RoomHandle> = Arc::new(Quiet::new());
    let root = tempfile::tempdir().unwrap();
    let log = Log::open(root.path());
    let parts = Parts::default();
    let id = "dbba50fe-76cf-4079-9dc0-fe2b9dc3a249";
    let create = json!({
        "id": 1, "cmd": "mobile.persona_create",
        "params": {
            "requestId": id, "name": "Ada", "backendId": "codex",
            "modelId": "model-a", "modeId": "auto"
        }
    });
    let draft = remote_control_answer(Seat::Owner, &handle, &log, &parts, create).await;
    assert_eq!(draft["ok"], true, "{draft}");
    assert_eq!(draft["result"]["modelId"], "model-a");
    assert!(draft["result"].get("modeId").is_none());
    let access = json!({
        "id": 2, "cmd": "mobile.persona_access", "params": { "id": id, "modeId": "auto" }
    });
    let refused = remote_control_answer(Seat::Phone, &handle, &log, &parts, access.clone()).await;
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(room::roster(&log)[0].mode_id.is_none());
    let saved = remote_control_answer(Seat::Owner, &handle, &log, &parts, access).await;
    assert_eq!(saved["ok"], true, "{saved}");
    let roster = room::roster(&log);
    assert_eq!(roster.len(), 1);
    assert_eq!(roster[0].model_id.as_deref(), Some("model-a"));
    assert_eq!(roster[0].mode_id.as_deref(), Some("auto"));
}

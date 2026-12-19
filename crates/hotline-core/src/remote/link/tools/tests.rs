use super::*;

fn standing() -> Standing {
    Standing {
        space: "dfam".into(),
        root: "root".into(),
        local: "beastie-1".into(),
        members: vec![
            MemberDesk {
                key: "studio-key".into(),
                admission: "studio-1".into(),
                id: "studio".into(),
                name: "Studio".into(),
            },
            MemberDesk {
                key: "beastie-key".into(),
                admission: "beastie-1".into(),
                id: "beastie".into(),
                name: "Beastie".into(),
            },
        ],
    }
}

#[test]
fn a_legacy_book_with_grants_loads_as_legacy_scope() {
    let dir = tempfile::tempdir().unwrap();
    let id = Uuid::new_v4().to_string();
    let legacy = json!({
        "revision": 3,
        "shared": [{
            "id": id,
            "server": "search",
            "name": "Search",
            "revision": 2,
            "fingerprint": "f",
            "space": "dfam",
            "root": "root",
            "admission": "beastie-1"
        }],
        "grants": [{
            "id": "g",
            "tool": id,
            "binding": {
                "space": "dfam",
                "root": "root",
                "local": "beastie-1",
                "admission": "studio-1",
                "key": "studio-key",
                "target": "beastie"
            },
            "desk_id": "studio",
            "persona_id": "ada",
            "name": "Ada",
            "desk_name": "Studio"
        }]
    });
    std::fs::write(dir.path().join(BOOK), serde_json::to_vec(&legacy).unwrap()).unwrap();
    let book = load(dir.path()).unwrap();
    assert_eq!(book.revision, 3);
    assert_eq!(book.shared.len(), 1);
    assert_eq!(book.shared[0].server, "search");
    assert_eq!(book.shared[0].scope, ShareScope::Legacy);
}

#[test]
fn a_share_counts_only_under_the_space_and_admission_it_was_made_in() {
    let now = standing();
    let share = Shared {
        id: Uuid::new_v4().to_string(),
        server: "search".into(),
        name: "Search".into(),
        revision: 1,
        fingerprint: "f".into(),
        space: "dfam".into(),
        root: "root".into(),
        admission: "beastie-1".into(),
        scope: ShareScope::Space,
    };
    assert!(now.holds(&share));
    for change in [
        |s: &mut Shared| s.space = "other".into(),
        |s: &mut Shared| s.root = "older".into(),
        |s: &mut Shared| s.admission = "beastie-0".into(),
    ] {
        let mut old = share.clone();
        change(&mut old);
        assert!(!now.holds(&old));
    }
}

#[test]
fn a_question_over_the_link_names_one_action_and_nothing_else() {
    let call = Ask::parse(&json!({
        "action":"call","server":"s","revision":3,"tool":"query","arguments":{"q":"x"}
    }))
    .unwrap();
    assert!(matches!(call, Ask::Call { revision: 3, .. }));
    for refused in [
        json!({"action":"call","server":"s","revision":3,"tool":"query"}),
        json!({"action":"list","server":"s","revision":3,"command":"rm"}),
        json!({"action":"catalog","url":"https://example.invalid"}),
        json!({"action":"changed","revision":4}),
        json!({"action":"run"}),
        json!({"action":"list","server":"s","revision":-1}),
    ] {
        assert!(Ask::parse(&refused).is_none(), "{refused}");
    }
}

#[test]
fn a_catalog_from_another_desk_is_refused_whole_unless_it_is_what_a_desk_sends() {
    let offer = |change: fn(&mut Value)| {
        let mut catalog = json!({"revision": 4, "servers": [{
            "id": Uuid::new_v4().to_string(), "name": "Linear\u{202e}", "revision": 2,
            "state": "ready", "granted": ["cleo"],
        }]});
        change(&mut catalog["servers"][0]);
        serde_json::from_value::<Catalog>(catalog)
            .ok()
            .and_then(seen::checked)
    };
    let kept = offer(|_| {}).unwrap();
    assert_eq!(kept.servers[0].name, linked::plain("Linear\u{202e}", 64));
    for change in [
        (|s: &mut Value| s["id"] = "search".into()) as fn(&mut Value),
        |s| s["state"] = "offline".into(),
        |s| s["state"] = "needsUpdate".into(),
        |s| s["granted"] = json!(["../ada"]),
        |s| s["command"] = "rm -rf".into(),
    ] {
        assert!(offer(change).is_none());
    }
}

#[test]
fn a_tool_from_another_desk_is_shown_only_in_the_shape_an_agent_can_use() {
    let tool = |name: &str, description: Value, schema: Value| {
        gateway::fits(&json!({"name": name, "description": description, "inputSchema": schema}))
    };
    let object = json!({"type": "object"});
    assert!(tool("search_issues", "Find issues.".into(), object.clone()));
    assert!(!tool("", "".into(), object.clone()));
    assert!(!tool("rm; echo", "".into(), object.clone()));
    assert!(!tool(&"a".repeat(65), "".into(), object.clone()));
    assert!(!tool("a", "x".repeat(1025).into(), object));
    assert!(!tool("a", "".into(), json!("schema")));
    assert!(!tool(
        "a",
        "".into(),
        json!({"enum": ["x".repeat(17 * 1024)]})
    ));
    assert!(!tool("a", Value::Null, json!({"type": "object"})));
}

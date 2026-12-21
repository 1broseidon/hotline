//! The wire shapes that grow by adding: a reader of the old shape still
//! reads the new one, and the new one still reads the old.

use serde_json::json;
use ts_rs::TS;

use super::*;

#[test]
fn voice_input_mode_is_additive_and_legacy_calls_keep_audio() {
    for value in [
        json!({"cmd":"voice.status","params":{}}),
        json!({"cmd":"voice.call_start","params":{"callId":"fixture"}}),
    ] {
        let command = serde_json::from_value::<Command>(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(command).unwrap(), value);
    }
    let old_reply: VoiceCall = serde_json::from_value(json!({
        "callId":"fixture", "input":["audio/wav"], "output":"audio/wav"
    }))
    .unwrap();
    assert_eq!(old_reply.input_mode, VoiceInputMode::Audio);
    let text_start = serde_json::from_value::<Command>(json!({
        "cmd":"voice.call_start", "params":{"callId":"fixture","inputMode":"text"}
    }))
    .unwrap();
    assert!(matches!(
        text_start,
        Command::VoiceCallStart {
            input_mode: Some(VoiceInputMode::Text),
            ..
        }
    ));
    assert!(
        serde_json::from_value::<Command>(json!({
            "cmd":"voice.call_start", "params":{"callId":"fixture","inputMode":"partial"}
        }))
        .is_err()
    );
}

#[test]
fn direct_voice_readiness_is_an_additive_optional_field() {
    let old: VoiceStatus = serde_json::from_value(json!({
        "capabilities":["voiceDirectCalls"], "available":true,
        "budget":{"dayUsd":2,"monthUsd":20,"spentDayUsd":0,"spentMonthUsd":0}
    }))
    .unwrap();
    assert!(!old.direct_available);
    assert!(VoiceStatus::decl(&ts_rs::Config::default()).contains("directAvailable?: boolean"));
    // The counts of how replies were said are additive too.
    assert_eq!(old.replies, None);
    assert!(VoiceStatus::decl(&ts_rs::Config::default()).contains("replies?: Array<VoiceReplies>"));
    assert!(serde_json::to_value(&old).unwrap().get("replies").is_none());
}

#[test]
fn images_settings_and_status_have_additive_wire_shapes() {
    let config = ts_rs::Config::default();
    assert_eq!(
        serde_json::to_value(ImageSettings::default()).unwrap(),
        json!({})
    );
    assert!(ImageSettings::decl(&config).contains("provider?: string"));
    assert!(ImageSettings::decl(&config).contains("model?: string"));
    assert!(SpendingSettings::decl(&config).contains("voice: BudgetLimits"));
    assert!(BudgetLimits::decl(&config).contains("dayUsd?: number"));
    assert!(BudgetLimits::decl(&config).contains("monthUsd?: number"));
    assert!(SpendingBudget::decl(&config).contains("dayUsd: number | null"));
    assert!(VoiceBudget::decl(&config).contains("dayUsd?: number"));
    assert!(ImagesStatus::decl(&config).contains("unavailable?: string"));
    assert!(ImagesStatus::decl(&config).contains("provider?: string"));
    assert!(ImagesStatus::decl(&config).contains("model?: string"));
    assert!(ImagesStatus::decl(&config).contains("spending?: SpendingSummary"));
    assert!(ImagesStatus::decl(&config).contains("spendingUnavailable?: string"));
    let command = Command::ImagesStatus {};
    let value = json!({"cmd": "images.status", "params": {}});
    assert_eq!(serde_json::to_value(&command).unwrap(), value);
    assert_eq!(serde_json::from_value::<Command>(value).unwrap(), command);
}

#[test]
fn an_agent_event_is_stamped_with_where_it_came_from_additively() {
    // A tape written before posts were stamped reads, and writes back, as it
    // was: a restore puts it back unchanged and this is how it is read.
    let old = json!({"kind":"agent","id":"a1","ts":1,"text":"hello"});
    let event: TranscriptEvent = serde_json::from_value(old.clone()).unwrap();
    assert!(matches!(
        &event,
        TranscriptEvent::Agent {
            from: None,
            scheduled: None,
            ..
        }
    ));
    assert_eq!(serde_json::to_value(&event).unwrap(), old);
    let posted = json!({
        "kind":"agent","id":"a2","ts":2,"text":"the fix is in",
        "from":{"thread":"c1","kind":"call"},
        "scheduled":{"jobId":"j1","kind":"loop","name":"Crane check","operatorCreated":true,"quiet":true},
    });
    let event: TranscriptEvent = serde_json::from_value(posted.clone()).unwrap();
    assert_eq!(serde_json::to_value(&event).unwrap(), posted);
}

#[test]
fn a_question_delivery_round_trips_with_and_without_its_work() {
    let plain = json!({
        "kind":"delivery","id":"q","ts":1,
        "cause":{"kind":"question","requestId":"r","personaId":"ada","name":"Ada","threadKey":"ada~bob","about":"x"},
        "text":"t",
    });
    let event: TranscriptEvent = serde_json::from_value(plain.clone()).unwrap();
    assert_eq!(serde_json::to_value(&event).unwrap(), plain);
    let mut about_work = plain;
    about_work["cause"]["work"] = json!("w");
    let event: TranscriptEvent = serde_json::from_value(about_work.clone()).unwrap();
    assert_eq!(serde_json::to_value(&event).unwrap(), about_work);
}

/// The phone's and an older window's cancel, which says nothing more, is the
/// Stop it always was; the window's Interrupt says so, on either command.
#[test]
fn a_cancel_is_a_stop_unless_it_says_it_interrupts() {
    let dm = json!({"kind":"dm","key":"ada"});
    for (stop, interrupt) in [
        (
            json!({"cmd":"session.cancel","params":{"personaId":"ada"}}),
            json!({"cmd":"session.cancel","params":{"personaId":"ada","interrupt":true}}),
        ),
        (
            json!({"cmd":"thread.cancel","params":{"thread":dm}}),
            json!({"cmd":"thread.cancel","params":{"thread":dm,"interrupt":true}}),
        ),
    ] {
        for (value, interrupts) in [(&stop, false), (&interrupt, true)] {
            let command = serde_json::from_value::<Command>(value.clone()).unwrap();
            assert!(
                matches!(
                    command,
                    Command::SessionCancel { interrupt, .. }
                        | Command::ThreadCancel { interrupt, .. } if interrupt == interrupts
                ),
                "{value}"
            );
            assert_eq!(&serde_json::to_value(&command).unwrap(), value);
        }
    }
    let decl = Command::decl(&ts_rs::Config::default());
    assert!(
        decl.contains(
            r#""cmd": "session.cancel", "params": { personaId: string, interrupt?: boolean, }"#
        ),
        "{decl}"
    );
    assert!(
        decl.contains(
            r#""cmd": "thread.cancel", "params": { thread: ThreadId, interrupt?: boolean, }"#
        ),
        "{decl}"
    );
}

#[test]
fn a_thread_names_its_desk_only_when_it_is_on_a_linked_one() {
    let here = ThreadId::side("s1");
    assert_eq!(
        serde_json::to_value(&here).unwrap(),
        json!({"kind":"side","key":"s1"})
    );
    assert_eq!(here.to_string(), "side:s1");
    let there = ThreadId::side("s1").on_desk("grizzly-desk");
    let written = json!({"desk":"grizzly-desk","kind":"side","key":"s1"});
    assert_eq!(serde_json::to_value(&there).unwrap(), written);
    assert_eq!(serde_json::from_value::<ThreadId>(written).unwrap(), there);
    assert_eq!(there.to_string(), "grizzly-desk/side:s1");
    assert_ne!(here, there);
    for thread in [&here, &there, &ThreadId::pair("laptop-desk/clementine~lou")] {
        assert_eq!(ThreadId::parse(&thread.to_string()).as_ref(), Some(thread));
    }
    for bad in ["side", "side:", "/side:s1", "nowhere:s1", "desk/side"] {
        assert_eq!(ThreadId::parse(bad), None, "{bad}");
    }
    assert!(ThreadId::decl(&ts_rs::Config::default()).contains("desk?: string"));
}

#[test]
fn what_crosses_a_link_grows_only_by_fields_an_older_desk_leaves_out() {
    let plain = json!({
        "kind":"request","requestId":"r","fromPersonaId":"ada","to":"bob",
        "message":"m","intent":"ask",
    });
    let request: LinkedDelivery = serde_json::from_value(plain.clone()).unwrap();
    assert_eq!(serde_json::to_value(&request).unwrap(), plain);
    let mut grown = plain;
    grown["about"] = json!("h");
    grown["files"] = json!([{"name":"q3.csv","data":"YSxi"}]);
    let request: LinkedDelivery = serde_json::from_value(grown.clone()).unwrap();
    assert_eq!(serde_json::to_value(&request).unwrap(), grown);

    let result = json!({"kind":"result","requestId":"r","reply":"done","failed":false});
    let read: LinkedDelivery = serde_json::from_value(result.clone()).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), result);
    let mut stopped = json!({"kind":"result","requestId":"r","reply":"stopped","failed":true});
    stopped["stoppedByPerson"] = json!(true);
    let read: LinkedDelivery = serde_json::from_value(stopped.clone()).unwrap();
    assert!(matches!(
        read,
        LinkedDelivery::Result {
            stopped_by_person: true,
            ..
        }
    ));
    assert_eq!(serde_json::to_value(&read).unwrap(), stopped);

    let aside = json!({"kind":"aside","id":"a","fromPersonaId":"lou","to":"clementine",
        "from":{"kind":"side","key":"s1"},"text":"runner 3 is green","level":"note",
        "requestId":"h"});
    let read: LinkedDelivery = serde_json::from_value(aside.clone()).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), aside);
    let decl = LinkedDelivery::decl(&ts_rs::Config::default());
    for optional in [
        "about?: string",
        "stoppedByPerson?: boolean",
        "requestId?: string",
    ] {
        assert!(decl.contains(optional), "{optional}: {decl}");
    }

    let roster: Command =
        serde_json::from_value(json!({"cmd":"federation.roster","params":{"teammates":[]}}))
            .unwrap();
    assert_eq!(
        roster,
        Command::FederationRoster {
            teammates: Vec::new(),
            features: Vec::new(),
            comms: None,
            reach: None,
        }
    );
    assert_eq!(
        serde_json::to_value(&roster).unwrap(),
        json!({"cmd":"federation.roster","params":{"teammates":[]}})
    );
    assert!(
        Command::decl(&ts_rs::Config::default())
            .contains("teammates: Array<LinkedTeammate>, features?: Array<string>")
    );
}

/// What `federation.deliver` carried in 0.50.2, as that build reads it: the
/// shape an older desk linked with this one has.
mod desk_0502 {
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Serialize, Deserialize)]
    #[serde(
        tag = "kind",
        rename_all = "camelCase",
        rename_all_fields = "camelCase"
    )]
    pub enum LinkedDelivery {
        Request {
            request_id: String,
            from_persona_id: String,
            to: String,
            message: String,
            intent: String,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            continues: Option<String>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            about: Option<String>,
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            files: Vec<serde_json::Value>,
        },
        Result {
            request_id: String,
            reply: String,
            failed: bool,
            #[serde(default, skip_serializing_if = "std::ops::Not::not")]
            stopped_by_person: bool,
        },
        Aside {
            id: String,
            from_persona_id: String,
            to: String,
            from: serde_json::Value,
            text: String,
            level: serde_json::Value,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            about: Option<serde_json::Value>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            request_id: Option<String>,
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            files: Vec<serde_json::Value>,
        },
    }

    /// The words 0.50.2 keeps of a roster's `features`.
    pub const FEATURES: &[&str] = &["asides"];

    /// The commands 0.50.2 reads from a linked desk, as it reads them.
    #[derive(Debug, Deserialize)]
    #[serde(tag = "cmd", content = "params", rename_all_fields = "camelCase")]
    pub enum Command {
        #[serde(rename = "federation.roster")]
        Roster {
            teammates: Vec<serde_json::Value>,
            #[serde(default)]
            features: Vec<String>,
        },
        #[serde(rename = "federation.unlink")]
        Unlink {},
    }
}

/// "Allow cross-desk communications" (0.51) and a 0.50.2 desk: the side this
/// build says in its roster is a field that desk leaves out, its roster
/// reads here as saying no side, and the ask is a command that desk cannot
/// read, so its handler refuses the frame before anything runs (this build
/// never sends it one: it asks only a desk whose roster says `comms`).
#[test]
fn an_older_desk_reads_a_roster_with_a_side_and_refuses_the_ask() {
    let roster = serde_json::to_value(Command::FederationRoster {
        teammates: Vec::new(),
        features: vec!["asides".into(), "inbox".into(), "comms".into()],
        comms: Some(LinkSide::Off),
        reach: None,
    })
    .unwrap();
    assert_eq!(roster["params"]["comms"], "off");
    let read: desk_0502::Command = serde_json::from_value(roster).unwrap();
    assert!(matches!(
        read,
        desk_0502::Command::Roster { teammates, features } if teammates.is_empty() && features.len() == 3
    ));
    let goodbye: desk_0502::Command =
        serde_json::from_value(serde_json::to_value(Command::FederationUnlink {}).unwrap())
            .unwrap();
    assert!(matches!(goodbye, desk_0502::Command::Unlink {}));

    let theirs: Command = serde_json::from_value(
        json!({"cmd": "federation.roster", "params": {"teammates": [], "features": ["asides"]}}),
    )
    .unwrap();
    assert!(matches!(
        theirs,
        Command::FederationRoster { comms: None, .. }
    ));
    let answer: CommsAnswer = serde_json::from_value(json!({})).unwrap();
    assert_eq!(answer.side, None, "an empty answer is not now");
    assert!(serde_json::from_value::<CommsAnswer>(json!({"side": "on", "note": "x"})).is_err());
}

/// task-607: where the desk that made a link can be dialled back rides the
/// roster as `reach`, absent from a desk older than `dialback` and from every
/// roster that says nothing of it; an empty one says nowhere, and a field
/// this build does not know is refused rather than half read.
#[test]
fn a_roster_says_where_its_desk_is_dialled_back_only_when_it_says_so() {
    let older: Command = serde_json::from_value(json!({"cmd": "federation.roster",
        "params": {"teammates": [], "features": ["asides", "inbox", "comms"], "comms": "on"}}))
    .unwrap();
    assert!(matches!(
        older,
        Command::FederationRoster { reach: None, .. }
    ));
    let reach = LinkReach {
        url: Some("https://192.168.1.5:8788".into()),
        public: None,
        relay: Some("https://relay.example/base/relay/laptop/".into()),
    };
    let sent = serde_json::to_value(Command::FederationRoster {
        teammates: Vec::new(),
        features: vec!["dialback".into()],
        comms: None,
        reach: Some(reach.clone()),
    })
    .unwrap();
    assert_eq!(
        sent["params"]["reach"],
        json!({"url": "https://192.168.1.5:8788", "relay": "https://relay.example/base/relay/laptop/"})
    );
    let read: Command = serde_json::from_value(sent).unwrap();
    assert!(matches!(read, Command::FederationRoster { reach: Some(said), .. } if said == reach));
    let nowhere: LinkReach = serde_json::from_value(json!({})).unwrap();
    assert!(!nowhere.any());
    assert!(serde_json::from_value::<LinkReach>(json!({"url": "https://a", "via": "x"})).is_err());
}

/// A 0.50.2 desk linked with this build cannot read an item or a receipt,
/// so its handler refuses the frame before anything runs, and drops the
/// `inbox` feature word it does not know, so it is never sent one in the
/// first place; this build reads every frame that desk sends as it did.
#[test]
fn an_older_desk_refuses_an_item_or_a_receipt_and_this_build_reads_its_frames() {
    let item = LinkedDelivery::Item(LinkedItem {
        id: "i1".into(),
        from_persona_id: "clementine".into(),
        to: "lou".into(),
        title: "CI runners".into(),
        body: "Check them.".into(),
        wants: InboxWants::Answer,
        waiting: false,
        reply_to: None,
        files: Vec::new(),
    });
    let receipt = LinkedDelivery::Receipt(LinkedReceipt {
        id: "i1".into(),
        fate: LinkedFate::In,
    });
    let fetch = LinkedDelivery::Fetch(LinkedFetch {
        id: "i1".into(),
        file: 0,
        at: 0,
        len: 10,
    });
    for new in [&item, &receipt, &fetch] {
        let frame = serde_json::to_value(new).unwrap();
        assert!(
            serde_json::from_value::<desk_0502::LinkedDelivery>(frame.clone()).is_err(),
            "0.50.2 read {frame}"
        );
    }
    let roster_features = ["asides", "inbox"];
    let kept: Vec<&str> = roster_features
        .into_iter()
        .filter(|said| desk_0502::FEATURES.contains(said))
        .collect();
    assert_eq!(kept, ["asides"], "0.50.2 keeps no word it does not know");

    for old in [
        json!({"kind":"request","requestId":"r","fromPersonaId":"ada","to":"bob","message":"m","intent":"ask"}),
        json!({"kind":"result","requestId":"r","reply":"done","failed":false,"stoppedByPerson":true}),
        json!({"kind":"aside","id":"a","fromPersonaId":"lou","to":"clementine",
               "from":{"kind":"side","key":"s1"},"text":"t","level":"note"}),
    ] {
        let read: LinkedDelivery = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), old);
        let back: desk_0502::LinkedDelivery = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(&back).unwrap(), old);
    }
}

/// An item crosses as exactly its allow-list: a field it does not name, a
/// `wants` this build does not know or a receipt code it does not know
/// refuses the whole frame, and what it does name writes back as it was.
#[test]
fn an_item_crosses_as_its_allow_list_and_a_field_beyond_it_refuses_the_frame() {
    let plain = json!({"kind":"item","id":"i1","fromPersonaId":"clementine","to":"lou",
        "title":"CI runners","body":"Check them.","wants":"answer"});
    let read: LinkedDelivery = serde_json::from_value(plain.clone()).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), plain);
    let mut full = plain.clone();
    full["waiting"] = json!(true);
    full["replyTo"] = json!("o1");
    let read: LinkedDelivery = serde_json::from_value(full.clone()).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), full);
    for (field, value) in [
        ("notice", json!("expired")),
        ("held", json!(false)),
        ("state", json!("taken")),
        ("about", json!({"kind":"side","key":"s1"})),
        ("fromThread", json!({"kind":"dm","key":"clementine"})),
        ("files", json!([{"name":"q3.csv","data":"YSxi"}])),
        ("topic", json!("t")),
        ("receipts", json!([])),
        ("fromDesk", json!("mallory-desk")),
    ] {
        let mut beyond = plain.clone();
        beyond[field] = value;
        assert!(
            serde_json::from_value::<LinkedDelivery>(beyond).is_err(),
            "{field} was let through"
        );
    }
    let mut unknown = plain;
    unknown["wants"] = json!("everything");
    assert!(serde_json::from_value::<LinkedDelivery>(unknown).is_err());
    let receipt = json!({"kind":"receipt","id":"i1","fate":"declined"});
    let read: LinkedDelivery = serde_json::from_value(receipt.clone()).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), receipt);
    for bad in [
        json!({"kind":"receipt","id":"i1","fate":"approved"}),
        json!({"kind":"receipt","id":"i1","fate":"in","approvedBy":"person"}),
    ] {
        assert!(serde_json::from_value::<LinkedDelivery>(bad).is_err());
    }
    // A refusal code a newer desk words that this one does not know reads
    // as a plain refusal.
    let answer: LinkedAnswer =
        serde_json::from_value(json!({"delivery":"refused","why":"tomorrow"})).unwrap();
    assert_eq!(answer.why, Some(LinkedRefusal::Refused));
    let decl = LinkedItem::decl(&ts_rs::Config::default());
    for optional in [
        "waiting?: boolean",
        "replyTo?: string",
        "files?: Array<LinkedItemFile>",
    ] {
        assert!(decl.contains(optional), "{optional}: {decl}");
    }
}

/// An item names its files by name, size and hash and carries none of
/// their bytes; a piece of one is asked for by the item's id, the file's
/// place, where it starts and how long it is, and answered with that piece
/// alone. A field beyond any of these refuses the frame, and `fetching` is
/// a code an answer and a receipt both say.
#[test]
fn an_items_files_cross_as_names_sizes_and_hashes_and_a_piece_as_its_allow_list() {
    let sum = "a".repeat(64);
    let named = json!({"kind":"item","id":"i1","fromPersonaId":"clementine","to":"lou",
        "title":"Logs","wants":"nothing","body":"",
        "files":[{"name":"logs.bin","size":1_200_000,"sha256":sum}]});
    let read: LinkedDelivery = serde_json::from_value(named.clone()).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), named);
    for (field, value) in [
        ("data", json!("YSxi")),
        ("path", json!("/etc/passwd")),
        ("offset", json!(0)),
    ] {
        let mut beyond = named.clone();
        beyond["files"][0][field] = value;
        assert!(
            serde_json::from_value::<LinkedDelivery>(beyond).is_err(),
            "{field} was let through"
        );
    }
    let mut bare = named;
    bare["files"][0].as_object_mut().unwrap().remove("sha256");
    assert!(serde_json::from_value::<LinkedDelivery>(bare).is_err());

    let fetch = json!({"kind":"fetch","id":"i1","file":0,"at":524_288,"len":524_288});
    let read: LinkedDelivery = serde_json::from_value(fetch.clone()).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), fetch);
    let mut beyond = fetch;
    beyond["path"] = json!("../../secret");
    assert!(serde_json::from_value::<LinkedDelivery>(beyond).is_err());
    let chunk: LinkedChunk = serde_json::from_value(json!({"data":"YSxi"})).unwrap();
    assert_eq!(chunk.data, "YSxi");
    assert!(serde_json::from_value::<LinkedChunk>(json!({"data":"YSxi","more":"x"})).is_err());

    let answer: LinkedAnswer = serde_json::from_value(json!({"delivery":"fetching"})).unwrap();
    assert_eq!(answer.delivery, LinkedLanded::Fetching);
    let receipt: LinkedDelivery =
        serde_json::from_value(json!({"kind":"receipt","id":"i1","fate":"fetching"})).unwrap();
    assert_eq!(
        receipt,
        LinkedDelivery::Receipt(LinkedReceipt {
            id: "i1".into(),
            fate: LinkedFate::Fetching,
        })
    );
}

/// A model's speeds are an optional field beside `fast`: a choice kept or
/// sent before it (an agent's offer on disk, a catalogue, a reply the
/// phone reads) reads with none and writes back as it was, `fast`
/// untouched; one with speeds says them, Standard first, and the type says
/// the field may be absent.
#[test]
fn a_models_speeds_are_an_additive_optional_field_beside_fast() {
    for kept in [
        json!({"id":"gpt-6-sol","name":"6 Sol","fast":true}),
        json!({"id":"gpt-daybreak","name":"Daybreak","efforts":[{"id":"low","name":"Low"}]}),
    ] {
        let read: ConfigChoice = serde_json::from_value(kept.clone()).unwrap();
        assert_eq!(read.speeds, None, "{kept}");
        assert_eq!(serde_json::to_value(&read).unwrap(), kept);
    }
    let with = json!({"id":"gpt-6.2-sol","name":"6.2 Sol","fast":true,"speeds":[
        {"id":"off","name":"Standard"},{"id":"on","name":"Fast"},{"id":"ultrafast","name":"Ultrafast"}]});
    let read: ConfigChoice = serde_json::from_value(with.clone()).unwrap();
    assert_eq!(read.fast, Some(true));
    let ids: Vec<&str> = read
        .speeds
        .iter()
        .flatten()
        .map(|speed| speed.id.as_str())
        .collect();
    assert_eq!(ids, ["off", "on", "ultrafast"]);
    assert_eq!(serde_json::to_value(&read).unwrap(), with);
    let decl = ConfigChoice::decl(&ts_rs::Config::default());
    assert!(decl.contains("fast?: boolean"), "{decl}");
    assert!(decl.contains("speeds?: Array<ConfigChoice>"), "{decl}");
}

#[test]
fn open_loops_commands_target_and_shape_round_trip() {
    let config = ts_rs::Config::from_env();
    let decl = OpenLoop::decl(&config);
    assert!(decl.contains("reviewBy?: number"), "{decl}");
    assert!(decl.contains("jobId?: string"), "{decl}");
    let list = Command::LoopsList {
        persona_id: "ada".into(),
    };
    let list_json = json!({"cmd": "loops.list", "params": {"personaId": "ada"}});
    assert_eq!(serde_json::to_value(&list).unwrap(), list_json);
    assert_eq!(serde_json::from_value::<Command>(list_json).unwrap(), list);

    let dismiss = Command::LoopsDismiss {
        persona_id: "ada".into(),
        id: "l1".into(),
    };
    let dismiss_json = json!({"cmd": "loops.dismiss", "params": {"personaId": "ada", "id": "l1"}});
    assert_eq!(serde_json::to_value(&dismiss).unwrap(), dismiss_json);
    assert_eq!(
        serde_json::from_value::<Command>(dismiss_json).unwrap(),
        dismiss
    );

    let target = Target::Loops("ada".into());
    let target_json = json!({"loops": "ada"});
    assert_eq!(serde_json::to_value(&target).unwrap(), target_json);
    assert_eq!(
        serde_json::from_value::<Target>(target_json).unwrap(),
        target
    );
}

#[test]
fn a_space_member_record_reads_back_as_it_was_signed_and_its_commands_round_trip() {
    let full = json!({
        "v": 1, "space": "12345678-1234-4123-8123-123456789abc", "type": "desk",
        "subject": {"id": "desk-b", "key": "noise", "signKey": "ed25519", "name": "Studio",
            "reach": ["https://10.0.0.2:7443"], "kind": "server"},
        "signer": "desk-a", "seq": 7, "ts": 1_765_600_000_000_i64,
        "ext": {"later": {"any": [1, "shape"]}}, "sig": "signature"
    });
    let record: SpaceMemberRecord = serde_json::from_value(full.clone()).unwrap();
    assert_eq!(record.record_type, SpaceMemberType::Desk);
    assert_eq!(serde_json::to_value(&record).unwrap(), full);

    // A subject says only what it has, and the reserved fields are always
    // written, so every desk signs and checks the same fields.
    let bare = json!({
        "v": 1, "space": "s", "type": "remove", "subject": {"id": "phone-1", "key": "noise"},
        "signer": "desk-a", "ts": 1, "sig": "signature"
    });
    let removal: SpaceMemberRecord = serde_json::from_value(bare).unwrap();
    assert_eq!(
        serde_json::to_value(&removal).unwrap(),
        json!({
            "v": 1, "space": "s", "type": "remove", "subject": {"id": "phone-1", "key": "noise"},
            "signer": "desk-a", "seq": 0, "ts": 1, "ext": {}, "sig": "signature"
        })
    );

    for (command, wire) in [
        (
            Command::FederationMembers {
                records: vec![removal.clone()],
                reach: None,
                snapshot: None,
            },
            json!({"cmd": "federation.members", "params": {"records": [removal]}}),
        ),
        (
            Command::FederationMembers {
                records: vec![removal.clone()],
                reach: Some(
                    [(
                        "noise".to_string(),
                        vec!["https://desk.example".to_string()],
                    )]
                    .into(),
                ),
                snapshot: None,
            },
            json!({"cmd": "federation.members", "params": {
                "records": [removal], "reach": {"noise": ["https://desk.example"]},
            }}),
        ),
        (
            Command::SpacesMembers {},
            json!({"cmd": "spaces.members", "params": {}}),
        ),
        (
            Command::SpacesRemove {
                id: "desk-b".into(),
                key: None,
                compromised: false,
                dry_run: false,
            },
            json!({"cmd": "spaces.remove", "params": {"id": "desk-b"}}),
        ),
        (
            Command::SpacesRemove {
                id: "desk-b".into(),
                key: Some("key-b".into()),
                compromised: true,
                dry_run: true,
            },
            json!({"cmd": "spaces.remove", "params": {"id": "desk-b", "key": "key-b", "compromised": true, "dryRun": true}}),
        ),
        (
            Command::SpacesSetComms { on: false },
            json!({"cmd": "spaces.set_comms", "params": {"on": false}}),
        ),
    ] {
        assert_eq!(serde_json::to_value(&command).unwrap(), wire);
        assert_eq!(serde_json::from_value::<Command>(wire).unwrap(), command);
    }

    let answer = json!({
        "space": {"id": "s", "name": "Work"},
        "desks": [{"deskId": "desk-a", "name": "Den", "key": "noise", "state": "needsUpdate", "self": true, "kind": "desktop"}],
        "devices": [{"id": "phone-1", "name": "Phone", "kind": "phone", "key": "noise"}],
        "retired": [{"id":"old","key":"retired-key","kind":"server"}],
        "log": [{"id": "r1", "ts": 1, "signer": "desk-a", "type": "device",
            "subject": {"id": "phone-1", "key": "noise"}},
            {"id": "r2", "ts": 2, "signer": "desk-a", "type": "setting",
            "subject": {"id": "comms", "key": ""}, "on": false}],
        "comms": true,
        "records": []
    });
    let read: SpaceMembersAnswer = serde_json::from_value(answer.clone()).unwrap();
    assert_eq!(read.members.desks[0].state, SpaceDeskState::NeedsUpdate);
    assert_eq!(serde_json::to_value(&read).unwrap(), answer);
}

/// Archiving adds one optional stamp to a teammate and two commands. A
/// record from before it reads as a teammate that is not archived, and one
/// that is not archived is written without the stamp, so an older reader and
/// the room stream see the record they always did.
#[test]
fn archiving_is_an_additive_stamp_on_a_teammate_and_two_commands() {
    let before = json!({
        "id": "ada", "name": "Ada", "goal": "", "backendId": "hotline", "cwd": "/tmp/ada",
        "mcpPolicy": {"mode": "none", "serverIds": []},
        "sessionCheckpoints": [], "createdAt": 1, "updatedAt": 2,
    });
    let mut ada = Persona::from_record(&before).unwrap();
    assert_eq!(ada.archived_at, None);
    assert!(json!(ada).get("archivedAt").is_none());
    ada.archived_at = Some(3);
    let kept = json!(ada);
    assert_eq!(kept["archivedAt"], 3);
    assert_eq!(Persona::from_record(&kept).unwrap(), ada);

    for (wire, command) in [
        (
            "persona.archive",
            Command::PersonaArchive { id: "ada".into() },
        ),
        (
            "persona.restore",
            Command::PersonaRestore { id: "ada".into() },
        ),
    ] {
        let frame = json!({"cmd": wire, "params": {"id": "ada"}});
        assert_eq!(serde_json::to_value(&command).unwrap(), frame);
        assert_eq!(serde_json::from_value::<Command>(frame).unwrap(), command);
    }
}

/// A refusal's `code` is spelt on the wire as the type says, so the window
/// reads it by type and never by the sentence beside it.
#[test]
fn a_refusal_code_is_spelt_as_its_type() {
    for code in [
        RefusalCode::Forbidden,
        RefusalCode::UnknownTeammate,
        RefusalCode::Unreadable,
        RefusalCode::Rule,
    ] {
        assert_eq!(serde_json::to_value(code).unwrap(), code.code());
        assert_eq!(
            serde_json::from_value::<RefusalCode>(json!(code.code())).unwrap(),
            code
        );
    }
}

/// The window and the phone read which settings a Space keeps from this one
/// type; each key is spelt on the wire as the room and a record spell it.
#[test]
fn a_space_setting_is_spelt_as_its_room_key() {
    for setting in SpaceSetting::ALL {
        assert_eq!(serde_json::to_value(setting).unwrap(), setting.key());
        assert_eq!(SpaceSetting::named(setting.key()), Some(setting));
    }
    assert_eq!(SpaceSetting::named("defaultModelId"), None);
    // Each desk fetches link previews or not by its own choice.
    assert_eq!(SpaceSetting::named("linkPreviews"), None);
    // What the window is told a server may change is what a server signs.
    let servers: Vec<SpaceSetting> = [
        ServerSpaceSetting::Name,
        ServerSpaceSetting::PersonName,
        ServerSpaceSetting::Accent,
        ServerSpaceSetting::ChapterIdleHours,
    ]
    .into_iter()
    .map(|setting| serde_json::from_value(serde_json::to_value(setting).unwrap()).unwrap())
    .collect();
    let signed: Vec<SpaceSetting> = SpaceSetting::ALL
        .into_iter()
        .filter(|setting| setting.server_signs())
        .collect();
    assert_eq!(servers, signed);
}

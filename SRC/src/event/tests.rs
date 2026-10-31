// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The address strings a subscriber matches on.

use super::*;
use crate::test_fixtures::*;
use crate::wire::{parse_pdu, OcaMessage, PduType};

#[test]
fn a_response_is_not_read_as_a_command() {
    // This is the assertion the old suite could not make. A Command-shaped
    // reader takes a Response's statusCode and parameterCount and the first
    // two payload bytes as an object number -- here that would be
    // 0x00010009 -- and the four bytes after it as a method id, which would
    // be the ASCII of "APK.". Nothing about that fails; it just reports an
    // object that does not exist.
    let (_, pdu) = parse_pdu(RSP_MODEL_DESCRIPTION).unwrap();
    assert!(
        matches!(pdu.messages[0], OcaMessage::Response { .. }),
        "the PduType byte, not a fixed layout, chose the body parser"
    );
    let event = event_for(&pdu.messages[0]);
    assert_eq!(event.address, "Handle/7/Status/0");
    assert_ne!(
        event.address, "ONO/65545/Method/1095041070",
        "the Command-shaped misreading of this exact frame"
    );
}


#[test]
fn the_address_on_the_bus_is_built_from_the_object_and_the_method() {
    let (_, pdu) = parse_pdu(CMD_GET_MODEL_DESCRIPTION).unwrap();
    let event = event_for(&pdu.messages[0]);

    // This string is the crate's wire contract; a subscriber matches on it.
    assert_eq!(event.address, "ONO/1/Method/196614");
    assert_eq!(event.value["handle"], 7);
    assert_eq!(event.value["parameters_len"], 0);
}


#[test]
fn a_notification_reports_its_emitter_and_event_not_its_target_and_method() {
    let (rest, pdu) = parse_pdu(NOTIFICATION).expect("a notification frame parses");

    assert!(rest.is_empty());
    assert_eq!(pdu.pdu_type, PduType::Notification);
    match &pdu.messages[0] {
        OcaMessage::Notification {
            target_ono,
            method_id,
            context,
            emitter_ono,
            event_id,
            parameters,
            ..
        } => {
            assert_eq!(*target_ono, 100);
            assert_eq!(*method_id, 0x0005_0001);
            assert_eq!(*context, &[0xAA, 0xBB]);
            assert_eq!(*emitter_ono, 101, "the object that raised it");
            assert_eq!(*event_id, 0x0005_0001);
            assert!(parameters.is_empty());
        }
        _ => panic!("not a notification"),
    }

    // The address is the EMITTER, which is not the target: a subscriber
    // watching ONo 100 must not be handed ONo 101's event under 100.
    let event = event_for(&pdu.messages[0]);
    assert_eq!(event.address, "ONO/101/Event/327681");
}

/// THE BUS CONTRACT AS DATA (audit 2026-10-30, IMPROVEMENTS #2). Every captured
/// frame in `test_fixtures`, and the exact topic + payload list the bridge says
/// for it, in `SRC/vectors/bus_contract.json` — a file a consumer (bus ledger,
/// OS panels) can read without linking this crate. A change to an address or a
/// payload fails here until the vector is regenerated on purpose:
/// `APK_AES70_REGEN_VECTORS=1 cargo test -p apkaudio-aes70 bus_contract`.
#[test]
fn the_bus_contract_vector_is_what_the_bridge_says() {
    let frames: [(&str, &[u8]); 9] = [
        ("CMD_GET_MODEL_DESCRIPTION", CMD_GET_MODEL_DESCRIPTION),
        ("RSP_MODEL_DESCRIPTION", RSP_MODEL_DESCRIPTION),
        ("RSP_GET_ROLE", RSP_GET_ROLE),
        ("RSP_NOT_IMPLEMENTED", RSP_NOT_IMPLEMENTED),
        ("THREE_COMMANDS", THREE_COMMANDS),
        ("NOTIFICATION", NOTIFICATION),
        ("KEEPALIVE_SECONDS", KEEPALIVE_SECONDS),
        ("KEEPALIVE_MILLIS", KEEPALIVE_MILLIS),
        ("ADD_SUBSCRIPTION_ROOT", ADD_SUBSCRIPTION_ROOT),
    ];
    let prefix = crate::configured_topic();
    let cases: Vec<serde_json::Value> = frames
        .iter()
        .map(|(name, frame)| {
            let (rest, pdu) = parse_pdu(frame).expect("every fixture frame parses");
            assert!(rest.is_empty(), "{name}: one whole PDU");
            let says: Vec<serde_json::Value> = pdu
                .messages
                .iter()
                .map(|m| {
                    let e = event_for(m);
                    serde_json::json!({ "topic": format!("{prefix}/{}", e.address), "payload": e.value })
                })
                .collect();
            let hex: String = frame.iter().map(|b| format!("{b:02x}")).collect();
            serde_json::json!({ "name": name, "frame_hex": hex, "says": says })
        })
        .collect();
    let doc = serde_json::json!({
        "contract": "apkaudio-aes70 bus events",
        "payload_version": PAYLOAD_VERSION,
        "retain": false,
        "cases": cases,
    });
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/vectors/bus_contract.json");
    let text = serde_json::to_string_pretty(&doc).unwrap() + "\n";
    if std::env::var_os("APK_AES70_REGEN_VECTORS").is_some() {
        std::fs::create_dir_all(concat!(env!("CARGO_MANIFEST_DIR"), "/vectors")).unwrap();
        std::fs::write(path, &text).unwrap();
    }
    let kept = std::fs::read_to_string(path).expect("SRC/vectors/bus_contract.json is committed");
    assert_eq!(kept, text, "the bus contract changed: bump PAYLOAD_VERSION if a payload did, then regenerate");
    assert_eq!(doc["payload_version"], 1);
}

/// PLAN-796.01, the plugin half (handoff from W04/NODE.BareMetal): live events
/// go under `configured_topic()`, and that is exactly the contract's
/// `System/Protocols/<section>` for the section this crate's own config.ini
/// declares — the same place the runner publishes `<topic>/config`.
#[test]
fn live_events_go_under_the_contract_protocols_root_of_our_own_section() {
    let section = crate::config::CONFIG_INI
        .lines()
        .find_map(|l| l.trim().strip_prefix('[').and_then(|r| r.strip_suffix(']')))
        .expect("config.ini declares a section");
    assert_eq!(section, "aes70");
    assert_eq!(
        crate::configured_topic(),
        apkaudio_contracts::topics::protocols(section, &[]).unwrap()
    );
    let bin = include_str!("../bin/apk-aes70.rs");
    assert!(bin.contains("apkaudio_aes70::configured_topic()"), "the pump prefixes with configured_topic()");
    assert!(bin.contains("token: \"aes70\""), "the runner token is the config section");
}

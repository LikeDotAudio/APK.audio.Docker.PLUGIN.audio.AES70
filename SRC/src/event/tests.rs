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

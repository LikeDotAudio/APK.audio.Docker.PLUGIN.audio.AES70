// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The parser graded against captured frames — header, body and refusals.

use crate::test_fixtures::*;
use crate::self_test_sync_is_enforced;
use crate::wire::{parse_pdu, OcaMessage, PduType, SYNC_VAL};

#[test]
fn the_header_is_ten_bytes_with_a_sync_val_and_a_pdu_type() {
    let (rest, pdu) = parse_pdu(CMD_GET_MODEL_DESCRIPTION).expect("a real frame parses");

    assert!(rest.is_empty());
    assert_eq!(CMD_GET_MODEL_DESCRIPTION[0], SYNC_VAL, "byte 0 is the SyncVal");
    assert_eq!(pdu.version, 1, "the version is bytes 1..3, behind the sync byte");
    assert_eq!(pdu.pdu_type, PduType::CommandRrq, "byte 7 is the PduType");
    assert_eq!(pdu.message_count, 1, "the count is bytes 8..10, behind the type");
    assert_eq!(
        pdu.size as usize,
        CMD_GET_MODEL_DESCRIPTION.len() - 1,
        "PduSize excludes the sync byte and nothing else"
    );
}

#[test]
fn a_real_command_frame_round_trips_to_its_object_and_method() {
    let (_, pdu) = parse_pdu(CMD_GET_MODEL_DESCRIPTION).unwrap();
    match &pdu.messages[0] {
        OcaMessage::Command {
            handle,
            target_ono,
            method_id,
            parameter_count,
            parameters,
            response_required,
            ..
        } => {
            assert_eq!(*handle, 7);
            assert_eq!(*target_ono, 1, "OcaDeviceManager");
            assert_eq!(*method_id, 0x0003_0006, "GetModelDescription is {{3, 6}}");
            assert_eq!(*parameter_count, 0);
            assert!(parameters.is_empty());
            assert!(*response_required, "PduType 1 is CommandRrq");
        }
        _ => panic!("a CommandRrq frame did not parse as a command"),
    }
}

#[test]
fn a_real_response_frame_round_trips_to_its_handle_and_status() {
    let (rest, pdu) = parse_pdu(RSP_MODEL_DESCRIPTION).expect("a captured response parses");

    assert!(rest.is_empty());
    assert_eq!(pdu.pdu_type, PduType::Response);
    assert_eq!(pdu.message_count, 1);
    match &pdu.messages[0] {
        OcaMessage::Response {
            handle,
            status_code,
            parameter_count,
            parameters,
            ..
        } => {
            assert_eq!(*handle, 7, "it answers the command with handle 7");
            assert_eq!(*status_code, 0, "OCASTATUS_OK");
            assert_eq!(*parameter_count, 1);
            // Three OcaStrings: 2+9, 2+13, 2+5.
            assert_eq!(parameters.len(), 33);
            assert_eq!(&parameters[0..2], &[0x00, 0x09], "the first is 9 codepoints");
            assert_eq!(&parameters[2..11], b"APK.audio");
        }
        _ => panic!("a Response frame did not parse as a response"),
    }
}


#[test]
fn a_response_whose_size_is_its_header_alone_carries_no_parameters() {
    // `size == 10` is the branch that would underflow if it were
    // subtracted blind; a device saying NOT_IMPLEMENTED must not panic the
    // agent. This frame is the device actually doing it.
    let (_, pdu) = parse_pdu(RSP_NOT_IMPLEMENTED).unwrap();
    match &pdu.messages[0] {
        OcaMessage::Response {
            handle,
            status_code,
            parameters,
            ..
        } => {
            assert_eq!(*handle, 12);
            assert_eq!(*status_code, 2, "OCASTATUS_NOT_IMPLEMENTED");
            assert!(parameters.is_empty());
        }
        _ => panic!("not a response"),
    }
}

#[test]
fn a_short_response_keeps_its_own_payload() {
    let (_, pdu) = parse_pdu(RSP_GET_ROLE).unwrap();
    match &pdu.messages[0] {
        OcaMessage::Response {
            handle, parameters, ..
        } => {
            assert_eq!(*handle, 9);
            assert_eq!(parameters.len(), 6, "an OcaString of 4 codepoints");
            assert_eq!(&parameters[2..], b"Gain");
        }
        _ => panic!("not a response"),
    }
}


#[test]
fn several_messages_in_one_frame_stay_in_order_and_keep_their_own_parameters() {
    let (rest, pdu) = parse_pdu(THREE_COMMANDS).expect("a three-message frame parses");

    assert!(rest.is_empty());
    assert_eq!(pdu.message_count, 3);
    assert_eq!(pdu.messages.len(), 3);

    let widths: Vec<usize> = pdu
        .messages
        .iter()
        .map(|m| match m {
            OcaMessage::Command { parameters, .. } => parameters.len(),
            _ => panic!("not a command"),
        })
        .collect();
    assert_eq!(widths, vec![0, 1, 3]);

    let handles: Vec<u32> = pdu
        .messages
        .iter()
        .map(|m| match m {
            OcaMessage::Command { handle, .. } => *handle,
            _ => panic!("not a command"),
        })
        .collect();
    assert_eq!(handles, vec![1, 2, 3]);
}


#[test]
fn a_keepalive_carries_seconds_or_milliseconds_and_both_come_back_in_ms() {
    for (frame, expected) in [(KEEPALIVE_SECONDS, 5000u32), (KEEPALIVE_MILLIS, 1500)] {
        let (rest, pdu) = parse_pdu(frame).expect("a keepalive frame parses");
        assert!(rest.is_empty());
        assert_eq!(pdu.pdu_type, PduType::KeepAlive);
        match &pdu.messages[0] {
            OcaMessage::KeepAlive { heartbeat_ms } => assert_eq!(*heartbeat_ms, expected),
            _ => panic!("not a keepalive"),
        }
    }
}

#[test]
fn a_frame_with_a_wrong_sync_byte_is_refused() {
    // The frame is one this parser accepts, so the corrupted byte is the
    // only thing that can account for the refusal.
    assert_eq!(self_test_sync_is_enforced(CMD_GET_MODEL_DESCRIPTION), Ok(()));
    assert_eq!(self_test_sync_is_enforced(RSP_MODEL_DESCRIPTION), Ok(()));
}

#[test]
fn an_undefined_pdu_type_is_refused_rather_than_guessed() {
    let mut bad = CMD_GET_MODEL_DESCRIPTION.to_vec();
    bad[7] = 0x09; // AES70-3 defines 0..=4
    assert!(parse_pdu(&bad).is_err(), "PduType 9 was given a body layout");
}

#[test]
fn a_truncated_frame_is_an_error_and_not_a_short_read() {
    for cut in [1usize, 4, 7, 9, 15, RSP_MODEL_DESCRIPTION.len() - 1] {
        assert!(
            parse_pdu(&RSP_MODEL_DESCRIPTION[..cut]).is_err(),
            "{cut} bytes of a {}-byte frame parsed as if it were whole",
            RSP_MODEL_DESCRIPTION.len()
        );
    }
}

#[test]
fn a_count_larger_than_the_frame_fails_rather_than_returning_what_fitted() {
    // The header claims three messages and the body carries one. A parser
    // that returned the one it found would hand a partial reading upward
    // as though it were the whole PDU.
    let mut bad = CMD_GET_MODEL_DESCRIPTION.to_vec();
    bad[8] = 0x00;
    bad[9] = 0x03;
    assert!(parse_pdu(&bad).is_err());
}

#[test]
fn a_pdu_size_smaller_than_its_own_header_is_refused() {
    let mut bad = CMD_GET_MODEL_DESCRIPTION.to_vec();
    bad[3..7].copy_from_slice(&4u32.to_be_bytes()); // less than the 9 it must be
    assert!(parse_pdu(&bad).is_err());
}

#[test]
fn two_pdus_in_one_read_are_two_parses() {
    // A TCP read is not a frame. PduSize delimits one exactly, so the
    // second frame comes back as the remainder instead of being lost.
    let mut both = CMD_GET_MODEL_DESCRIPTION.to_vec();
    both.extend_from_slice(RSP_MODEL_DESCRIPTION);

    let (rest, first) = parse_pdu(&both).expect("the first frame parses");
    assert_eq!(first.pdu_type, PduType::CommandRrq);
    assert_eq!(rest.len(), RSP_MODEL_DESCRIPTION.len());

    let (rest, second) = parse_pdu(rest).expect("the second frame parses");
    assert_eq!(second.pdu_type, PduType::Response);
    assert!(rest.is_empty());
}

#[test]
fn an_empty_frame_is_an_error() {
    assert!(parse_pdu(&[]).is_err());
}

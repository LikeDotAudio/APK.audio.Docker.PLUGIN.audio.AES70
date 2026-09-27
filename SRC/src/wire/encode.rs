// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The one writer: `encode_command_rrq`.

use super::constants::{COMMAND_HEADER, HEADER_AFTER_SYNC, SYNC_VAL};

/// Build one CommandRrq PDU: the smallest thing that makes this crate's reader
/// checkable against a live device rather than only against a constant.
///
/// This is the ONLY thing in this crate that writes to the wire, and it exists
/// for `self_test`'s `Depth::Device` tier — a reader that can never ask a
/// question can never be graded against an answer, so the Device tier stayed
/// permanently unused. It is not a controller: it sends one command shape and
/// owns no session, no handle allocation and no retry. PLAN-662.01.
///
/// Its output is asserted byte-for-byte against a frame the vendored upstream
/// aes70py encoded, so the writer and the reader cannot drift into agreeing
/// with each other and disagreeing with AES70-3 — which is the exact failure
/// the hand-built fixture caused.
pub fn encode_command_rrq(
    handle: u32,
    target_ono: u32,
    method_id: u32,
    parameters: &[u8],
) -> Vec<u8> {
    let message_size = COMMAND_HEADER + parameters.len() as u32;
    let pdu_size = HEADER_AFTER_SYNC + message_size;

    let mut out = Vec::with_capacity(1 + pdu_size as usize);
    out.push(SYNC_VAL);
    out.extend_from_slice(&1u16.to_be_bytes()); // ProtocolVersion
    out.extend_from_slice(&pdu_size.to_be_bytes());
    out.push(1); // PduType: CommandRrq
    out.extend_from_slice(&1u16.to_be_bytes()); // MessageCount
    out.extend_from_slice(&message_size.to_be_bytes());
    out.extend_from_slice(&handle.to_be_bytes());
    out.extend_from_slice(&target_ono.to_be_bytes());
    out.extend_from_slice(&method_id.to_be_bytes());
    out.push(u8::from(!parameters.is_empty()));
    out.extend_from_slice(parameters);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fixtures::*;
    use crate::wire::{parse_pdu, OcaMessage, PduType};

    #[test]
    fn our_encoder_reproduces_the_upstream_frame_byte_for_byte() {
        // The strongest check available without hardware: a frame this crate
        // builds must equal one the vendored upstream aes70py built, field for
        // field, with neither having seen the other.
        let ours = encode_command_rrq(7, 1, 0x0003_0006, &[]);
        assert_eq!(
            ours, CMD_GET_MODEL_DESCRIPTION,
            "this crate's encoder and upstream aes70py disagree about the wire"
        );
    }

    #[test]
    fn what_this_crate_writes_it_can_read_back() {
        let frame = encode_command_rrq(0x1122_3344, 0x64, 0x0004_0001, &[0xAA, 0xBB]);
        let (rest, pdu) = parse_pdu(&frame).expect("our own frame parses");
        assert!(rest.is_empty());
        assert_eq!(pdu.pdu_type, PduType::CommandRrq);
        match &pdu.messages[0] {
            OcaMessage::Command {
                handle,
                target_ono,
                method_id,
                parameter_count,
                parameters,
                ..
            } => {
                assert_eq!(*handle, 0x1122_3344);
                assert_eq!(*target_ono, 0x64);
                assert_eq!(*method_id, 0x0004_0001);
                assert_eq!(*parameter_count, 1);
                assert_eq!(*parameters, &[0xAA, 0xBB]);
            }
            _ => panic!("not a command"),
        }
    }

}

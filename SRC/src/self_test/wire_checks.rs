// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The three value-asserting parse checks the self test runs.

use crate::{parse_pdu, OcaMessage};

/// Read one OCP.1 PDU for `crate::self_test` and say what came out of it.
///
/// It lives here rather than in `ocp1`, which is behind the `python` feature:
/// `self_test` is not, so a `self_test` that reached into `ocp1` made the
/// crate fail to compile in its own default configuration. That break was
/// invisible from the `Core` workspace, which turns the feature on and unifies
/// it across the graph, and is what `cargo test -p apkaudio-aes70` hit.
/// PLAN-662.01.
///
/// It asserts the VALUES and not merely that parsing returned. `parse_pdu`
/// already guarantees the message count matches, so checking that would be
/// checking the parser's own loop; what is worth checking is that the object
/// number and method this crate reads out of a real frame are the ones that
/// were on the wire.
pub(crate) fn parse_command(
    pdu: &[u8],
    expect_ono: u32,
    expect_method: u32,
) -> Result<(), String> {
    let (rest, parsed) = parse_pdu(pdu).map_err(|e| format!("{e:?}"))?;
    if !rest.is_empty() {
        return Err(format!("{} trailing bytes after one PDU", rest.len()));
    }
    if parsed.message_count != 1 {
        return Err(format!(
            "the header said {} messages, not 1",
            parsed.message_count
        ));
    }
    match parsed.messages.first() {
        Some(OcaMessage::Command {
            target_ono,
            method_id,
            ..
        }) => {
            if *target_ono != expect_ono {
                return Err(format!(
                    "the target object number came back as {target_ono:#x}, not {expect_ono:#x}"
                ));
            }
            if *method_id != expect_method {
                return Err(format!(
                    "the method id came back as {method_id:#x}, not {expect_method:#x}"
                ));
            }
            Ok(())
        }
        Some(_) => Err(format!(
            "the PDU carried a {} where a command was expected",
            parsed.pdu_type.as_str()
        )),
        None => Err("the PDU carried no messages".to_string()),
    }
}

/// The same, for a Response — which has a handle and a status and no object.
pub(crate) fn parse_response(
    pdu: &[u8],
    expect_handle: u32,
    expect_status: u8,
    expect_parameter_bytes: usize,
) -> Result<(), String> {
    let (rest, parsed) = parse_pdu(pdu).map_err(|e| format!("{e:?}"))?;
    if !rest.is_empty() {
        return Err(format!("{} trailing bytes after one PDU", rest.len()));
    }
    if parsed.message_count != 1 {
        return Err(format!(
            "the header said {} messages, not 1",
            parsed.message_count
        ));
    }
    match parsed.messages.first() {
        Some(OcaMessage::Response {
            handle,
            status_code,
            parameters,
            ..
        }) => {
            if *handle != expect_handle {
                return Err(format!(
                    "the handle came back as {handle}, not {expect_handle}"
                ));
            }
            if *status_code != expect_status {
                return Err(format!(
                    "the status came back as {status_code}, not {expect_status}"
                ));
            }
            if parameters.len() != expect_parameter_bytes {
                return Err(format!(
                    "the response carried {} parameter bytes, not {expect_parameter_bytes}",
                    parameters.len()
                ));
            }
            Ok(())
        }
        Some(_) => Err(format!(
            "the PDU carried a {} where a response was expected",
            parsed.pdu_type.as_str()
        )),
        None => Err("the PDU carried no messages".to_string()),
    }
}

/// A frame whose SyncVal is not `0x3B` is refused.
///
/// Handed a frame this parser otherwise accepts, so the corrupted byte is the
/// only thing that can account for the refusal. Without it, "rejected" would
/// be satisfied by a parser that simply ran off the end of the buffer — which
/// is what the eight-byte reader did, and why it looked like it was checking.
pub(crate) fn sync_is_enforced(good_pdu: &[u8]) -> Result<(), String> {
    if parse_pdu(good_pdu).is_err() {
        return Err("the reference frame does not parse, so this proves nothing".to_string());
    }
    let mut corrupted = good_pdu.to_vec();
    corrupted[0] = 0x00;
    if parse_pdu(&corrupted).is_ok() {
        return Err("a frame with no SyncVal in front of it was parsed anyway".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fixtures::*;

    #[test]
    fn the_self_test_helpers_agree_with_the_frames_they_are_given() {
        assert_eq!(
            parse_command(CMD_GET_MODEL_DESCRIPTION, 1, 0x0003_0006),
            Ok(())
        );
        assert_eq!(
            parse_response(RSP_MODEL_DESCRIPTION, 7, 0, 33),
            Ok(())
        );
        // And they say what is wrong rather than merely failing.
        assert!(parse_command(RSP_MODEL_DESCRIPTION, 1, 1)
            .unwrap_err()
            .contains("Response"));
    }

}

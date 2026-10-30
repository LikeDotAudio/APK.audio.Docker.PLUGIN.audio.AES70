// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The writers: `encode_command_rrq` for the self test, and the three PDUs the
//! bridge's session opens with — a KeepAlive and the two AddSubscription forms.

use std::time::Duration;

use super::constants::{
    ADD_SUBSCRIPTION, ADD_SUBSCRIPTION2, COMMAND_HEADER, DELIVERY_RELIABLE, HEADER_AFTER_SYNC,
    PROPERTY_CHANGED, SUBSCRIBER_METHOD, SUBSCRIBER_ONO, SUBSCRIPTION_MANAGER_ONO, SYNC_VAL,
};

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
    command_rrq(handle, target_ono, method_id, u8::from(!parameters.is_empty()), parameters)
}

/// One CommandRrq whose parameter COUNT is stated, not guessed from whether
/// any bytes follow: AddSubscription carries five parameters in one blob.
fn command_rrq(handle: u32, target_ono: u32, method_id: u32, count: u8, parameters: &[u8]) -> Vec<u8> {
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
    out.push(count);
    out.extend_from_slice(parameters);
    out
}

/// A KeepAlive PDU announcing `heartbeat`: whole seconds as a `u16`, anything
/// else as `u32` milliseconds — the two widths AES70-3 allows, chosen the way
/// upstream aes70py's `KeepAlive.encode_to` chooses them.
///
/// Sending one is what opens the conversation: AES70-3 has the device answer
/// with KeepAlives at the interval the controller set, so a live but quiet
/// device is heard from inside the idle timeout instead of being dropped by it.
pub fn encode_keepalive(heartbeat: Duration) -> Vec<u8> {
    let ms = heartbeat.as_millis().min(u32::MAX as u128) as u32;
    let body: Vec<u8> = if ms % 1000 == 0 && ms / 1000 <= u16::MAX as u32 {
        ((ms / 1000) as u16).to_be_bytes().to_vec()
    } else {
        ms.to_be_bytes().to_vec()
    };
    let pdu_size = HEADER_AFTER_SYNC + body.len() as u32;
    let mut out = Vec::with_capacity(1 + pdu_size as usize);
    out.push(SYNC_VAL);
    out.extend_from_slice(&1u16.to_be_bytes()); // ProtocolVersion
    out.extend_from_slice(&pdu_size.to_be_bytes());
    out.push(4); // PduType: KeepAlive
    out.extend_from_slice(&1u16.to_be_bytes()); // MessageCount
    out.extend_from_slice(&body);
    out
}

/// The OcaEvent `emitter_ono` / PropertyChanged {1,1}: every OcaRoot object
/// emits it, so it is the one event the bridge can ask of any object.
fn property_changed_of(emitter_ono: u32) -> Vec<u8> {
    let mut event = emitter_ono.to_be_bytes().to_vec();
    event.extend_from_slice(&PROPERTY_CHANGED.to_be_bytes());
    event
}

/// `OcaSubscriptionManager.AddSubscription2` (ONo 4, {3,8}, AES70-2018):
/// Event, NotificationDeliveryMode = Reliable, DestinationInformation = empty
/// blob (the notifications come back on this connection). Three parameters.
pub fn encode_add_subscription2(handle: u32, emitter_ono: u32) -> Vec<u8> {
    let mut params = property_changed_of(emitter_ono);
    params.push(DELIVERY_RELIABLE);
    params.extend_from_slice(&0u16.to_be_bytes());
    command_rrq(handle, SUBSCRIPTION_MANAGER_ONO, ADD_SUBSCRIPTION2, 3, &params)
}

/// `OcaSubscriptionManager.AddSubscription` (ONo 4, {3,1}), the AES70-2015
/// form a device that refuses `AddSubscription2` is asked instead: Event,
/// Subscriber (an OcaMethod echoed back in each notification), an empty
/// SubscriberContext, Reliable, an empty DestinationInformation. Five
/// parameters — upstream aes70py's own fallback, field for field.
pub fn encode_add_subscription(handle: u32, emitter_ono: u32) -> Vec<u8> {
    let mut params = property_changed_of(emitter_ono);
    params.extend_from_slice(&SUBSCRIBER_ONO.to_be_bytes());
    params.extend_from_slice(&SUBSCRIBER_METHOD.to_be_bytes());
    params.extend_from_slice(&0u16.to_be_bytes());
    params.push(DELIVERY_RELIABLE);
    params.extend_from_slice(&0u16.to_be_bytes());
    command_rrq(handle, SUBSCRIPTION_MANAGER_ONO, ADD_SUBSCRIPTION, 5, &params)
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
    fn the_session_opening_pdus_match_upstream_byte_for_byte() {
        assert_eq!(encode_keepalive(Duration::from_secs(5)), KEEPALIVE_SECONDS);
        assert_eq!(encode_keepalive(Duration::from_millis(1500)), KEEPALIVE_MILLIS);
        assert_eq!(encode_add_subscription2(9, 100), ADD_SUBSCRIPTION2_ROOT);
        assert_eq!(encode_add_subscription(10, 100), ADD_SUBSCRIPTION_ROOT);
        // And this crate's own reader takes them back as what they are.
        let (_, pdu) = parse_pdu(ADD_SUBSCRIPTION2_ROOT).expect("parses");
        match &pdu.messages[0] {
            OcaMessage::Command { target_ono, method_id, parameter_count, .. } => {
                assert_eq!((*target_ono, *method_id, *parameter_count), (4, 0x0003_0008, 3));
            }
            _ => panic!("not a command"),
        }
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

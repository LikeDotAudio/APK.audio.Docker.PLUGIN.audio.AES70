// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The bus contract: one `OcaMessage` becomes one `Aes70Event`.

use serde_json::{json, Value};

use crate::wire::OcaMessage;

/// The shape of every event payload, said in the payload as `"v"`.
///
/// Version 1 counts parameters (`parameters_len`) and decodes none. Decoding a
/// value is a payload change: bump this, bump the crate `version`, and
/// regenerate `SRC/vectors/bus_contract.json` — the fixture consumers (bus
/// ledger, OS panels) check their reading against.
pub const PAYLOAD_VERSION: u32 = 1;

#[derive(Debug, Clone)]
pub struct Aes70Event {
    pub address: String,
    pub value: Value,
}

/// One parsed OCA message as the single thing this crate puts on the bus.
///
/// A free function rather than a closure inside `start`, because the address
/// string IS this crate's wire contract -- `ONO/<target>/Method/<method>` is
/// what a subscriber matches on -- and a contract reachable only through a TCP
/// connection to a real device is a contract nothing can assert.
///
/// The Command form is unchanged. The other three are new because until
/// PLAN-662.01 no real frame reached this function at all, so there was no
/// address for a Response, a Notification or a KeepAlive to have regressed
/// from. `bridges.rs` prefixes each with `APK.audio/Protocol/AES70/`, which is
/// not the `APK.audio/System/Protocols/aes70/` family the rest of the bus
/// uses; PLAN-796.01 holds that discrepancy.
pub(crate) fn event_for(message: &OcaMessage<'_>) -> Aes70Event {
    match message {
        OcaMessage::Command {
            handle,
            target_ono,
            method_id,
            parameters,
            ..
        } => Aes70Event {
            address: format!("ONO/{}/Method/{}", target_ono, method_id),
            value: json!({
                "v": PAYLOAD_VERSION,
                "handle": handle,
                "parameters_len": parameters.len()
            }),
        },
        OcaMessage::Notification {
            emitter_ono,
            event_id,
            parameters,
            ..
        } => Aes70Event {
            address: format!("ONO/{}/Event/{}", emitter_ono, event_id),
            value: json!({
                "v": PAYLOAD_VERSION,
                "parameters_len": parameters.len()
            }),
        },
        OcaMessage::Response {
            handle,
            status_code,
            parameters,
            ..
        } => Aes70Event {
            address: format!("Handle/{}/Status/{}", handle, status_code),
            value: json!({
                "v": PAYLOAD_VERSION,
                "handle": handle,
                "status": status_code,
                "parameters_len": parameters.len()
            }),
        },
        OcaMessage::KeepAlive { heartbeat_ms } => Aes70Event {
            address: "KeepAlive".to_string(),
            value: json!({ "v": PAYLOAD_VERSION, "heartbeat_ms": heartbeat_ms }),
        },
    }
}

#[cfg(test)]
mod tests;

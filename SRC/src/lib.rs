// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! AES70 / OCA frame reading over OCP.1.
//!
//! Owns: the OCP.1 frame reader — the ten-byte header AES70-3 puts in front of
//! every PDU, the four message layouts the PduType byte selects between, the
//! bus address each one turns into, and the accumulation buffer that turns a
//! TCP byte stream into those frames. It writes four things and nothing else:
//! `encode_command_rrq`, the one question `self_test` asks a live device, and
//! the session's opening — `encode_keepalive` and `encode_add_subscription2`
//! (with `encode_add_subscription` as the AES70-2015 fallback) — without which
//! a device that speaks only after negotiation says nothing at all.
//!
//! A TCP READ IS NOT A FRAME, IN EITHER DIRECTION. One PDU may arrive as two
//! reads and two PDUs may arrive as one, so `Aes70Agent::start` owns no
//! framing: `Ocp1Reader` holds the bytes that are not yet whole and drains
//! every frame that is. And `frame_status` classifies before parsing, because
//! a short frame must be WAITED ON while a wrong one must be REFUSED, and
//! `parse_pdu` answers both with one `Err`. Treating short as wrong loses a
//! message; treating wrong as short hangs the connection for ever.
//!
//! THE HEADER IS TEN BYTES, AND TWO OF THEM ARE NOT AT THE END. SyncVal
//! `0x3B`, then ProtocolVersion `u16`, PduSize `u32`, PduType `u8`,
//! MessageCount `u16`. PduSize counts from the version field to the end of the
//! frame — it excludes the sync byte and nothing else — so a whole frame is
//! `1 + PduSize` bytes. Being off by one here presents as a controller that
//! hangs rather than one that errors, which is why it is spelled out.
//!
//! THE MESSAGE LAYOUT IS CHOSEN BY THE PduType, NOT FIXED. A Response carries
//! a handle, a status byte and a parameter count and has NO object number and
//! NO method; a Notification carries an emitter and an event where a Command
//! carries a target and a method; a KeepAlive is a bare heartbeat with no size
//! field at all. One Command-shaped reader applied to every type reads a
//! Response's status byte and the first two bytes of its payload as an object
//! number — so `PduType` gates the body parser rather than merely being
//! reported.
//!
//! EVERY FIXTURE IN `test_fixtures` IS CAPTURED OR THIRD-PARTY, NEVER HAND-BUILT.
//! Until PLAN-662.01 this parser read an eight-byte header and its tests built
//! frames to match it, so the suite was green against fixtures derived from
//! the parser's own misunderstanding — a codec bug shared by both ends cancels
//! out. The frames there come off the wire from `aes70_device.py`, or out of
//! the vendored upstream aes70py encoder pinned in
//! `PODS/POD.protocols/PROTOCOL.DEV.AES70/SRC/upstream.json`. Do not add a frame to that
//! file that was written by hand to match this parser.
//!
//! ONE lint is allowed crate-wide and it is not this crate's code:
//! `unsafe_op_in_unsafe_fn` fires inside pyo3's `#[pymethods]` expansion in
//! `ocp1`. The six-lint blanket this replaced also silenced
//! `dead_code`, `unused_imports`, `unused_mut`, `unused_variables` and
//! `non_snake_case` for the whole crate, which hid an unused import and four
//! elided lifetimes -- exactly what the compiler is best at reporting.
#![allow(unsafe_op_in_unsafe_fn)]

mod agent;
mod config;
mod event;
mod stream;
#[cfg(test)]
pub(crate) mod test_fixtures;
mod wire;

pub use agent::{Aes70Agent, Session, SessionEnd};
pub use config::{
    configured_idle_timeout, configured_keepalive, configured_subscriptions, configured_target,
    configured_topic, target,
};
pub use event::{Aes70Event, PAYLOAD_VERSION};
pub use stream::{frame_status, FrameStatus, Ocp1Reader, ReaderFault};
pub use wire::{
    encode_add_subscription, encode_add_subscription2, encode_command_rrq, encode_keepalive, parse_pdu,
    OcaMessage, OcaPdu, PduType,
};

// `self_test.rs` reads the same baked-in ini the agent does.
pub(crate) use config::CONFIG_INI;

#[cfg(feature = "python")]
pub mod ocp1;

/// This crate's own self test — what it can prove about itself with nothing
/// plugged in. Reached from the bus through `outgoing/selftest_run`; see
/// `apkaudio_contracts::self_test` for the two inputs and the withdrawal the
/// first of them performs. PLAN-459.01.
pub mod self_test;

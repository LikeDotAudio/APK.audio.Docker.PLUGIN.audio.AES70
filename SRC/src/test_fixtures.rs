// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! ⚠️ EVERY FRAME BELOW IS CAPTURED OR THIRD-PARTY. NONE IS HAND-BUILT.
//!
//! The tests this replaced built their own frames with a `pdu()` helper
//! that wrote the same eight-byte header the parser read, so the suite
//! graded the parser against its own misunderstanding and was green for
//! the crate's whole life. That is the defect PLAN-662.01 names, and a
//! fixture written here by hand would recreate it exactly.
//!
//! Provenance, so the next session can regenerate rather than trust:
//!
//! * `CMD_*` and `THREE_COMMANDS` were encoded by the vendored upstream
//!   aes70py at commit `b01eee8` (`upstream.json`), whose `encode_message`
//!   writes the sync byte, the version, the size, the PduType and the
//!   count. Nothing here chose a header byte.
//! * `RSP_*` came off a TCP socket on 127.0.0.1:50014 from
//!   `PODS/POD.protocols/PROTOCOL.DEV.AES70/SRC/aes70_device.py`, which writes the
//!   OCP.1 field widths out of AES70-3 and refuses to import aes70py — so
//!   the requests and the responses agree without sharing a codec.
//! * `NOTIFICATION` was laid out field by field from upstream's own
//!   `Notification.decode_from` and then read back by upstream's
//!   `decode_message`; upstream's Notification ENCODER is broken (it reads
//!   `event.emitter_o_no` where its own type defines `EmitterONo`), which
//!   is why that one frame is constructed rather than encoded.
//! * `KEEPALIVE_*` were encoded by upstream's `KeepAlive.encode_to`.
//! * `ADD_SUBSCRIPTION*_ROOT` were encoded by upstream's
//!   `OcaSubscriptionManager.AddSubscription2` / `.AddSubscription` with
//!   a capturing stand-in for the device, then `encode_message`.
//!
//! **AND NOTHING SELECTS THIS CRATE WHEN THAT DEVICE FILE CHANGES.** The
//! three `RSP_*` arrays are a recording of `aes70_device.py`'s output, so
//! an edit to a field width there — the thing AES70-3 pins and the thing
//! these bytes encode — leaves the fixture answering, its own self-test
//! passing, and these three arrays a record of a device that no longer
//! exists. The lane that would have caught it was `check.sh comprotocols`
//! and `check.sh` was deleted on 2026-09-10, so the coupling is held by
//! prose on both sides: that file's docstring carries the other half and
//! names these three constants. Re-capture rather than hand-edit — a frame
//! edited to agree with this parser is the shared-codec bug it was captured
//! to avoid. PLAN-904.01.
//!
//! No AES70 hardware answered any of this. DONE-PLAN-578.01 established
//! that nothing on this bench speaks OCP.1, and the device above is the
//! fixture it built. These frames are a spec-conformant bench, not a
//! conformance certificate against a shipping product.

/// CommandRrq, GetModelDescription on OcaDeviceManager (ONo 1),
/// methodID {3, 6}, handle 7, no parameters. 27 bytes.
pub(crate) const CMD_GET_MODEL_DESCRIPTION: &[u8] = &[
    0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x1a, 0x01, 0x00, 0x01, 0x00, 0x00,
    0x00, 0x11, 0x00, 0x00, 0x00, 0x07, 0x00, 0x00, 0x00, 0x01, 0x00, 0x03,
    0x00, 0x06, 0x00,
];

/// The device's answer to it: handle 7, status OK, one parameter holding
/// three OcaStrings — "APK.audio", "Bench Fixture", "1.0.0". 53 bytes.
pub(crate) const RSP_MODEL_DESCRIPTION: &[u8] = &[
    0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x34, 0x03, 0x00, 0x01, 0x00, 0x00,
    0x00, 0x2b, 0x00, 0x00, 0x00, 0x07, 0x00, 0x01, 0x00, 0x09, 0x41, 0x50,
    0x4b, 0x2e, 0x61, 0x75, 0x64, 0x69, 0x6f, 0x00, 0x0d, 0x42, 0x65, 0x6e,
    0x63, 0x68, 0x20, 0x46, 0x69, 0x78, 0x74, 0x75, 0x72, 0x65, 0x00, 0x05,
    0x31, 0x2e, 0x30, 0x2e, 0x30,
];

/// GetRole on block member ONo 101: handle 9, status OK, one OcaString
/// "Gain". 26 bytes — the shortest response that still carries a payload.
pub(crate) const RSP_GET_ROLE: &[u8] = &[
    0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x19, 0x03, 0x00, 0x01, 0x00, 0x00,
    0x00, 0x10, 0x00, 0x00, 0x00, 0x09, 0x00, 0x01, 0x00, 0x04, 0x47, 0x61,
    0x69, 0x6e,
];

/// The device refusing a method it does not implement: handle 12, status 2
/// (OCASTATUS_NOT_IMPLEMENTED), no parameters. 20 bytes, and the case
/// where `size` equals the response header exactly.
pub(crate) const RSP_NOT_IMPLEMENTED: &[u8] = &[
    0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x13, 0x03, 0x00, 0x01, 0x00, 0x00,
    0x00, 0x0a, 0x00, 0x00, 0x00, 0x0c, 0x02, 0x00,
];

/// Three CommandRrqs in one PDU, encoded by upstream in a single call.
/// Handles 1/2/3, ONos 10/20/30, 0/1/3 parameter bytes. 65 bytes.
pub(crate) const THREE_COMMANDS: &[u8] = &[
    0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x40, 0x01, 0x00, 0x03, 0x00, 0x00,
    0x00, 0x11, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x0a, 0x00, 0x01,
    0x00, 0x05, 0x00, 0x00, 0x00, 0x00, 0x12, 0x00, 0x00, 0x00, 0x02, 0x00,
    0x00, 0x00, 0x14, 0x00, 0x03, 0x00, 0x04, 0x01, 0xaa, 0x00, 0x00, 0x00,
    0x14, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x1e, 0x00, 0x04, 0x00,
    0x01, 0x01, 0xbb, 0xcc, 0xdd,
];

/// Notification on ONo 100, method {5,1}, emitter ONo 101, event {5,1},
/// two context bytes. 35 bytes.
pub(crate) const NOTIFICATION: &[u8] = &[
    0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x22, 0x02, 0x00, 0x01, 0x00, 0x00,
    0x00, 0x19, 0x00, 0x00, 0x00, 0x64, 0x00, 0x05, 0x00, 0x01, 0x00, 0x00,
    0x02, 0xaa, 0xbb, 0x00, 0x00, 0x00, 0x65, 0x00, 0x05, 0x00, 0x01,
];

/// KeepAlive carrying whole seconds: 5 s as a `u16`. 12 bytes.
pub(crate) const KEEPALIVE_SECONDS: &[u8] = &[
    0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x0b, 0x04, 0x00, 0x01, 0x00, 0x05,
];

/// KeepAlive carrying milliseconds: 1500 ms as a `u32`, because it is not
/// a whole second. 14 bytes — the same PduType with a different body width.
pub(crate) const KEEPALIVE_MILLIS: &[u8] = &[
    0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x0d, 0x04, 0x00, 0x01, 0x00, 0x00,
    0x05, 0xdc,
];

/// CommandRrq AddSubscription2 on OcaSubscriptionManager (ONo 4, {3,8}),
/// handle 9: PropertyChanged {1,1} of ONo 100, Reliable, empty destination.
/// Encoded by upstream aes70py's `OcaSubscriptionManager.AddSubscription2`
/// through `encode_message`. 38 bytes.
pub(crate) const ADD_SUBSCRIPTION2_ROOT: &[u8] = &[
    0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x25, 0x01, 0x00, 0x01, 0x00, 0x00,
    0x00, 0x1c, 0x00, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x04, 0x00, 0x03,
    0x00, 0x08, 0x03, 0x00, 0x00, 0x00, 0x64, 0x00, 0x01, 0x00, 0x01, 0x01,
    0x00, 0x00,
];

/// CommandRrq AddSubscription (ONo 4, {3,1}), handle 10: the same event,
/// subscriber {ONo 1055, {1,1}}, empty context, Reliable, empty destination.
/// Encoded by upstream's `OcaSubscriptionManager.AddSubscription`. 48 bytes.
pub(crate) const ADD_SUBSCRIPTION_ROOT: &[u8] = &[
    0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x2f, 0x01, 0x00, 0x01, 0x00, 0x00,
    0x00, 0x26, 0x00, 0x00, 0x00, 0x0a, 0x00, 0x00, 0x00, 0x04, 0x00, 0x03,
    0x00, 0x01, 0x05, 0x00, 0x00, 0x00, 0x64, 0x00, 0x01, 0x00, 0x01, 0x00,
    0x00, 0x04, 0x1f, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00,
];

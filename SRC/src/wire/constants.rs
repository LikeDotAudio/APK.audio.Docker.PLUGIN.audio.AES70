// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The AES70-3 byte widths, stated once.

/// The byte AES70-3 puts in front of every OCP.1 PDU.
///
/// A reader that does not check it cannot tell a frame boundary from the
/// middle of a payload, and will happily parse a resynchronisation attempt as
/// a version number.
pub(crate) const SYNC_VAL: u8 = 0x3B;

/// The nine header bytes that follow the sync byte: version(2) size(4)
/// type(1) count(2). PduSize counts from the first of them, so the message
/// body is `PduSize - 9` bytes long.
pub(crate) const HEADER_AFTER_SYNC: u32 = 9;

/// Command and CommandRrq: size(4) handle(4) targetONo(4) methodID(4)
/// parameterCount(1).
pub(crate) const COMMAND_HEADER: u32 = 17;

/// Response: size(4) handle(4) statusCode(1) parameterCount(1).
pub(crate) const RESPONSE_HEADER: u32 = 10;

/// Notification: size(4) targetONo(4) methodID(4) parameterCount(1)
/// contextLength(2) emitterONo(4) eventID(4). The context bytes themselves sit
/// between the length and the emitter and are counted on top of this.
pub(crate) const NOTIFICATION_HEADER: u32 = 23;

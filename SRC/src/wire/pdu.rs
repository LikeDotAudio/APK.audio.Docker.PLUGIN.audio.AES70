// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The OCP.1 message shapes: `PduType`, `OcaPdu`, `OcaMessage`.

/// The PduType byte, and the message layout it selects.
///
/// The numbering is AES70-3's and is also the order of upstream aes70py's
/// `PDU_TYPES` list, which is how it was checked rather than remembered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PduType {
    Command,
    CommandRrq,
    Notification,
    Response,
    KeepAlive,
}

impl PduType {
    /// The byte off the wire, or `None` for a value AES70-3 does not define.
    ///
    /// An undefined type is refused rather than defaulted: the body layout
    /// depends on this byte, so guessing it would read the wrong fields out of
    /// a frame and report success.
    pub(crate) fn from_wire(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::Command),
            1 => Some(Self::CommandRrq),
            2 => Some(Self::Notification),
            3 => Some(Self::Response),
            4 => Some(Self::KeepAlive),
            _ => None,
        }
    }

    /// The name this type is reported under.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Command => "Command",
            Self::CommandRrq => "CommandRrq",
            Self::Notification => "Notification",
            Self::Response => "Response",
            Self::KeepAlive => "KeepAlive",
        }
    }
}

/// One OCP.1 PDU: the header, and the messages the count promised.
///
/// `version` and `size` are held rather than read, for the same reason the
/// parser consumes them: they delimit the frame, and holding them is what lets
/// a malformed one be reported rather than silently truncated.
#[allow(dead_code)]
pub struct OcaPdu<'a> {
    pub version: u16,
    pub size: u32,
    pub pdu_type: PduType,
    pub message_count: u16,
    pub messages: Vec<OcaMessage<'a>>,
}

/// One message inside a PDU, in the shape its PduType actually has.
///
/// This is an enum and not a struct with optional fields because the four
/// layouts do not overlap: a Response has no object number to leave empty, and
/// a struct with a zeroed one reads as an object that exists.
#[allow(dead_code)]
pub enum OcaMessage<'a> {
    /// Command (PduType 0) and CommandRrq (PduType 1). The two are identical
    /// on the wire; `response_required` records which byte arrived, because
    /// that is the only thing that distinguishes them.
    Command {
        size: u32,
        handle: u32,
        target_ono: u32,
        /// `defLevel << 16 | methodIndex`, the two `u16`s AES70 writes as an
        /// OcaMethodID, kept as one number so the bus address is one segment.
        method_id: u32,
        parameter_count: u8,
        parameters: &'a [u8],
        response_required: bool,
    },
    /// Notification (PduType 2).
    Notification {
        size: u32,
        target_ono: u32,
        method_id: u32,
        parameter_count: u8,
        context: &'a [u8],
        emitter_ono: u32,
        /// `defLevel << 16 | eventIndex`, an OcaEventID.
        event_id: u32,
        parameters: &'a [u8],
    },
    /// Response (PduType 3). No object number and no method — a response is
    /// tied to its command by the handle alone.
    Response {
        size: u32,
        handle: u32,
        status_code: u8,
        parameter_count: u8,
        parameters: &'a [u8],
    },
    /// KeepAlive (PduType 4). The only body with no size field: AES70-3 sends
    /// two bytes for whole seconds and four for milliseconds, and the PduSize
    /// is what says which.
    KeepAlive { heartbeat_ms: u32 },
}

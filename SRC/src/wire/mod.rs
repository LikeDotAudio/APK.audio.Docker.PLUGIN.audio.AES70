// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The OCP.1 wire: its widths, its types, its reader and its one writer.

mod constants;
mod encode;
mod parse;
mod pdu;

pub(crate) use constants::{HEADER_AFTER_SYNC, SYNC_VAL};
pub use encode::encode_command_rrq;
pub use parse::parse_pdu;
pub use pdu::{OcaMessage, OcaPdu, PduType};

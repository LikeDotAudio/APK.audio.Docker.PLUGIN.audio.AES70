// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! "Short or wrong": classify the front of a buffer before parsing it.

use crate::wire::{PduType, HEADER_AFTER_SYNC, SYNC_VAL};

/// The ten header bytes: SyncVal(1) version(2) size(4) type(1) count(2).
///
/// A frame cannot be classified at all until this many bytes have arrived,
/// because the PduSize that says how long it is lives inside them.
pub(crate) const FRAME_HEADER: usize = 1 + HEADER_AFTER_SYNC as usize;

/// The most one connection may hold without completing a frame.
///
/// PduSize is a `u32`, so a peer may legally announce a four-gigabyte frame
/// and then send nothing; without a cap the accumulation buffer below is a
/// remote memory exhaustion with no packet malformed anywhere in it. One
/// mebibyte is orders of magnitude above any OCA control frame — the largest
/// fixture in this file is 65 bytes — and above the 64 KiB socket read buffer,
/// so a real device never approaches it.
pub(crate) const MAX_BUFFERED_BYTES: usize = 1 << 20;

/// How much of a frame sits at the front of a buffer.
///
/// The distinction is the whole point: `parse_pdu` answers `Err` for a frame
/// that is merely SHORT and for a frame that is WRONG, and the two need
/// opposite responses. Waiting on a malformed frame hangs the connection for
/// ever; discarding a short one loses the message. A single `Err` cannot tell
/// a caller which of the two it is holding, so this classifies before parsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameStatus {
    /// Fewer bytes than the frame needs. Keep them and read again.
    Incomplete,
    /// A whole frame occupies this many bytes from the front of the buffer.
    Complete(usize),
    /// These bytes can never become a frame, and why not.
    Malformed(&'static str),
}

/// Classify the front of `input` without parsing a body.
///
/// It reads the fixed header only, so it is cheap enough to run on every
/// arriving byte, and it refuses on the three things more bytes can never fix:
/// a SyncVal that is not `0x3B`, a PduType AES70-3 does not define, and a
/// PduSize smaller than the header it counts. That last one is not a short
/// read — it is a corrupt length, and waiting for it to complete waits for a
/// frame that was already whole.
pub fn frame_status(input: &[u8]) -> FrameStatus {
    match input.first() {
        None => return FrameStatus::Incomplete,
        Some(&byte) if byte != SYNC_VAL => {
            return FrameStatus::Malformed("SyncVal is not 0x3B")
        }
        Some(_) => {}
    }
    if input.len() < FRAME_HEADER {
        return FrameStatus::Incomplete;
    }
    if PduType::from_wire(input[7]).is_none() {
        return FrameStatus::Malformed("PduType is not one AES70-3 defines");
    }

    let size = u32::from_be_bytes([input[3], input[4], input[5], input[6]]);
    if size < HEADER_AFTER_SYNC {
        return FrameStatus::Malformed("PduSize is smaller than its own header");
    }

    // `1 + PduSize` in `u64`: a `u32` size plus the sync byte overflows a
    // 32-bit `usize`, and an overflowed total would report a frame that has
    // barely started as one that is complete.
    let total = 1 + size as u64;
    if (input.len() as u64) < total {
        FrameStatus::Incomplete
    } else {
        FrameStatus::Complete(total as usize)
    }
}

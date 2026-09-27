// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The accumulation buffer between a TCP socket and `parse_pdu`.

use super::frame_status::{frame_status, FrameStatus, MAX_BUFFERED_BYTES};
use crate::event::event_for;
use crate::wire::parse_pdu;
use crate::Aes70Event;

/// Why a connection's byte stream stopped being readable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReaderFault {
    /// The bytes at the cursor can never become a frame. Resynchronising
    /// would mean hunting for the next `0x3B`, and `0x3B` is a legal payload
    /// byte, so the caller drops the connection rather than guessing where the
    /// next frame starts.
    Malformed(&'static str),
    /// The peer holds this many buffered bytes and has not completed a frame.
    Stalled(usize),
}

/// The accumulation buffer between a TCP socket and `parse_pdu`.
///
/// A TCP read is not a frame, in either direction: one PDU may arrive as two
/// reads and two PDUs may arrive as one read. This holds the bytes that are
/// not yet a whole frame and drains every frame that has been completed, so
/// how many reads a device's answer took stops being observable above it.
///
/// It yields `Aes70Event`s rather than `OcaMessage`s deliberately: a message
/// borrows the buffer it was parsed out of, and that borrow cannot outlive the
/// compaction that has to follow the parse.
#[derive(Default)]
pub struct Ocp1Reader {
    buffer: Vec<u8>,
}

impl Ocp1Reader {
    pub fn new() -> Self {
        Self::default()
    }

    /// Bytes held back because they are not yet a whole frame.
    pub fn buffered(&self) -> usize {
        self.buffer.len()
    }

    /// Append `chunk`, then drain every whole PDU in front of the cursor.
    ///
    /// Events reach `out` in wire order, and they reach it even when the call
    /// ends in `Err`: a malformed frame does not unmake the frames that were
    /// read correctly ahead of it in the same buffer.
    pub fn push(&mut self, chunk: &[u8], out: &mut Vec<Aes70Event>) -> Result<(), ReaderFault> {
        self.buffer.extend_from_slice(chunk);

        let mut consumed = 0usize;
        let mut fault = None;

        while consumed < self.buffer.len() {
            let rest = &self.buffer[consumed..];
            match frame_status(rest) {
                FrameStatus::Incomplete => break,
                FrameStatus::Malformed(why) => {
                    fault = Some(ReaderFault::Malformed(why));
                    break;
                }
                FrameStatus::Complete(len) => match parse_pdu(&rest[..len]) {
                    Ok((_, pdu)) => {
                        for message in &pdu.messages {
                            out.push(event_for(message));
                        }
                        consumed += len;
                    }
                    // The header was well formed and the body was not — a
                    // message count that disagrees with the message sizes.
                    // The frame is entire, so this is malformed and can never
                    // be completed by waiting for more bytes.
                    Err(_) => {
                        fault =
                            Some(ReaderFault::Malformed("the body disagrees with the header"));
                        break;
                    }
                },
            }
        }

        self.buffer.drain(..consumed);

        if let Some(fault) = fault {
            return Err(fault);
        }
        if self.buffer.len() > MAX_BUFFERED_BYTES {
            return Err(ReaderFault::Stalled(self.buffer.len()));
        }
        Ok(())
    }
}

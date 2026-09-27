// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! TCP framing: a byte stream in, whole OCP.1 frames out.

mod frame_status;
mod reader;

#[cfg(test)]
mod tests;

pub use frame_status::{frame_status, FrameStatus};
pub use reader::{Ocp1Reader, ReaderFault};

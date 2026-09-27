// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! One connection: read OCP.1 until it ends, and say why it did.

use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;
use tokio::sync::mpsc;

use super::Aes70Agent;
use crate::{Aes70Event, Ocp1Reader, ReaderFault};

/// Why one AES70 session ended.
///
/// EVERY VARIANT IS A REASON TO RECONNECT, never a reason to stop — that is the
/// whole point of naming them. They differ in what they say about the peer, and
/// therefore in how hard the supervisor above them backs off. `start` used to
/// receive all three as `Ok(())`, so it could not have paced them differently
/// even had it tried. PLAN-836.01.
#[derive(Debug)]
pub enum SessionEnd {
    /// `read` returned 0: the remote closed cleanly. Ordinary — a device
    /// rebooting does exactly this.
    RemoteClosed,
    /// The peer is not speaking OCP.1, or has stalled without ever completing a
    /// frame. Not transient the way a closed socket is: the same peer will very
    /// likely do it again, so this never resets the backoff.
    Reader(ReaderFault),
    /// A transport error on the read.
    Transport(std::io::Error),
    /// The peer accepted the connection and then said nothing for
    /// `idle_timeout`. NOT a `Transport`: the socket is fine, which is the
    /// whole finding — a silent peer and an errored one need different
    /// sentences in the log, and `start` paces the variants apart on purpose.
    Idle(Duration),
    /// The event channel has no receiver left. Nothing is wrong with the peer;
    /// there is simply nobody to publish for, and this is the one ending that
    /// stops the supervisor rather than pacing it.
    ReceiverGone,
}

/// One connection's worth of reading: why it ended, and what it proved first.
#[derive(Debug)]
pub struct Session {
    pub end: SessionEnd,
    /// Events actually put on the channel. Zero is what separates a device that
    /// rebooted mid-conversation from a socket that accepts and hangs up, and
    /// only a non-zero count resets the reconnect curve.
    pub delivered: usize,
}

impl Aes70Agent {
    /// Connect once, read OCP.1 until the connection ends, and say why it did.
    ///
    /// The socket read is a byte source and nothing more: framing belongs to
    /// `Ocp1Reader`, which holds a partial frame across reads and drains every
    /// whole one out of a read that carried several. This loop used to hand
    /// one read straight to `parse_pdu`, which lost a split PDU and discarded
    /// every PDU after the first in a coalesced read. PLAN-798.01.
    ///
    /// IT REPORTS NOTHING IT CAN RETURN. Three different endings used to be an
    /// `eprintln!` and a shared `Ok(())`, which is why the caller could not
    /// pace them apart; the reason is a value now and `start` above is the only
    /// thing that prints it, because `start` is the only thing holding a
    /// throttle. `Err` is reserved for the connect itself failing. PLAN-836.01.
    pub async fn session(&self, tx: &mpsc::Sender<Aes70Event>) -> std::io::Result<Session> {
        let addr = format!("{}:{}", self.target_ip, self.target_port);
        let mut stream = TcpStream::connect(&addr).await?;
        println!("🔊 [AES70 AGENT] Connected to {}", addr);

        let mut buf = vec![0u8; 65535];
        let mut reader = Ocp1Reader::new();
        let mut events = Vec::new();
        let mut delivered = 0usize;
        loop {
            // THE DEADLINE IS ON THE READ, not on the session: a device that
            // speaks once a second is not idle after an hour of it, and a
            // whole-session limit would drop exactly the peers that are
            // working. Each read starts the clock again. See
            // `configured_idle_timeout` for why silence needs a clock at all.
            let read = match tokio::time::timeout(self.idle_timeout, stream.read(&mut buf)).await {
                Ok(result) => result,
                Err(_elapsed) => {
                    return Ok(Session { end: SessionEnd::Idle(self.idle_timeout), delivered })
                }
            };
            match read {
                Ok(0) => return Ok(Session { end: SessionEnd::RemoteClosed, delivered }),
                Ok(size) => {
                    // The events parsed before a fault are delivered whatever
                    // the outcome: a bad frame does not unmake the good ones
                    // that arrived in front of it in the same read.
                    let outcome = reader.push(&buf[..size], &mut events);
                    for event in events.drain(..) {
                        if tx.send(event).await.is_err() {
                            return Ok(Session { end: SessionEnd::ReceiverGone, delivered });
                        }
                        delivered += 1;
                    }
                    if let Err(fault) = outcome {
                        return Ok(Session { end: SessionEnd::Reader(fault), delivered });
                    }
                }
                Err(e) => return Ok(Session { end: SessionEnd::Transport(e), delivered }),
            }
        }
    }
}

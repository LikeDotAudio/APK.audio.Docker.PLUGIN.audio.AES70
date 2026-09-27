// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! AES70 / OCA frame reading over OCP.1.
//!
//! Owns: the OCP.1 frame reader — the ten-byte header AES70-3 puts in front of
//! every PDU, the four message layouts the PduType byte selects between, the
//! bus address each one turns into, and the accumulation buffer that turns a
//! TCP byte stream into those frames. It is a reader with one exception:
//! `encode_command_rrq` builds the single command shape that lets `self_test`
//! ask a live device a question, and this crate writes nothing else.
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
//! EVERY FIXTURE IN `mod tests` IS CAPTURED OR THIRD-PARTY, NEVER HAND-BUILT.
//! Until PLAN-662.01 this parser read an eight-byte header and its tests built
//! frames to match it, so the suite was green against fixtures derived from
//! the parser's own misunderstanding — a codec bug shared by both ends cancels
//! out. The frames below come off the wire from `aes70_device.py`, or out of
//! the vendored upstream aes70py encoder pinned in
//! `APK:PODS/PROTOCOL:DEV:AES70/SRC/upstream.json`. Do not add a frame to this
//! file that was written by hand to match this parser.
//!
//! ONE lint is allowed crate-wide and it is not this crate's code:
//! `unsafe_op_in_unsafe_fn` fires inside pyo3's `#[pymethods]` expansion in
//! `ocp1`. The six-lint blanket this replaced also silenced
//! `dead_code`, `unused_imports`, `unused_mut`, `unused_variables` and
//! `non_snake_case` for the whole crate, which hid an unused import and four
//! elided lifetimes -- exactly what the compiler is best at reporting.
#![allow(unsafe_op_in_unsafe_fn)]

#[cfg(test)]
pub(crate) mod test_fixtures;
mod wire;

pub use wire::{encode_command_rrq, parse_pdu, OcaMessage, OcaPdu, PduType};

use serde_json::{json, Value};
use tokio::io::AsyncReadExt;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use wire::{HEADER_AFTER_SYNC, SYNC_VAL};

#[derive(Debug, Clone)]
pub struct Aes70Event {
    pub address: String,
    pub value: Value,
}

/// This crate's `config.ini`, baked in at compile time.
///
/// Read out of the binary rather than off disk because the orchestrator starts
/// these agents in-process from `/app`, and a target that depended on the
/// working directory would let the running agent and the `Depth::Device` self
/// test that grades it be aimed at two different addresses. `self_test` reads
/// this same constant, and `configured_target` below is the only parse of it.
const CONFIG_INI: &str = include_str!("../config.ini");

/// The `host` and `port` this agent is pointed at, out of its own `config.ini`.
///
/// THE ONE DECLARATION OF THE ADDRESS. `bridges.rs` in the orchestrator carried
/// `"127.0.0.1"` and `50014` as literals at its call site, so the agent that
/// actually runs and the Device self test that certifies it were two statements
/// of one fact — and only one of them could be edited without a recompile of the
/// orchestrator. PLAN-836.01.
pub fn configured_target() -> Result<(String, u16), String> {
    let mut host = None;
    let mut port = None;
    for line in CONFIG_INI.lines() {
        // `key = value`, with a comment line never reaching the split because
        // `#` is not one of the two keys.
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "host" => host = Some(value.trim().to_string()),
            "port" => port = value.trim().parse::<u16>().ok(),
            _ => {}
        }
    }
    match (host, port) {
        (Some(h), Some(p)) => Ok((h, p)),
        _ => Err("config.ini does not declare both host and port".to_string()),
    }
}

/// The topic prefix every event from this agent is published under, out of its
/// own `config.ini`.
///
/// THE SAME DEFECT AS THE ADDRESS, ONE FIELD OVER, AND FOUND LATER BECAUSE
/// NOTHING HAD EVER PUBLISHED. `bridges.rs` built the prefix inline as
/// `"APK.audio/Protocol/AES70/"` while this file declares
/// `APK.audio/System/Protocols/aes70` — two topic families naming one agent,
/// neither knowing about the other. The orchestrator publishes THIS string
/// retained as the agent's address (`mqtt.rs`, `module_topic`), the MIDI bridge
/// in that same file publishes under `System/Protocols/`, and the live AES70
/// data went somewhere no subscriber and no contract declared. It did not
/// matter until PLAN-662.01 taught the OCP.1 parser to read a conformant frame;
/// from then on four address shapes landed there. PLAN-796.01, and PLAN-836.01
/// is the same story about `host` and `port`.
///
/// The fallback matches `module_topic`'s, deliberately: that function supplies
/// `APK.audio/System/Protocols/{token}` for a section with no `topic` key, and
/// a second answer here would put the retained config and the live data back on
/// two addresses the moment the key is deleted.
pub fn configured_topic() -> String {
    for line in CONFIG_INI.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() == "topic" {
            let topic = value.trim().trim_end_matches('/');
            if !topic.is_empty() {
                return topic.to_string();
            }
        }
    }
    "APK.audio/System/Protocols/aes70".to_string()
}

/// How long a connected peer may say NOTHING before the session is given up on.
///
/// A LIVE SOCKET THAT NEVER SPEAKS IS NOT AN ENDING, AND THAT IS THE TRAP.
/// `read` on a peer that completed the handshake and then went quiet simply
/// never resolves: the session stays open, the supervisor stays parked on the
/// await, and the bridge publishes nothing while the process looks healthy —
/// the exact symptom PLAN-836.01 closed for the four endings that DO arrive.
/// `ReaderFault::Stalled` does not cover it: that fires when the buffer passes
/// `MAX_BUFFERED_BYTES`, so a peer that sends a partial frame under the cap and
/// stops, or sends nothing at all, never reaches `push` again to be judged.
/// Stalled is about too many bytes; this is about too much time. A half-open
/// connection is the ordinary way it arrives — a device power-cycled without a
/// FIN, or a NAT dropping the flow.
///
/// FROM `config.ini`, BESIDE `host` AND `port`, for the reason those two are
/// there: a literal here would be the second statement of a fact the operator
/// is the only one who can settle. AES70-3's own answer is the KeepAlive PDU,
/// which this crate already parses and reports in milliseconds — expecting one
/// within the interval the DEVICE announces is the contract, and this timeout
/// is the floor under it. The floor is what stops the hang; the contract is a
/// later movement and needs a device that announces one.
///
/// 30 s when the key is absent or unreadable, which is long enough that no
/// conformant peer trips it — OCP.1 KeepAlive intervals are seconds — and short
/// enough that a wedged bridge is noticed in a shift rather than a week.
pub fn configured_idle_timeout() -> Duration {
    for line in CONFIG_INI.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() == "idle_timeout_ms" {
            if let Ok(ms) = value.trim().parse::<u64>() {
                if ms > 0 {
                    return Duration::from_millis(ms);
                }
            }
        }
    }
    Duration::from_secs(30)
}

pub struct Aes70Agent {
    pub target_ip: String,
    pub target_port: u16,
    /// How long the peer may be silent before `session` ends as `Idle` — see
    /// `configured_idle_timeout`. A field rather than a call inside the read
    /// loop so a test can stand up a silent listener and not wait 30 s for it.
    pub idle_timeout: Duration,
}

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
    pub fn new(target_ip: String, target_port: u16) -> Self {
        Self {
            target_ip,
            target_port,
            idle_timeout: configured_idle_timeout(),
        }
    }

    /// The same agent, with the silence deadline overridden.
    ///
    /// For tests and for nothing else so far: a silent-peer case that waited
    /// the configured 30 s would be a suite nobody runs. The configured value
    /// stays the only one any caller in the tree uses.
    pub fn with_idle_timeout(mut self, idle_timeout: Duration) -> Self {
        self.idle_timeout = idle_timeout;
        self
    }

    /// The agent pointed at the address in this crate's own `config.ini`.
    pub fn from_config() -> Result<Self, String> {
        let (host, port) = configured_target()?;
        Ok(Self::new(host, port))
    }

    /// Read OCP.1 from the configured device, RECONNECTING for as long as
    /// anybody is listening.
    ///
    /// IT DOES NOT RETURN WHILE `tx` HAS A RECEIVER, and that is the contract
    /// this function exists for. `session` below ends on all four of a refused
    /// connect, a clean remote close, a transport error and a `ReaderFault` —
    /// and until PLAN-836.01 the orchestrator called it exactly once, so every
    /// one of those four silenced the AES70 bridge for the life of the process.
    /// A device reboot did it. So did one corrupt frame: PLAN-798.01 made a
    /// malformed frame drop the connection, which is right, because a reader
    /// that cannot resynchronise must not sit on a byte that can never begin a
    /// frame — but dropping is only right when something reconnects.
    ///
    /// PACING IS `apkaudio_contracts::broker_backoff`, ON BOTH OF ITS AXES,
    /// AND ALL THREE OF ITS DECISIONS ARE ITS OWN — the curve (`Retry::wait`),
    /// the throttle (`Retry::should_speak`) and the speak-or-stay-quiet rule
    /// (`Retry::is_news`). The reuse stops at the sentence: that module's
    /// refusal message names `.rig/broker.env` and two MQTT credential
    /// variables, which is a lie in a TCP client, so the line below is this
    /// agent's own. It does NOT use `step` or `drain` — both end in
    /// `std::thread::sleep`, which inside a tokio task blocks a worker thread
    /// carrying other agents — it uses `broker_backoff::wait_out`, the async
    /// driver that takes the timer as an argument so the contracts crate can
    /// hold it without depending on tokio. PLAN-1019.01.
    ///
    /// The two axes map onto the two things that can be wrong. A refused
    /// connect means nothing is listening at all — the bench's normal state
    /// with the OCP.1 fixture down — and takes the refusal curve, 2s to 60s,
    /// speaking once a minute. Everything else takes the transient curve,
    /// 250ms to 5s.
    ///
    /// A SESSION THAT DELIVERED NOTHING IS A FAILURE FOR PACING PURPOSES, even
    /// when it ended in a clean close. A peer that accepts and immediately
    /// hangs up would otherwise be a hot loop wearing a reconnect's clothes, so
    /// the curve must advance for it exactly as it does for a refusal. Only an
    /// event actually reaching the bus proves the peer speaks OCP.1, and only
    /// that resets the curve — and even a reset waits `TRANSIENT_FIRST` rather
    /// than reconnecting inside the same millisecond.
    ///
    /// IT IS ALSO THE ONLY REPORTER. `session` returns its reason instead of
    /// printing it, because a line printed down there prints once per reconnect
    /// attempt for ever, and this is the only place holding the throttle.
    pub async fn start(&self, tx: mpsc::Sender<Aes70Event>) {
        let mut backoff = apkaudio_contracts::broker_backoff::Backoff::new();
        let mut last_reason: Option<String> = None;
        loop {
            if tx.is_closed() {
                println!(
                    "🔊 [AES70 AGENT] the event channel has no receiver left — stopping \
                     rather than reconnecting for nobody"
                );
                return;
            }

            // Three separate questions, and conflating any two of them is a
            // defect: which curve to pace on, whether the peer earned a reset,
            // and whether this ending is news.
            let (refused, proven, reason) = match self.session(&tx).await {
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => (
                    true,
                    false,
                    format!("nothing is listening at {}:{}", self.target_ip, self.target_port),
                ),
                Err(e) => (false, false, format!("the connect to {}:{} failed: {e}", self.target_ip, self.target_port)),
                Ok(Session { end, delivered }) => match end {
                    SessionEnd::ReceiverGone => {
                        println!(
                            "🔊 [AES70 AGENT] the event channel has no receiver left — stopping \
                             rather than reconnecting for nobody"
                        );
                        return;
                    }
                    SessionEnd::RemoteClosed => (
                        false,
                        delivered > 0,
                        format!("the remote closed the connection after {delivered} event(s)"),
                    ),
                    // Never `proven`, however many events arrived first: a peer
                    // that emitted a byte which can never begin a frame will
                    // very likely emit another, and holding the curve is what
                    // "back off harder" means here.
                    SessionEnd::Reader(fault) => (
                        false,
                        false,
                        format!("the peer is not speaking OCP.1 — {fault:?} — after {delivered} event(s)"),
                    ),
                    SessionEnd::Transport(e) => (
                        false,
                        delivered > 0,
                        format!("the read failed after {delivered} event(s): {e}"),
                    ),
                    // NEVER `proven`, whatever arrived first. A peer that is
                    // reconnected to and goes silent again is the accept-and-
                    // hang-up hot loop wearing a longer coat, and the deadline
                    // is what bounds the churn — resetting the curve for it
                    // would mean reconnecting to a wedged device for ever at
                    // the fastest rate the curve allows.
                    SessionEnd::Idle(after) => (
                        false,
                        false,
                        format!(
                            "the peer said nothing for {after:?} after {delivered} event(s) — \
                             the socket is open and silent"
                        ),
                    ),
                },
            };

            if proven {
                backoff.on_success();
            }
            let retry = backoff.on_failure(refused);
            // Speak when the backoff's own throttle says to, and always on the
            // first occurrence of a NEW reason — a condition that has just
            // changed is news even when the curve is in its quiet stretch, and
            // a condition that is merely persisting is not. That rule was
            // written out here, and again in two other async agents, until
            // PLAN-1019.01 moved it beside the curve it belongs to.
            if retry.is_news(&reason, &mut last_reason) {
                eprintln!(
                    "🔊⚙️ [AES70 AGENT] {reason} — reconnecting in {:?}",
                    retry.wait
                );
            }
            apkaudio_contracts::broker_backoff::wait_out(&retry, tokio::time::sleep).await;
        }
    }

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
fn event_for(message: &OcaMessage<'_>) -> Aes70Event {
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
                "handle": handle,
                "status": status_code,
                "parameters_len": parameters.len()
            }),
        },
        OcaMessage::KeepAlive { heartbeat_ms } => Aes70Event {
            address: "KeepAlive".to_string(),
            value: json!({ "heartbeat_ms": heartbeat_ms }),
        },
    }
}

// -------------------------------------------------------------- TCP framing

/// The ten header bytes: SyncVal(1) version(2) size(4) type(1) count(2).
///
/// A frame cannot be classified at all until this many bytes have arrived,
/// because the PduSize that says how long it is lives inside them.
const FRAME_HEADER: usize = 1 + HEADER_AFTER_SYNC as usize;

/// The most one connection may hold without completing a frame.
///
/// PduSize is a `u32`, so a peer may legally announce a four-gigabyte frame
/// and then send nothing; without a cap the accumulation buffer below is a
/// remote memory exhaustion with no packet malformed anywhere in it. One
/// mebibyte is orders of magnitude above any OCA control frame — the largest
/// fixture in this file is 65 bytes — and above the 64 KiB socket read buffer,
/// so a real device never approaches it.
const MAX_BUFFERED_BYTES: usize = 1 << 20;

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

/// Read one OCP.1 PDU for `crate::self_test` and say what came out of it.
///
/// It lives here rather than in `ocp1`, which is behind the `python` feature:
/// `self_test` is not, so a `self_test` that reached into `ocp1` made the
/// crate fail to compile in its own default configuration. That break was
/// invisible from the `Core` workspace, which turns the feature on and unifies
/// it across the graph, and is what `cargo test -p apkaudio-aes70` hit.
/// PLAN-662.01.
///
/// It asserts the VALUES and not merely that parsing returned. `parse_pdu`
/// already guarantees the message count matches, so checking that would be
/// checking the parser's own loop; what is worth checking is that the object
/// number and method this crate reads out of a real frame are the ones that
/// were on the wire.
pub(crate) fn self_test_parse_command(
    pdu: &[u8],
    expect_ono: u32,
    expect_method: u32,
) -> Result<(), String> {
    let (rest, parsed) = parse_pdu(pdu).map_err(|e| format!("{e:?}"))?;
    if !rest.is_empty() {
        return Err(format!("{} trailing bytes after one PDU", rest.len()));
    }
    if parsed.message_count != 1 {
        return Err(format!(
            "the header said {} messages, not 1",
            parsed.message_count
        ));
    }
    match parsed.messages.first() {
        Some(OcaMessage::Command {
            target_ono,
            method_id,
            ..
        }) => {
            if *target_ono != expect_ono {
                return Err(format!(
                    "the target object number came back as {target_ono:#x}, not {expect_ono:#x}"
                ));
            }
            if *method_id != expect_method {
                return Err(format!(
                    "the method id came back as {method_id:#x}, not {expect_method:#x}"
                ));
            }
            Ok(())
        }
        Some(_) => Err(format!(
            "the PDU carried a {} where a command was expected",
            parsed.pdu_type.as_str()
        )),
        None => Err("the PDU carried no messages".to_string()),
    }
}

/// The same, for a Response — which has a handle and a status and no object.
pub(crate) fn self_test_parse_response(
    pdu: &[u8],
    expect_handle: u32,
    expect_status: u8,
    expect_parameter_bytes: usize,
) -> Result<(), String> {
    let (rest, parsed) = parse_pdu(pdu).map_err(|e| format!("{e:?}"))?;
    if !rest.is_empty() {
        return Err(format!("{} trailing bytes after one PDU", rest.len()));
    }
    if parsed.message_count != 1 {
        return Err(format!(
            "the header said {} messages, not 1",
            parsed.message_count
        ));
    }
    match parsed.messages.first() {
        Some(OcaMessage::Response {
            handle,
            status_code,
            parameters,
            ..
        }) => {
            if *handle != expect_handle {
                return Err(format!(
                    "the handle came back as {handle}, not {expect_handle}"
                ));
            }
            if *status_code != expect_status {
                return Err(format!(
                    "the status came back as {status_code}, not {expect_status}"
                ));
            }
            if parameters.len() != expect_parameter_bytes {
                return Err(format!(
                    "the response carried {} parameter bytes, not {expect_parameter_bytes}",
                    parameters.len()
                ));
            }
            Ok(())
        }
        Some(_) => Err(format!(
            "the PDU carried a {} where a response was expected",
            parsed.pdu_type.as_str()
        )),
        None => Err("the PDU carried no messages".to_string()),
    }
}

/// A frame whose SyncVal is not `0x3B` is refused.
///
/// Handed a frame this parser otherwise accepts, so the corrupted byte is the
/// only thing that can account for the refusal. Without it, "rejected" would
/// be satisfied by a parser that simply ran off the end of the buffer — which
/// is what the eight-byte reader did, and why it looked like it was checking.
pub(crate) fn self_test_sync_is_enforced(good_pdu: &[u8]) -> Result<(), String> {
    if parse_pdu(good_pdu).is_err() {
        return Err("the reference frame does not parse, so this proves nothing".to_string());
    }
    let mut corrupted = good_pdu.to_vec();
    corrupted[0] = 0x00;
    if parse_pdu(&corrupted).is_ok() {
        return Err("a frame with no SyncVal in front of it was parsed anyway".to_string());
    }
    Ok(())
}

#[cfg(feature = "python")]
pub mod ocp1;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fixtures::*;

    #[test]
    fn a_response_is_not_read_as_a_command() {
        // This is the assertion the old suite could not make. A Command-shaped
        // reader takes a Response's statusCode and parameterCount and the first
        // two payload bytes as an object number -- here that would be
        // 0x00010009 -- and the four bytes after it as a method id, which would
        // be the ASCII of "APK.". Nothing about that fails; it just reports an
        // object that does not exist.
        let (_, pdu) = parse_pdu(RSP_MODEL_DESCRIPTION).unwrap();
        assert!(
            matches!(pdu.messages[0], OcaMessage::Response { .. }),
            "the PduType byte, not a fixed layout, chose the body parser"
        );
        let event = event_for(&pdu.messages[0]);
        assert_eq!(event.address, "Handle/7/Status/0");
        assert_ne!(
            event.address, "ONO/65545/Method/1095041070",
            "the Command-shaped misreading of this exact frame"
        );
    }

    #[test]
    fn the_address_on_the_bus_is_built_from_the_object_and_the_method() {
        let (_, pdu) = parse_pdu(CMD_GET_MODEL_DESCRIPTION).unwrap();
        let event = event_for(&pdu.messages[0]);

        // This string is the crate's wire contract; a subscriber matches on it.
        assert_eq!(event.address, "ONO/1/Method/196614");
        assert_eq!(event.value["handle"], 7);
        assert_eq!(event.value["parameters_len"], 0);
    }

    #[test]
    fn a_notification_reports_its_emitter_and_event_not_its_target_and_method() {
        let (rest, pdu) = parse_pdu(NOTIFICATION).expect("a notification frame parses");

        assert!(rest.is_empty());
        assert_eq!(pdu.pdu_type, PduType::Notification);
        match &pdu.messages[0] {
            OcaMessage::Notification {
                target_ono,
                method_id,
                context,
                emitter_ono,
                event_id,
                parameters,
                ..
            } => {
                assert_eq!(*target_ono, 100);
                assert_eq!(*method_id, 0x0005_0001);
                assert_eq!(*context, &[0xAA, 0xBB]);
                assert_eq!(*emitter_ono, 101, "the object that raised it");
                assert_eq!(*event_id, 0x0005_0001);
                assert!(parameters.is_empty());
            }
            _ => panic!("not a notification"),
        }

        // The address is the EMITTER, which is not the target: a subscriber
        // watching ONo 100 must not be handed ONo 101's event under 100.
        let event = event_for(&pdu.messages[0]);
        assert_eq!(event.address, "ONO/101/Event/327681");
    }

    /// Drive the reader the way `Aes70Agent::start` does.
    fn drain(reader: &mut Ocp1Reader, chunk: &[u8]) -> Result<Vec<Aes70Event>, ReaderFault> {
        let mut out = Vec::new();
        reader.push(chunk, &mut out).map(|()| out)
    }

    #[test]
    fn a_frame_split_across_reads_arrives_whole() {
        // One byte per read is the worst thing TCP is allowed to do, and it is
        // what `start` used to log-and-discard 53 times over, losing the whole
        // answer rather than any part of it.
        let mut reader = Ocp1Reader::new();
        let mut events = Vec::new();

        for (i, byte) in RSP_MODEL_DESCRIPTION.iter().enumerate() {
            reader
                .push(&[*byte], &mut events)
                .expect("a fragment is incomplete, not a fault");
            let done = usize::from(i + 1 == RSP_MODEL_DESCRIPTION.len());
            assert_eq!(
                events.len(),
                done,
                "after {} of {} bytes",
                i + 1,
                RSP_MODEL_DESCRIPTION.len()
            );
        }

        assert_eq!(events[0].address, "Handle/7/Status/0");
        assert_eq!(reader.buffered(), 0, "a drained frame leaves nothing behind");
    }

    #[test]
    fn two_frames_in_one_read_are_two_events() {
        // `parse_pdu` returns the remainder and `start` used to bind it to `_`,
        // so the second answer went out silently — the first parse succeeded,
        // so nothing was even logged.
        let mut both = CMD_GET_MODEL_DESCRIPTION.to_vec();
        both.extend_from_slice(RSP_MODEL_DESCRIPTION);

        let events = drain(&mut Ocp1Reader::new(), &both).expect("two whole frames");

        assert_eq!(events.len(), 2, "the second frame was dropped with the remainder");
        assert_eq!(events[0].address, "ONO/1/Method/196614");
        assert_eq!(events[1].address, "Handle/7/Status/0");
    }

    #[test]
    fn a_read_that_ends_mid_frame_keeps_the_bytes_it_could_not_use() {
        // The realistic shape: a read carries one whole frame and the front of
        // the next one.
        let mut both = CMD_GET_MODEL_DESCRIPTION.to_vec();
        both.extend_from_slice(RSP_MODEL_DESCRIPTION);
        let cut = CMD_GET_MODEL_DESCRIPTION.len() + 20;

        let mut reader = Ocp1Reader::new();
        let first = drain(&mut reader, &both[..cut]).expect("one whole frame and a fragment");
        assert_eq!(first.len(), 1);
        assert_eq!(reader.buffered(), 20, "the fragment is held, not logged and thrown away");

        let second = drain(&mut reader, &both[cut..]).expect("the rest completes it");
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].address, "Handle/7/Status/0");
        assert_eq!(reader.buffered(), 0);
    }

    #[test]
    fn short_is_not_the_same_answer_as_wrong() {
        // The distinction `parse_pdu`'s single `Err` cannot make, and the one
        // that decides between waiting and dropping the connection.
        assert_eq!(
            frame_status(&RSP_MODEL_DESCRIPTION[..20]),
            FrameStatus::Incomplete,
            "a short frame must be waited on"
        );
        assert_eq!(
            frame_status(RSP_MODEL_DESCRIPTION),
            FrameStatus::Complete(RSP_MODEL_DESCRIPTION.len())
        );
        assert_eq!(frame_status(&[]), FrameStatus::Incomplete);

        let mut bad_sync = RSP_MODEL_DESCRIPTION.to_vec();
        bad_sync[0] = 0x3c;
        assert!(matches!(frame_status(&bad_sync), FrameStatus::Malformed(_)));
        assert!(
            matches!(frame_status(&bad_sync[..1]), FrameStatus::Malformed(_)),
            "one wrong byte is enough; it never becomes right"
        );

        let mut bad_type = RSP_MODEL_DESCRIPTION.to_vec();
        bad_type[7] = 0x09; // AES70-3 defines 0..=4
        assert!(matches!(frame_status(&bad_type), FrameStatus::Malformed(_)));

        let mut bad_size = RSP_MODEL_DESCRIPTION.to_vec();
        bad_size[3..7].copy_from_slice(&4u32.to_be_bytes()); // below the 9 it must be
        assert!(matches!(frame_status(&bad_size), FrameStatus::Malformed(_)));
    }

    #[test]
    fn a_malformed_frame_does_not_swallow_the_good_one_ahead_of_it() {
        let mut stream = CMD_GET_MODEL_DESCRIPTION.to_vec();
        let mut bad = RSP_MODEL_DESCRIPTION.to_vec();
        bad[0] = 0x00; // not the SyncVal
        stream.extend_from_slice(&bad);

        let mut reader = Ocp1Reader::new();
        let mut events = Vec::new();
        let fault = reader.push(&stream, &mut events).expect_err("the second frame is refused");

        assert!(matches!(fault, ReaderFault::Malformed(_)));
        assert_eq!(events.len(), 1, "the frame that parsed is reported before the fault");
        assert_eq!(events[0].address, "ONO/1/Method/196614");
    }

    #[test]
    fn a_peer_that_never_completes_a_frame_is_stalled_rather_than_unbounded() {
        // A legal `u32` PduSize announces sixteen mebibytes and the peer then
        // trickles. Nothing here is malformed, which is exactly why a cap and
        // not a validity check is what stops it.
        let mut header = vec![SYNC_VAL, 0x00, 0x01];
        header.extend_from_slice(&(16u32 * 1024 * 1024).to_be_bytes());
        header.push(0x03); // Response
        header.extend_from_slice(&1u16.to_be_bytes());
        assert_eq!(header.len(), FRAME_HEADER);

        let mut reader = Ocp1Reader::new();
        let mut events = Vec::new();
        reader
            .push(&header, &mut events)
            .expect("a header alone is merely incomplete");
        assert_eq!(reader.buffered(), FRAME_HEADER);

        let filler = vec![0u8; MAX_BUFFERED_BYTES];
        let fault = reader.push(&filler, &mut events).expect_err("the cap holds");

        assert!(matches!(fault, ReaderFault::Stalled(_)));
        assert!(events.is_empty(), "nothing was ever a whole frame");
    }

    #[test]
    fn the_self_test_helpers_agree_with_the_frames_they_are_given() {
        assert_eq!(
            self_test_parse_command(CMD_GET_MODEL_DESCRIPTION, 1, 0x0003_0006),
            Ok(())
        );
        assert_eq!(
            self_test_parse_response(RSP_MODEL_DESCRIPTION, 7, 0, 33),
            Ok(())
        );
        // And they say what is wrong rather than merely failing.
        assert!(self_test_parse_command(RSP_MODEL_DESCRIPTION, 1, 1)
            .unwrap_err()
            .contains("Response"));
    }

    // ------------------------------------------------- the agent reconnects
    //
    // These three drive a REAL TcpListener rather than a mock, because what is
    // being asserted is that a socket which ends comes back — and a mock of a
    // socket is a mock of exactly the thing in question. The listener binds
    // port 0 and asks the kernel which port it got, so the suite never collides
    // with the bench fixture on 50014 and never needs one running.

    /// The close condition of PLAN-836.01.
    ///
    /// A listener accepts, sends one byte that can never begin a frame, and
    /// closes. `Aes70Agent::start` returned `Ok(())` at exactly that point
    /// before this plan and the bridge was silent for the life of the process,
    /// so a SECOND accept is the whole assertion. The malformed byte is `0xFF`
    /// because `frame_status` refuses a SyncVal that is not `0x3B` on sight —
    /// one byte, with nothing to wait for.
    #[tokio::test]
    async fn a_malformed_frame_drops_the_connection_and_the_agent_comes_back() {
        use tokio::io::AsyncWriteExt;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        // `_rx` is BOUND, not dropped into `_`: the supervisor stops when the
        // channel has no receiver, so a dropped one would end the test by
        // passing it for the wrong reason.
        let (tx, _rx) = mpsc::channel(16);
        let agent = Aes70Agent::new("127.0.0.1".to_string(), port);
        let supervisor = tokio::spawn(async move { agent.start(tx).await });

        for attempt in ["first", "second"] {
            let accepted =
                tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                    .await
                    .unwrap_or_else(|_| {
                        panic!("the agent did not connect a {attempt} time — nothing reconnects it")
                    });
            let (mut socket, _) = accepted.unwrap();
            socket.write_all(&[0xFF]).await.unwrap();
            socket.shutdown().await.unwrap();
        }

        supervisor.abort();
    }

    /// THE FIFTH ENDING, WHICH IS NOT AN ENDING: a peer that accepts and then
    /// says nothing at all.
    ///
    /// The listener below accepts and holds the socket — it does not write, and
    /// it does not close. Before PLAN-836.02 `read` never resolved against
    /// that, so the session stayed open for ever, the supervisor stayed parked
    /// on the await, and the bridge published nothing while `start` was doing
    /// exactly what it had been asked to do. The assertion is that the session
    /// ENDS, and ends as `Idle` rather than as a transport error — the socket
    /// is fine, which is the whole finding.
    ///
    /// ITS OWN OUTER TIMEOUT, and that is not belt-and-braces: a regression
    /// here does not fail, it HANGS, and a suite that wedges is worse than one
    /// that goes red. The outer bound is twenty times the inner deadline.
    #[tokio::test]
    async fn a_peer_that_accepts_and_says_nothing_ends_the_session_as_idle() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let idle = std::time::Duration::from_millis(150);
        // The accepted socket is HELD by the spawned task rather than returned
        // and dropped: dropping it would close the connection, which is the
        // case the test above already covers and the opposite of this one.
        let held = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            drop(socket);
        });

        let (tx, _rx) = mpsc::channel(16);
        let agent = Aes70Agent::new("127.0.0.1".to_string(), port).with_idle_timeout(idle);
        let session = tokio::time::timeout(idle * 20, agent.session(&tx))
            .await
            .expect("the session never ended — a silent peer still holds the bridge open")
            .expect("the connect itself failed");

        assert!(
            matches!(session.end, SessionEnd::Idle(after) if after == idle),
            "a silent peer was reported as {:?} rather than as Idle",
            session.end,
        );
        assert_eq!(session.delivered, 0, "nothing was ever sent, so nothing may be delivered");

        held.abort();
    }

    /// And the supervisor treats it as a reason to reconnect, like the other
    /// four — a wedged device must be dropped AND picked up again, or the fix
    /// trades a hang for a silence.
    #[tokio::test]
    async fn a_silent_peer_is_dropped_and_reconnected_to() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let (tx, _rx) = mpsc::channel(16);
        let agent = Aes70Agent::new("127.0.0.1".to_string(), port)
            .with_idle_timeout(std::time::Duration::from_millis(100));
        let supervisor = tokio::spawn(async move { agent.start(tx).await });

        // Every accepted socket is kept, so the agent is never given an ending
        // it already handles: each connection stays open and silent until the
        // deadline drops it.
        let mut open = Vec::new();
        for attempt in ["first", "second"] {
            let accepted =
                tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                    .await
                    .unwrap_or_else(|_| {
                        panic!("the agent did not connect a {attempt} time — a silent peer still \
                                holds it")
                    });
            open.push(accepted.unwrap().0);
        }

        supervisor.abort();
    }

    /// A remote that closes cleanly is the other permanent exit, and the
    /// ordinary one: a device reboots and sends `read` a zero.
    #[tokio::test]
    async fn a_remote_that_closes_cleanly_is_reconnected_to() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let (tx, _rx) = mpsc::channel(16);
        let agent = Aes70Agent::new("127.0.0.1".to_string(), port);
        let supervisor = tokio::spawn(async move { agent.start(tx).await });

        for attempt in ["first", "second"] {
            let accepted =
                tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                    .await
                    .unwrap_or_else(|_| {
                        panic!("the agent did not connect a {attempt} time after a clean close")
                    });
            // Dropping the accepted socket IS the clean close.
            drop(accepted.unwrap());
        }

        supervisor.abort();
    }

    /// The one ending that must NOT reconnect: nobody is listening.
    ///
    /// Without this the supervisor is an infinite loop against a dead consumer,
    /// which is a worse defect than the one it was written to fix — the process
    /// would beat on the device for ever after the bridge that wanted the
    /// events had gone.
    #[tokio::test]
    async fn a_dropped_receiver_stops_the_supervisor_rather_than_reconnecting() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let (tx, rx) = mpsc::channel(16);
        drop(rx);
        let agent = Aes70Agent::new("127.0.0.1".to_string(), port);

        tokio::time::timeout(std::time::Duration::from_secs(5), agent.start(tx))
            .await
            .expect("start must return when the event channel has no receiver");
    }

    /// The close condition of PLAN-1019.01: a paced async retry YIELDS THE
    /// WORKER rather than blocking it.
    ///
    /// It is filed here and not in `apkaudio-contracts` because that crate's
    /// Cargo.toml bans `tokio`, so it cannot host a test that awaits — which is
    /// the same rule that made `broker_backoff::wait_out` take its timer as an
    /// argument instead of naming one.
    ///
    /// TWO TASKS ON A SINGLE-THREADED RUNTIME, which `#[tokio::test]` is by
    /// default. One backs off through the shared driver; the other must still
    /// be making progress while it does. With `broker_backoff::step`'s
    /// `std::thread::sleep` in that position the ticker below is never polled
    /// at all — the worker is held — and the count is zero. That is the defect
    /// this driver exists to make unrepeatable, and it is why an agent must not
    /// reach for `step` or `drain` from a `tokio::spawn`.
    #[tokio::test]
    async fn a_paced_async_retry_yields_the_worker_instead_of_blocking_it() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let ticks = Arc::new(AtomicUsize::new(0));
        let counter = ticks.clone();
        let ticker = tokio::spawn(async move {
            loop {
                counter.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        });

        let mut backoff = apkaudio_contracts::broker_backoff::Backoff::new();
        // The transient curve, not the refusal one: 250 ms of real time is
        // enough to prove the point and 2 s is not worth spending on it.
        let retry = backoff.on_failure(false);
        assert_eq!(retry.wait, apkaudio_contracts::broker_backoff::TRANSIENT_FIRST);

        let started = std::time::Instant::now();
        apkaudio_contracts::broker_backoff::wait_out(&retry, tokio::time::sleep).await;
        assert!(
            started.elapsed() >= retry.wait,
            "the driver returned in {:?} — it did not pace the retry at all",
            started.elapsed()
        );

        let seen = ticks.load(Ordering::SeqCst);
        ticker.abort();
        assert!(
            seen > 1,
            "the paced retry blocked the worker: the other task on this runtime ran {seen} time(s)"
        );
    }

    /// The address the agent runs at and the address its Device self test
    /// grades it at are one string, and it is in `config.ini`.
    ///
    /// The orchestrator carried `"127.0.0.1"` and `50014` as literals at the
    /// call site; this is the assertion that nobody puts them back.
    #[test]
    fn the_agent_takes_its_target_from_config_ini() {
        let (host, port) = configured_target().expect("config.ini declares host and port");
        let agent = Aes70Agent::from_config().expect("the agent builds from config.ini");
        assert_eq!(agent.target_ip, host);
        assert_eq!(agent.target_port, port);
    }
}

/// This crate's own self test — what it can prove about itself with nothing
/// plugged in. Reached from the bus through `outgoing/selftest_run`; see
/// `apkaudio_contracts::self_test` for the two inputs and the withdrawal the
/// first of them performs. PLAN-459.01.
pub mod self_test;

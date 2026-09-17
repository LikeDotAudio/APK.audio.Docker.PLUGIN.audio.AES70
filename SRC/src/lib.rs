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
use nom::{
    bytes::complete::{tag, take},
    error::{Error, ErrorKind},
    number::complete::{be_u16, be_u32, be_u8},
    IResult,
};
use serde_json::{json, Value};
use tokio::io::AsyncReadExt;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::mpsc;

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

// ---------------------------------------------------------------- OCP.1 wire

/// The byte AES70-3 puts in front of every OCP.1 PDU.
///
/// A reader that does not check it cannot tell a frame boundary from the
/// middle of a payload, and will happily parse a resynchronisation attempt as
/// a version number.
const SYNC_VAL: u8 = 0x3B;

/// The nine header bytes that follow the sync byte: version(2) size(4)
/// type(1) count(2). PduSize counts from the first of them, so the message
/// body is `PduSize - 9` bytes long.
const HEADER_AFTER_SYNC: u32 = 9;

/// Command and CommandRrq: size(4) handle(4) targetONo(4) methodID(4)
/// parameterCount(1).
const COMMAND_HEADER: u32 = 17;

/// Response: size(4) handle(4) statusCode(1) parameterCount(1).
const RESPONSE_HEADER: u32 = 10;

/// Notification: size(4) targetONo(4) methodID(4) parameterCount(1)
/// contextLength(2) emitterONo(4) eventID(4). The context bytes themselves sit
/// between the length and the emitter and are counted on top of this.
const NOTIFICATION_HEADER: u32 = 23;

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
    fn from_wire(byte: u8) -> Option<Self> {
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

/// A nom error that names this parser's own refusal rather than a byte count.
fn refuse(input: &[u8]) -> nom::Err<Error<&[u8]>> {
    nom::Err::Error(Error::new(input, ErrorKind::Verify))
}

/// `size` minus the fixed header it includes, clamped at zero.
///
/// A device that sends a size smaller than its own header must not underflow a
/// `u32` into a 4-gigabyte `take`; it gets an empty parameter block instead.
fn parameter_span(size: u32, header: u32) -> usize {
    size.saturating_sub(header) as usize
}

/// The Command / CommandRrq body.
fn parse_command(input: &[u8], response_required: bool) -> IResult<&[u8], OcaMessage<'_>> {
    let (input, size) = be_u32(input)?;
    let (input, handle) = be_u32(input)?;
    let (input, target_ono) = be_u32(input)?;
    let (input, method_id) = be_u32(input)?;
    let (input, parameter_count) = be_u8(input)?;
    let (input, parameters) = take(parameter_span(size, COMMAND_HEADER))(input)?;

    Ok((
        input,
        OcaMessage::Command {
            size,
            handle,
            target_ono,
            method_id,
            parameter_count,
            parameters,
            response_required,
        },
    ))
}

/// The Notification body.
fn parse_notification(input: &[u8]) -> IResult<&[u8], OcaMessage<'_>> {
    let (input, size) = be_u32(input)?;
    let (input, target_ono) = be_u32(input)?;
    let (input, method_id) = be_u32(input)?;
    let (input, parameter_count) = be_u8(input)?;
    let (input, context_length) = be_u16(input)?;
    let (input, context) = take(context_length as usize)(input)?;
    let (input, emitter_ono) = be_u32(input)?;
    let (input, event_id) = be_u32(input)?;

    // The context bytes are counted on top of the fixed header, so what is
    // left for parameters is size - 23 - contextLength.
    let fixed = NOTIFICATION_HEADER.saturating_add(context_length as u32);
    let (input, parameters) = take(parameter_span(size, fixed))(input)?;

    Ok((
        input,
        OcaMessage::Notification {
            size,
            target_ono,
            method_id,
            parameter_count,
            context,
            emitter_ono,
            event_id,
            parameters,
        },
    ))
}

/// The Response body.
fn parse_response(input: &[u8]) -> IResult<&[u8], OcaMessage<'_>> {
    let (input, size) = be_u32(input)?;
    let (input, handle) = be_u32(input)?;
    let (input, status_code) = be_u8(input)?;
    let (input, parameter_count) = be_u8(input)?;
    let (input, parameters) = take(parameter_span(size, RESPONSE_HEADER))(input)?;

    Ok((
        input,
        OcaMessage::Response {
            size,
            handle,
            status_code,
            parameter_count,
            parameters,
        },
    ))
}

/// The KeepAlive body: the whole remaining body, two bytes or four.
fn parse_keepalive(input: &[u8]) -> IResult<&[u8], OcaMessage<'_>> {
    match input.len() {
        2 => {
            let (input, seconds) = be_u16(input)?;
            Ok((
                input,
                OcaMessage::KeepAlive {
                    heartbeat_ms: seconds as u32 * 1000,
                },
            ))
        }
        4 => {
            let (input, millis) = be_u32(input)?;
            Ok((input, OcaMessage::KeepAlive {
                heartbeat_ms: millis,
            }))
        }
        _ => Err(refuse(input)),
    }
}

/// Read one OCP.1 PDU, and hand back whatever followed it in the buffer.
///
/// The remainder is returned rather than ignored because PduSize delimits the
/// frame exactly, so two PDUs arriving in one TCP read are two parses and not
/// one truncated one.
pub fn parse_pdu(input: &[u8]) -> IResult<&[u8], OcaPdu<'_>> {
    let (input, _) = tag([SYNC_VAL])(input)?;
    let (input, version) = be_u16(input)?;
    let (input, size) = be_u32(input)?;
    let (input, type_byte) = be_u8(input)?;
    let pdu_type = PduType::from_wire(type_byte).ok_or_else(|| refuse(input))?;
    let (input, message_count) = be_u16(input)?;

    // PduSize counts the nine header bytes after the sync byte; a frame that
    // claims less than its own header is refused rather than clamped, because
    // clamping would turn a corrupt length into a successful short read.
    let body_len = size
        .checked_sub(HEADER_AFTER_SYNC)
        .ok_or_else(|| refuse(input))? as usize;
    let (rest, body) = take(body_len)(input)?;

    let mut messages = Vec::with_capacity(message_count as usize);
    let mut cursor = body;

    if pdu_type == PduType::KeepAlive {
        // AES70-3 allows exactly one heartbeat per KeepAlive PDU.
        if message_count != 1 {
            return Err(refuse(body));
        }
        let (next, message) = parse_keepalive(cursor)?;
        cursor = next;
        messages.push(message);
    } else {
        for _ in 0..message_count {
            let (next, message) = match pdu_type {
                PduType::Command => parse_command(cursor, false)?,
                PduType::CommandRrq => parse_command(cursor, true)?,
                PduType::Notification => parse_notification(cursor)?,
                PduType::Response => parse_response(cursor)?,
                PduType::KeepAlive => unreachable!("handled above"),
            };
            cursor = next;
            messages.push(message);
        }
    }

    // The body is exactly as long as the header said. Leftovers mean the
    // messages disagree with the count or the sizes, and a parser that
    // returned anyway would hand a partial reading upward as a whole PDU.
    if !cursor.is_empty() {
        return Err(refuse(cursor));
    }

    Ok((
        rest,
        OcaPdu {
            version,
            size,
            pdu_type,
            message_count,
            messages,
        },
    ))
}

/// Build one CommandRrq PDU: the smallest thing that makes this crate's reader
/// checkable against a live device rather than only against a constant.
///
/// This is the ONLY thing in this crate that writes to the wire, and it exists
/// for `self_test`'s `Depth::Device` tier — a reader that can never ask a
/// question can never be graded against an answer, so the Device tier stayed
/// permanently unused. It is not a controller: it sends one command shape and
/// owns no session, no handle allocation and no retry. PLAN-662.01.
///
/// Its output is asserted byte-for-byte against a frame the vendored upstream
/// aes70py encoded, so the writer and the reader cannot drift into agreeing
/// with each other and disagreeing with AES70-3 — which is the exact failure
/// the hand-built fixture caused.
pub fn encode_command_rrq(
    handle: u32,
    target_ono: u32,
    method_id: u32,
    parameters: &[u8],
) -> Vec<u8> {
    let message_size = COMMAND_HEADER + parameters.len() as u32;
    let pdu_size = HEADER_AFTER_SYNC + message_size;

    let mut out = Vec::with_capacity(1 + pdu_size as usize);
    out.push(SYNC_VAL);
    out.extend_from_slice(&1u16.to_be_bytes()); // ProtocolVersion
    out.extend_from_slice(&pdu_size.to_be_bytes());
    out.push(1); // PduType: CommandRrq
    out.extend_from_slice(&1u16.to_be_bytes()); // MessageCount
    out.extend_from_slice(&message_size.to_be_bytes());
    out.extend_from_slice(&handle.to_be_bytes());
    out.extend_from_slice(&target_ono.to_be_bytes());
    out.extend_from_slice(&method_id.to_be_bytes());
    out.push(u8::from(!parameters.is_empty()));
    out.extend_from_slice(parameters);
    out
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
    //!   `APK:PODS/PROTOCOL:DEV:AES70/SRC/aes70_device.py`, which writes the
    //!   OCP.1 field widths out of AES70-3 and refuses to import aes70py — so
    //!   the requests and the responses agree without sharing a codec.
    //! * `NOTIFICATION` was laid out field by field from upstream's own
    //!   `Notification.decode_from` and then read back by upstream's
    //!   `decode_message`; upstream's Notification ENCODER is broken (it reads
    //!   `event.emitter_o_no` where its own type defines `EmitterONo`), which
    //!   is why that one frame is constructed rather than encoded.
    //! * `KEEPALIVE_*` were encoded by upstream's `KeepAlive.encode_to`.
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

    use super::*;

    /// CommandRrq, GetModelDescription on OcaDeviceManager (ONo 1),
    /// methodID {3, 6}, handle 7, no parameters. 27 bytes.
    const CMD_GET_MODEL_DESCRIPTION: &[u8] = &[
        0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x1a, 0x01, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x11, 0x00, 0x00, 0x00, 0x07, 0x00, 0x00, 0x00, 0x01, 0x00, 0x03,
        0x00, 0x06, 0x00,
    ];

    /// The device's answer to it: handle 7, status OK, one parameter holding
    /// three OcaStrings — "APK.audio", "Bench Fixture", "1.0.0". 53 bytes.
    const RSP_MODEL_DESCRIPTION: &[u8] = &[
        0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x34, 0x03, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x2b, 0x00, 0x00, 0x00, 0x07, 0x00, 0x01, 0x00, 0x09, 0x41, 0x50,
        0x4b, 0x2e, 0x61, 0x75, 0x64, 0x69, 0x6f, 0x00, 0x0d, 0x42, 0x65, 0x6e,
        0x63, 0x68, 0x20, 0x46, 0x69, 0x78, 0x74, 0x75, 0x72, 0x65, 0x00, 0x05,
        0x31, 0x2e, 0x30, 0x2e, 0x30,
    ];

    /// GetRole on block member ONo 101: handle 9, status OK, one OcaString
    /// "Gain". 26 bytes — the shortest response that still carries a payload.
    const RSP_GET_ROLE: &[u8] = &[
        0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x19, 0x03, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x10, 0x00, 0x00, 0x00, 0x09, 0x00, 0x01, 0x00, 0x04, 0x47, 0x61,
        0x69, 0x6e,
    ];

    /// The device refusing a method it does not implement: handle 12, status 2
    /// (OCASTATUS_NOT_IMPLEMENTED), no parameters. 20 bytes, and the case
    /// where `size` equals the response header exactly.
    const RSP_NOT_IMPLEMENTED: &[u8] = &[
        0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x13, 0x03, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x0a, 0x00, 0x00, 0x00, 0x0c, 0x02, 0x00,
    ];

    /// Three CommandRrqs in one PDU, encoded by upstream in a single call.
    /// Handles 1/2/3, ONos 10/20/30, 0/1/3 parameter bytes. 65 bytes.
    const THREE_COMMANDS: &[u8] = &[
        0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x40, 0x01, 0x00, 0x03, 0x00, 0x00,
        0x00, 0x11, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x0a, 0x00, 0x01,
        0x00, 0x05, 0x00, 0x00, 0x00, 0x00, 0x12, 0x00, 0x00, 0x00, 0x02, 0x00,
        0x00, 0x00, 0x14, 0x00, 0x03, 0x00, 0x04, 0x01, 0xaa, 0x00, 0x00, 0x00,
        0x14, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x1e, 0x00, 0x04, 0x00,
        0x01, 0x01, 0xbb, 0xcc, 0xdd,
    ];

    /// Notification on ONo 100, method {5,1}, emitter ONo 101, event {5,1},
    /// two context bytes. 35 bytes.
    const NOTIFICATION: &[u8] = &[
        0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x22, 0x02, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x19, 0x00, 0x00, 0x00, 0x64, 0x00, 0x05, 0x00, 0x01, 0x00, 0x00,
        0x02, 0xaa, 0xbb, 0x00, 0x00, 0x00, 0x65, 0x00, 0x05, 0x00, 0x01,
    ];

    /// KeepAlive carrying whole seconds: 5 s as a `u16`. 12 bytes.
    const KEEPALIVE_SECONDS: &[u8] = &[
        0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x0b, 0x04, 0x00, 0x01, 0x00, 0x05,
    ];

    /// KeepAlive carrying milliseconds: 1500 ms as a `u32`, because it is not
    /// a whole second. 14 bytes — the same PduType with a different body width.
    const KEEPALIVE_MILLIS: &[u8] = &[
        0x3b, 0x00, 0x01, 0x00, 0x00, 0x00, 0x0d, 0x04, 0x00, 0x01, 0x00, 0x00,
        0x05, 0xdc,
    ];

    #[test]
    fn the_header_is_ten_bytes_with_a_sync_val_and_a_pdu_type() {
        let (rest, pdu) = parse_pdu(CMD_GET_MODEL_DESCRIPTION).expect("a real frame parses");

        assert!(rest.is_empty());
        assert_eq!(CMD_GET_MODEL_DESCRIPTION[0], SYNC_VAL, "byte 0 is the SyncVal");
        assert_eq!(pdu.version, 1, "the version is bytes 1..3, behind the sync byte");
        assert_eq!(pdu.pdu_type, PduType::CommandRrq, "byte 7 is the PduType");
        assert_eq!(pdu.message_count, 1, "the count is bytes 8..10, behind the type");
        assert_eq!(
            pdu.size as usize,
            CMD_GET_MODEL_DESCRIPTION.len() - 1,
            "PduSize excludes the sync byte and nothing else"
        );
    }

    #[test]
    fn a_real_command_frame_round_trips_to_its_object_and_method() {
        let (_, pdu) = parse_pdu(CMD_GET_MODEL_DESCRIPTION).unwrap();
        match &pdu.messages[0] {
            OcaMessage::Command {
                handle,
                target_ono,
                method_id,
                parameter_count,
                parameters,
                response_required,
                ..
            } => {
                assert_eq!(*handle, 7);
                assert_eq!(*target_ono, 1, "OcaDeviceManager");
                assert_eq!(*method_id, 0x0003_0006, "GetModelDescription is {{3, 6}}");
                assert_eq!(*parameter_count, 0);
                assert!(parameters.is_empty());
                assert!(*response_required, "PduType 1 is CommandRrq");
            }
            _ => panic!("a CommandRrq frame did not parse as a command"),
        }
    }

    #[test]
    fn a_real_response_frame_round_trips_to_its_handle_and_status() {
        let (rest, pdu) = parse_pdu(RSP_MODEL_DESCRIPTION).expect("a captured response parses");

        assert!(rest.is_empty());
        assert_eq!(pdu.pdu_type, PduType::Response);
        assert_eq!(pdu.message_count, 1);
        match &pdu.messages[0] {
            OcaMessage::Response {
                handle,
                status_code,
                parameter_count,
                parameters,
                ..
            } => {
                assert_eq!(*handle, 7, "it answers the command with handle 7");
                assert_eq!(*status_code, 0, "OCASTATUS_OK");
                assert_eq!(*parameter_count, 1);
                // Three OcaStrings: 2+9, 2+13, 2+5.
                assert_eq!(parameters.len(), 33);
                assert_eq!(&parameters[0..2], &[0x00, 0x09], "the first is 9 codepoints");
                assert_eq!(&parameters[2..11], b"APK.audio");
            }
            _ => panic!("a Response frame did not parse as a response"),
        }
    }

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
    fn a_response_whose_size_is_its_header_alone_carries_no_parameters() {
        // `size == 10` is the branch that would underflow if it were
        // subtracted blind; a device saying NOT_IMPLEMENTED must not panic the
        // agent. This frame is the device actually doing it.
        let (_, pdu) = parse_pdu(RSP_NOT_IMPLEMENTED).unwrap();
        match &pdu.messages[0] {
            OcaMessage::Response {
                handle,
                status_code,
                parameters,
                ..
            } => {
                assert_eq!(*handle, 12);
                assert_eq!(*status_code, 2, "OCASTATUS_NOT_IMPLEMENTED");
                assert!(parameters.is_empty());
            }
            _ => panic!("not a response"),
        }
    }

    #[test]
    fn a_short_response_keeps_its_own_payload() {
        let (_, pdu) = parse_pdu(RSP_GET_ROLE).unwrap();
        match &pdu.messages[0] {
            OcaMessage::Response {
                handle, parameters, ..
            } => {
                assert_eq!(*handle, 9);
                assert_eq!(parameters.len(), 6, "an OcaString of 4 codepoints");
                assert_eq!(&parameters[2..], b"Gain");
            }
            _ => panic!("not a response"),
        }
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
    fn several_messages_in_one_frame_stay_in_order_and_keep_their_own_parameters() {
        let (rest, pdu) = parse_pdu(THREE_COMMANDS).expect("a three-message frame parses");

        assert!(rest.is_empty());
        assert_eq!(pdu.message_count, 3);
        assert_eq!(pdu.messages.len(), 3);

        let widths: Vec<usize> = pdu
            .messages
            .iter()
            .map(|m| match m {
                OcaMessage::Command { parameters, .. } => parameters.len(),
                _ => panic!("not a command"),
            })
            .collect();
        assert_eq!(widths, vec![0, 1, 3]);

        let handles: Vec<u32> = pdu
            .messages
            .iter()
            .map(|m| match m {
                OcaMessage::Command { handle, .. } => *handle,
                _ => panic!("not a command"),
            })
            .collect();
        assert_eq!(handles, vec![1, 2, 3]);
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

    #[test]
    fn a_keepalive_carries_seconds_or_milliseconds_and_both_come_back_in_ms() {
        for (frame, expected) in [(KEEPALIVE_SECONDS, 5000u32), (KEEPALIVE_MILLIS, 1500)] {
            let (rest, pdu) = parse_pdu(frame).expect("a keepalive frame parses");
            assert!(rest.is_empty());
            assert_eq!(pdu.pdu_type, PduType::KeepAlive);
            match &pdu.messages[0] {
                OcaMessage::KeepAlive { heartbeat_ms } => assert_eq!(*heartbeat_ms, expected),
                _ => panic!("not a keepalive"),
            }
        }
    }

    #[test]
    fn a_frame_with_a_wrong_sync_byte_is_refused() {
        // The frame is one this parser accepts, so the corrupted byte is the
        // only thing that can account for the refusal.
        assert_eq!(self_test_sync_is_enforced(CMD_GET_MODEL_DESCRIPTION), Ok(()));
        assert_eq!(self_test_sync_is_enforced(RSP_MODEL_DESCRIPTION), Ok(()));
    }

    #[test]
    fn an_undefined_pdu_type_is_refused_rather_than_guessed() {
        let mut bad = CMD_GET_MODEL_DESCRIPTION.to_vec();
        bad[7] = 0x09; // AES70-3 defines 0..=4
        assert!(parse_pdu(&bad).is_err(), "PduType 9 was given a body layout");
    }

    #[test]
    fn a_truncated_frame_is_an_error_and_not_a_short_read() {
        for cut in [1usize, 4, 7, 9, 15, RSP_MODEL_DESCRIPTION.len() - 1] {
            assert!(
                parse_pdu(&RSP_MODEL_DESCRIPTION[..cut]).is_err(),
                "{cut} bytes of a {}-byte frame parsed as if it were whole",
                RSP_MODEL_DESCRIPTION.len()
            );
        }
    }

    #[test]
    fn a_count_larger_than_the_frame_fails_rather_than_returning_what_fitted() {
        // The header claims three messages and the body carries one. A parser
        // that returned the one it found would hand a partial reading upward
        // as though it were the whole PDU.
        let mut bad = CMD_GET_MODEL_DESCRIPTION.to_vec();
        bad[8] = 0x00;
        bad[9] = 0x03;
        assert!(parse_pdu(&bad).is_err());
    }

    #[test]
    fn a_pdu_size_smaller_than_its_own_header_is_refused() {
        let mut bad = CMD_GET_MODEL_DESCRIPTION.to_vec();
        bad[3..7].copy_from_slice(&4u32.to_be_bytes()); // less than the 9 it must be
        assert!(parse_pdu(&bad).is_err());
    }

    #[test]
    fn two_pdus_in_one_read_are_two_parses() {
        // A TCP read is not a frame. PduSize delimits one exactly, so the
        // second frame comes back as the remainder instead of being lost.
        let mut both = CMD_GET_MODEL_DESCRIPTION.to_vec();
        both.extend_from_slice(RSP_MODEL_DESCRIPTION);

        let (rest, first) = parse_pdu(&both).expect("the first frame parses");
        assert_eq!(first.pdu_type, PduType::CommandRrq);
        assert_eq!(rest.len(), RSP_MODEL_DESCRIPTION.len());

        let (rest, second) = parse_pdu(rest).expect("the second frame parses");
        assert_eq!(second.pdu_type, PduType::Response);
        assert!(rest.is_empty());
    }

    #[test]
    fn an_empty_frame_is_an_error() {
        assert!(parse_pdu(&[]).is_err());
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
    fn our_encoder_reproduces_the_upstream_frame_byte_for_byte() {
        // The strongest check available without hardware: a frame this crate
        // builds must equal one the vendored upstream aes70py built, field for
        // field, with neither having seen the other.
        let ours = encode_command_rrq(7, 1, 0x0003_0006, &[]);
        assert_eq!(
            ours, CMD_GET_MODEL_DESCRIPTION,
            "this crate's encoder and upstream aes70py disagree about the wire"
        );
    }

    #[test]
    fn what_this_crate_writes_it_can_read_back() {
        let frame = encode_command_rrq(0x1122_3344, 0x64, 0x0004_0001, &[0xAA, 0xBB]);
        let (rest, pdu) = parse_pdu(&frame).expect("our own frame parses");
        assert!(rest.is_empty());
        assert_eq!(pdu.pdu_type, PduType::CommandRrq);
        match &pdu.messages[0] {
            OcaMessage::Command {
                handle,
                target_ono,
                method_id,
                parameter_count,
                parameters,
                ..
            } => {
                assert_eq!(*handle, 0x1122_3344);
                assert_eq!(*target_ono, 0x64);
                assert_eq!(*method_id, 0x0004_0001);
                assert_eq!(*parameter_count, 1);
                assert_eq!(*parameters, &[0xAA, 0xBB]);
            }
            _ => panic!("not a command"),
        }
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

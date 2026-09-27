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
mod config;
mod event;
mod stream;

pub use config::{configured_idle_timeout, configured_target, configured_topic};
pub use event::Aes70Event;
pub use stream::{frame_status, FrameStatus, Ocp1Reader, ReaderFault};
pub use wire::{encode_command_rrq, parse_pdu, OcaMessage, OcaPdu, PduType};

// `self_test.rs` reads the same baked-in ini the agent does.
pub(crate) use config::CONFIG_INI;

use tokio::io::AsyncReadExt;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::mpsc;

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

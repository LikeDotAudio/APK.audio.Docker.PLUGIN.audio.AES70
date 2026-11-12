// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! Reconnecting for as long as anybody is listening, and the only reporter.

use tokio::sync::mpsc;

use super::{Aes70Agent, Session, SessionEnd};
use crate::Aes70Event;

impl Aes70Agent {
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
                apk_plugin_runner::elog!(
                    warn,
                    "🔊⚙️ [AES70 AGENT] {reason} — reconnecting in {:?}",
                    retry.wait
                );
            }
            apkaudio_contracts::broker_backoff::wait_out(&retry, tokio::time::sleep).await;
        }
    }
}

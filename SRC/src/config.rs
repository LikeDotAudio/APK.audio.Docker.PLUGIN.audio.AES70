// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! This crate's `config.ini`: the target, the topic and the idle timeout.

use std::time::Duration;

/// This crate's `config.ini`, baked in at compile time.
///
/// Read out of the binary rather than off disk because the orchestrator starts
/// these agents in-process from `/app`, and a target that depended on the
/// working directory would let the running agent and the `Depth::Device` self
/// test that grades it be aimed at two different addresses. `self_test` reads
/// this same constant, and `configured_target` below is the only parse of it.
pub(crate) const CONFIG_INI: &str = include_str!("../config.ini");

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

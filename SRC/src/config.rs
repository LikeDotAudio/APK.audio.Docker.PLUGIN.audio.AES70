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

/// The address the bridge actually dials: `config.ini`'s `host`/`port`, unless
/// `APK_AES70_HOST` / `APK_AES70_PORT` say otherwise.
///
/// THE ONE PLACE THE OVERRIDE IS APPLIED. It lived in `bin/apk-aes70.rs` alone,
/// so in a container whose compose file sets the override the bridge dialled
/// the host while the `Depth::Device` self test still graded `127.0.0.1` — the
/// container itself. The binary, `Aes70Agent::from_config` and the self test
/// all call this now. LOOSE-aes70-self-test.
pub fn target() -> Result<(String, u16), String> {
    target_with(
        std::env::var("APK_AES70_HOST").ok(),
        std::env::var("APK_AES70_PORT").ok(),
    )
}

/// `target` with the two variables passed in, so a test needs no process env.
/// An empty host or an unparsable port is no override at all.
pub fn target_with(host: Option<String>, port: Option<String>) -> Result<(String, u16), String> {
    let (file_host, file_port) = configured_target()?;
    let host = host.filter(|h| !h.trim().is_empty()).map(|h| h.trim().to_string()).unwrap_or(file_host);
    let port = port.and_then(|p| p.trim().parse().ok()).unwrap_or(file_port);
    Ok((host, port))
}

/// One `key = value` out of the baked-in ini, trimmed; `None` when absent.
fn ini_value(key: &str) -> Option<String> {
    CONFIG_INI.lines().find_map(|line| {
        let (k, v) = line.split_once('=')?;
        (k.trim() == key).then(|| v.trim().to_string())
    })
}

/// The KeepAlive heartbeat the bridge announces on connect and then keeps, or
/// `None` when `keepalive_s` is 0. Absent or unreadable: 10 s.
///
/// AES70-3's negotiation: once a controller sends KeepAlive(t), the device
/// sends one at least every t when it has nothing else to say, and either side
/// may drop a link silent for 3·t. 10 s against the 30 s `idle_timeout_ms` is
/// exactly that ratio, so a live device that is merely quiet is heard from
/// three times inside every idle window. LOOSE-aes70-agent.
pub fn configured_keepalive() -> Option<Duration> {
    let seconds = ini_value("keepalive_s").and_then(|v| v.parse::<u64>().ok()).unwrap_or(10);
    (seconds > 0).then(|| Duration::from_secs(seconds))
}

/// The objects whose PropertyChanged event the bridge subscribes to on every
/// connect (`subscribe_onos`, comma-separated ONos). Absent: none. A device
/// that sends notifications only to a subscriber says nothing without this.
pub fn configured_subscriptions() -> Vec<u32> {
    ini_value("subscribe_onos")
        .map(|v| v.split(',').filter_map(|n| n.trim().parse::<u32>().ok()).collect())
        .unwrap_or_default()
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The manifest the binary compiles in parses, declares the loopback port
    /// and lists every key of config.ini's [aes70] that code reads (ROAD-3478).
    /// `enabled` is read by apk-plugin-runner (module_enabled), so none is unread.
    #[test]
    fn the_compiled_in_manifest_parses_and_reads_every_config_key() {
        let manifest = apkaudio_contracts::embedded_manifest!().expect("agent.toml parses");
        assert_eq!(manifest.name, "aes70");
        assert_eq!(manifest.telemetry_port, 8192);
        let config = apk_plugin_runner::ini_to_json(include_str!("../config.ini"));
        let keys: Vec<&str> = config["aes70"].as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(manifest.unread_config_keys(keys), Some(0), "every [aes70] key is read — `enabled` by the runner (module_enabled)");
    }

    #[test]
    fn the_override_moves_the_target_and_an_empty_one_does_not() {
        let file = configured_target().unwrap();
        assert_eq!(target_with(None, None).unwrap(), file);
        assert_eq!(
            target_with(Some("host.docker.internal".into()), Some("65000".into())).unwrap(),
            ("host.docker.internal".to_string(), 65000)
        );
        assert_eq!(target_with(Some("  ".into()), Some("nope".into())).unwrap(), file);
    }

    #[test]
    fn the_shipped_ini_negotiates() {
        assert_eq!(configured_keepalive(), Some(Duration::from_secs(10)));
        assert_eq!(configured_subscriptions(), vec![1, 100]);
        // Three heartbeats fit in one idle window, as AES70-3's 3·t rule wants.
        assert!(configured_keepalive().unwrap() * 3 <= configured_idle_timeout());
    }
}

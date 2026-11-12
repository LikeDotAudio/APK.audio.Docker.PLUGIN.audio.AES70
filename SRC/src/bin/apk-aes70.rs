// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! `apk-aes70` — the AES70 (OCP.1 over TCP) bridge as its own container.
//!
//! THE PUMP THAT WAS `orchestrator/src/services/bridges.rs`, moved into this
//! crate by PLAN-3316.01 (audit §10.2, step 6.4). What it publishes is unchanged:
//! every event under `configured_topic()`, the crate's own `config.ini` prefix
//! (PLAN-796.01), from an agent that reconnects for as long as this loop
//! listens (PLAN-836.01).
//!
//! THE TARGET: `config.ini`'s `host`/`port`, as before, unless `APK_AES70_HOST`
//! / `APK_AES70_PORT` say otherwise. The override exists because the file says
//! `127.0.0.1`, which inside a bridge-networked container is the container —
//! the compose file points it at the host instead.
//!
//! `__declare_manifest!("agent.toml")` (ROAD-3478): the manifest is compiled
//! in, and the runner serves `GET /status` / `GET /telemetry` on
//! 127.0.0.1:8192 — `running` until the first OCP.1 bytes from the device,
//! `serving` after.

use apk_plugin_runner::republish::{republish, PublishTally};
use apk_plugin_runner::session::Session;

/// How long the pump waits for an event before it comes round to tick anyway.
/// Well inside the runner's default 120 s stall window.
const PUMP_WAKE: std::time::Duration = std::time::Duration::from_secs(5);

fn main() {
    // This crate's own name and version into `incoming/api` (PLAN-3407.01).
    apk_plugin_runner::stamp!();
    apk_plugin_runner::__declare_manifest!("agent.toml");
    apk_plugin_runner::serve(
        apk_plugin_runner::Plugin {
            token: "aes70",
            config_ini: include_str!("../../config.ini"),
            self_test: apkaudio_aes70::self_test::self_test_json,
        },
        vec![("run_aes70_bridge", Box::new(|host: String, port: u16| run_aes70_bridge(&host, port)))],
    )
}

/// `apkaudio_aes70::target()` applies the override — the same call the
/// Device self test makes, so both aim at one address.
fn agent() -> Result<apkaudio_aes70::Aes70Agent, String> {
    apkaudio_aes70::Aes70Agent::from_config()
}

fn run_aes70_bridge(mqtt_host: &str, mqtt_port: u16) {
    // A config that does not parse will not parse on the second read, so this
    // RETURNS — and the runner turns the return into an exit the container's
    // restart policy and `docker ps -a` both show. PLAN-836.01's rule, with a
    // louder ending than a thread that quietly never started.
    let aes70_agent = match agent() {
        Ok(agent) => agent,
        Err(why) => {
            apk_plugin_runner::elog!(error, "🔊❌ [AES70 AGENT] not started -- {why}");
            apk_plugin_runner::loopback::fatal(format!("not started: {why}"));
            return;
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(why) => {
            apk_plugin_runner::elog!(error, "🛑 [AES70] no tokio runtime: {why}");
            apk_plugin_runner::loopback::fatal(format!("no tokio runtime: {why}"));
            return;
        }
    };
    println!(
        "🚀 [AGENT] Launching Native AES70 Agent (OCP.1 TCP) -> {}:{}...",
        aes70_agent.target_ip, aes70_agent.target_port
    );

    // THE RUNNER'S ONE SESSION CONSTRUCTOR (audit 2026-10-30): a unique client
    // id per node and process, broker credentials and the backoff drain — the
    // block this file used to build by hand around `publisher`.
    let aes_mqtt = Session::new("aes70", "pump").to(mqtt_host, mqtt_port).capacity(10).spawn_drained();

    runtime.block_on(async move {
        let (aes70_tx, mut aes70_rx) = tokio::sync::mpsc::channel(100);
        // `start` SUPERVISES: it reconnects, paced, while this channel has a
        // receiver. PLAN-836.01.
        tokio::spawn(async move {
            aes70_agent.start(aes70_tx).await;
        });

        let mut aes_failures = PublishTally::new("AES70");
        // THE PREFIX COMES FROM THE CRATE'S OWN `config.ini`, NOT FROM A LITERAL
        // HERE — the retained config and the live events name one address.
        // PLAN-796.01.
        let aes70_prefix = apkaudio_aes70::configured_topic();
        // THE PUMP TICKS THE RUNNER'S WATCHDOG. Waiting with a timeout, not a
        // bare `recv`, because a target that says nothing for an hour is idle,
        // not wedged — the pass still comes round to tick. A pump that does
        // not come round (a publish that never returns) goes quiet past
        // `APK_PLUGIN_STALL_SECS` and the runner exits, so the container restarts.
        loop {
            apk_plugin_runner::tick();
            let aes70_event = match tokio::time::timeout(PUMP_WAKE, aes70_rx.recv()).await {
                Ok(Some(event)) => event,
                Ok(None) => break,
                Err(_) => continue,
            };
            let topic = format!("{}/{}", aes70_prefix, aes70_event.address);
            let payload = aes70_event.value.to_string();
            if republish(&aes_mqtt, &mut aes_failures, &topic, &payload) {
                println!("   📡 [AES70 MQTT] ⮜ {} = {}", topic, payload);
            }
        }
    });
}

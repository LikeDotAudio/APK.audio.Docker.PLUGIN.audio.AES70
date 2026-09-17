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

use apk_plugin_runner::republish::{publisher, republish, PublishTally};

fn main() {
    apk_plugin_runner::serve(
        apk_plugin_runner::Plugin {
            token: "aes70",
            config_ini: include_str!("../../config.ini"),
            self_test: apkaudio_aes70::self_test::self_test_json,
        },
        vec![("run_aes70_bridge", Box::new(|host: String, port: u16| run_aes70_bridge(&host, port)))],
    )
}

fn agent() -> Result<apkaudio_aes70::Aes70Agent, String> {
    let (host, port) = apkaudio_aes70::configured_target()?;
    let host = std::env::var("APK_AES70_HOST").ok().filter(|h| !h.trim().is_empty()).unwrap_or(host);
    let port = std::env::var("APK_AES70_PORT").ok().and_then(|p| p.trim().parse().ok()).unwrap_or(port);
    Ok(apkaudio_aes70::Aes70Agent::new(host, port))
}

fn run_aes70_bridge(mqtt_host: &str, mqtt_port: u16) {
    // A config that does not parse will not parse on the second read, so this
    // RETURNS — and the runner turns the return into an exit the container's
    // restart policy and `docker ps -a` both show. PLAN-836.01's rule, with a
    // louder ending than a thread that quietly never started.
    let aes70_agent = match agent() {
        Ok(agent) => agent,
        Err(why) => {
            eprintln!("🔊❌ [AES70 AGENT] not started -- {why}");
            return;
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(why) => {
            eprintln!("🛑 [AES70] no tokio runtime: {why}");
            return;
        }
    };
    println!(
        "🚀 [AGENT] Launching Native AES70 Agent (OCP.1 TCP) -> {}:{}...",
        aes70_agent.target_ip, aes70_agent.target_port
    );

    let (aes_mqtt, mut aes_conn) = publisher("apkaudio-aes70-publisher", mqtt_host, mqtt_port);
    std::thread::spawn(move || {
        apkaudio_contracts::broker_backoff::drain(
            "aes70-publisher",
            aes_conn.iter(),
            |e| matches!(e, rumqttc::ConnectionError::ConnectionRefused(_)),
            |_| {},
        );
    });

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
        while let Some(aes70_event) = aes70_rx.recv().await {
            let topic = format!("{}/{}", aes70_prefix, aes70_event.address);
            let payload = aes70_event.value.to_string();
            if republish(&aes_mqtt, &mut aes_failures, &topic, &payload) {
                println!("   📡 [AES70 MQTT] ⮜ {} = {}", topic, payload);
            }
        }
    });
}

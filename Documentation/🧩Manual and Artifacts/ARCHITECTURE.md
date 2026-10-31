# Architecture — PLUGIN.AES70

How to use it and how it works inside. The repo [README](../../README.md) has the bus address table; this page is the map of the code.

← [Manual and Artifacts](INDEX.md) · [Wiki home](../README.md)

## Using it

1. Point it at a device: `config.ini`'s `host`/`port` (127.0.0.1:50014, the bench fixture `PODS/POD.protocols/PROTOCOL.DEV.AES70/SRC/aes70_device.py`), or `APK_AES70_HOST` / `APK_AES70_PORT` in the container's environment.
2. Start it with the `control` role: `COMPOSE_PROFILES=control docker compose -f 'PODS/POD.THICK/PLUGINS/PLUGIN.AES70/Docker/docker-compose.yml' up -d`, or DockTor's `K8.runner.py up` on a node that declares `control`.
3. Watch `APK.audio/System/Protocols/aes70/#`: `ONO/<target>/Method/<method>`, `ONO/<emitter>/Event/<event>`, `Handle/<h>/Status/<s>`, `KeepAlive`.

## Entry point

`SRC/src/bin/apk-aes70.rs` — `main` hands `apk_plugin_runner::serve` the token `aes70`, the compiled-in `config.ini` and one agent, `run_aes70_bridge`. That function builds `Aes70Agent::from_config()` (target with the environment override applied), a tokio runtime and one MQTT session (`apk_plugin_runner::session::Session::new("aes70", "pump")` — unique client id, credentials and backoff drain from the runner), spawns `Aes70Agent::start`, and republishes every `Aes70Event` as `<configured_topic>/<address>`.

## Inside (`SRC/src/`)

| Path | Role |
|---|---|
| `config.rs` | The one parse of each `config.ini` key: `configured_target`, `target` (env override), `configured_topic`, `configured_idle_timeout`, `configured_keepalive`, `configured_subscriptions`. |
| `agent/mod.rs` | `Aes70Agent { target, idle_timeout, keepalive, subscribe }`, `from_config`, test builders. |
| `agent/session.rs` | One connection: writes the opening (KeepAlive + AddSubscription2 per ONo), then reads with a deadline that also wakes to re-send the KeepAlive; retries a refused AddSubscription2 as AddSubscription; returns why it ended (`SessionEnd`). |
| `agent/supervisor.rs` | `start`: reconnect loop, paced by `apkaudio_contracts::broker_backoff` (refusal curve vs transient curve), the only place that logs. |
| `stream/` | `Ocp1Reader` (accumulation buffer → whole frames → events), `frame_status` (Complete / Incomplete / Malformed). |
| `wire/` | `constants.rs` (header widths, manager ONos, method and event ids), `parse.rs` (`parse_pdu`), `pdu.rs` (`OcaPdu`, `OcaMessage`, `PduType`), `encode.rs` (the four writers). |
| `event.rs` | `event_for`: one `OcaMessage` → one `Aes70Event { address, value }`; every payload carries `"v": PAYLOAD_VERSION` (1 = parameters counted, not decoded). |
| `self_test.rs`, `self_test/wire_checks.rs` | Own-depth checks on captured frames; the Device-depth check that sends GetModelDescription to `target()`. |
| `ocp1.rs` | Feature `python` only: `OcaParser.decode(bytes)` for oaRustCore. |
| `test_fixtures.rs` | Captured and upstream-encoded frames, with provenance. |
| `../vectors/bus_contract.json` | The bus contract as data: every fixture frame (hex) and the exact topic + payload list the bridge says for it. Pinned by `event::tests::the_bus_contract_vector_is_what_the_bridge_says`; a consumer (bus ledger, OS panels) reads it without linking the crate. Regenerate on purpose with `APK_AES70_REGEN_VECTORS=1 cargo test -p apkaudio-aes70 bus_contract`. |

## Data flow

```
 connect host:port ─▶ write KeepAlive(keepalive_s) + AddSubscription2(ONo) …
 TCP bytes ─▶ Ocp1Reader::push ─▶ parse_pdu ─▶ event_for ─▶ mpsc ─▶ republish <topic>/<address>
      ▲ every keepalive_s: KeepAlive          Response≠OK to a subscription ─▶ AddSubscription (once)
 silence > idle_timeout_ms / close / fault ─▶ SessionEnd ─▶ supervisor waits (backoff) ─▶ connect again
```

## Tests

`cd PODS/POD.THICK/DISCOVERY.Engine/SRC && cargo test -p apkaudio-aes70` — 46 tests, including real `TcpListener` peers for reconnects, silence, the session opening, the subscription fallback and a KeepAlive-only device. Checked 2026-10-30: 46 passed (incl. the bus-contract vector and the `configured_topic` = contract `protocols(<section>)` test). Against the bench fixture, a KeepAlive + AddSubscription2 to `aes70_device.py` comes back as the echoed KeepAlive and a Response with status 6 (bad ONo), which the session answers with the AddSubscription form.

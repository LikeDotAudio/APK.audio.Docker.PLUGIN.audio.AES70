# PLUGIN.AES70 contracts

Paths are under `SRC/`.

## Network

| Item | Value | Kept at |
|---|---|---|
| Device (outbound TCP) | `config.ini` `host:port`, default `127.0.0.1:50014` | `src/config.rs:23-61` |
| Telemetry | `127.0.0.1:8192` | `agent.toml` `[telemetry]` |
| Listening port for the protocol | none | `Docker/docker-compose.yml` |

## Bus topics (root `APK.audio/System/Protocols/aes70`, `src/event.rs`)

| Topic under the root | Payload |
|---|---|
| `ONO/<target>/Method/<method>` | `{v, handle, parameters_len}` |
| `ONO/<emitter>/Event/<event>` | `{v, parameters_len}` |
| `Handle/<handle>/Status/<status>` | `{v, handle, status, parameters_len}` |
| `KeepAlive` | `{v, heartbeat_ms}` |

`v` is `PAYLOAD_VERSION` = 1 (`src/event.rs:15`). The exact set for each captured frame is in `vectors/bus_contract.json`. The runner adds `config`, `status`, `host` and the self test.

## OCP.1 wire (`src/wire/`)

- Header: SyncVal `0x3B`, version u16, PduSize u32, PduType u8, MessageCount u16. A frame is `1 + PduSize` bytes.
- Sent: KeepAlive, `AddSubscription2` (fallback `AddSubscription`) to ONo 4, and `GetModelDescription` for the Device self test (`src/wire/encode.rs`, `constants.rs`).

## `config.ini` `[aes70]` keys

| Key | Default | Use |
|---|---|---|
| `raise` | `on-sighting` | how the plugin is raised |
| `enabled` | `true` | runner switch |
| `host`, `port` | `127.0.0.1`, `50014` | device |
| `idle_timeout_ms` | `30000` | silence limit |
| `keepalive_s` | `10` | heartbeat, 0 turns it off |
| `subscribe_onos` | `1, 100` | objects to subscribe |

A `topic` key moves the root (`src/config.rs:117`).

## Environment variables

`APK_AES70_HOST`, `APK_AES70_PORT` (`src/config.rs:52-56`). The runner reads the broker and telemetry variables.

## Code interface

`Aes70Agent::from_config`, `start`, `session`; `Ocp1Reader::push`; `parse_pdu`; `event_for`; `target`, `configured_topic`. The optional `python` feature gives `aes70_ocp1.OcaParser` (`src/ocp1.rs`).

## Container and standards

`Plugin-AES70`, profile `control`, labels `audio.apk.raise=on-sighting`, `audio.apk.serves=aes70`. AES70 (OCA) and OCP.1 (AES70-3), 2015 and 2018 subscription methods. Dependencies are at `sdk-v2.5`.

## Test vectors and test switch

| Item | Value | Kept at |
|---|---|---|
| `vectors/bus_contract.json` | `{contract, payload_version, retain, cases[{name, frame_hex, says[{topic, payload}]}]}`: the bytes-to-bus contract | `src/event/tests.rs:118` |
| `APK_AES70_REGEN_VECTORS` | when set, the test writes that file again; else the test compares it | `src/event/tests.rs:120` |

## Process

The binary `apk-aes70` compiles in `config.ini` and `agent.toml`. It runs one bridge, `run_aes70_bridge`, on the runner (`src/bin/apk-aes70.rs:32`). The runner arguments are `--help` and `--version`. `APK_PLUGIN_STALL_SECS` ends a pump that stops.

## Log lines and problem records (shared runner)

| Topic | Direction | Retained | Content | Kept by (engine tree) |
|---|---|---|---|---|
| `APK.audio/System/Log/aes70/{level}` | publish | no | contract `LogLine`: every line the runner or `elog!` prints | `DISCOVERY.Engine/SRC/RUNNER/src/report.rs:5`, `:273` |
| `APK.audio/System/Problems/aes70/{key}` | publish, clear | yes | contract `ProblemRecord`: raised while a fault lasts | `DISCOVERY.Engine/SRC/RUNNER/src/report.rs:177`, `:185` |

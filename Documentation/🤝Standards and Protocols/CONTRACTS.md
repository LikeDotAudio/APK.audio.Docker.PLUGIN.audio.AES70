# PLUGIN.AES70 contracts

Paths are under `SRC/`.

## Network

| Item | Value | Kept at |
|---|---|---|
| Device (outbound TCP) | `config.ini` `host:port`, default `127.0.0.1:50014`, with the environment override | `src/config.rs:23-66`, `config.ini:11-12` |
| Telemetry | `GET /status`, `GET /telemetry` on `127.0.0.1:8192`; `APK_TELEMETRY_PORT` moves it, `0` turns it off. A packet is one non-empty TCP read | `agent.toml:16-24`, `src/agent/session.rs:139-143` |
| Listening port for the protocol | none; the plugin dials out only. Host networking comes from the base service | `Docker/docker-compose.yml:41-46`, `DISCOVERY.Engine/Docker/plugin-base.yml:40` |

## Bus topics (root `APK.audio/System/Protocols/aes70`, `src/event.rs`)

| Topic under the root | Payload |
|---|---|
| `ONO/<target>/Method/<method>` | `{v, handle, parameters_len}` |
| `ONO/<emitter>/Event/<event>` | `{v, parameters_len}` |
| `Handle/<handle>/Status/<status>` | `{v, handle, status, parameters_len}` |
| `KeepAlive` | `{v, heartbeat_ms}` |

`v` is `PAYLOAD_VERSION` = 1 (`src/event.rs:15`). Addresses are built at `src/event.rs:36-83`, the prefix is added at `src/bin/apk-aes70.rs:104`, and events go out not retained at QoS 1 (`DISCOVERY.Engine/SRC/RUNNER/src/republish.rs:125`). `<method>` and `<event>` are one decimal number, `level << 16 | index` (`src/wire/pdu.rs:75-77`, `:90-91`). The MQTT client is `Session::new("aes70", "pump")`, capacity 10 (`src/bin/apk-aes70.rs:77`). The exact set for each captured frame is in `vectors/bus_contract.json`. The runner adds `config`, `status`, `host` and the self test.

## OCP.1 wire (`src/wire/`)

- Header: SyncVal `0x3B`, version u16, PduSize u32, PduType u8, MessageCount u16. A frame is `1 + PduSize` bytes.
- Sent: KeepAlive, `AddSubscription2` (fallback `AddSubscription`) to ONo 4, and `GetModelDescription` for the Device self test (`src/wire/encode.rs`, `constants.rs`).
- PduType: 0 Command, 1 CommandRrq, 2 Notification, 3 Response, 4 KeepAlive; any other is refused (`src/wire/pdu.rs:24-33`). ProtocolVersion sent is 1 (`src/wire/encode.rs:43`, `:73`).
- Fixed message headers in bytes: command 17, response 10, notification 23 plus context (`src/wire/constants.rs:19-27`). A KeepAlive body is 2 bytes (seconds) or 4 (milliseconds) (`src/wire/parse.rs:103-122`).
- Subscription: ONo 4, `{3,8}` then `{3,1}`; event `{1,1}` PropertyChanged; delivery Reliable = 1; the old form names subscriber ONo 1055 `{1,1}` (`src/wire/constants.rs:30-46`). A refused handle is retried once (`src/agent/session.rs:147-167`).
- A wrong SyncVal, an undefined PduType or a PduSize under 9 is Malformed and drops the connection; over 1 MiB buffered with no whole frame is Stalled (`src/stream/frame_status.rs:21`, `:48-77`; `src/stream/reader.rs:52-95`).
- No authentication and no TLS: the session is plain TCP (`src/agent/session.rs:74`).

## Reconnect behaviour

`start` returns only when the event channel has no receiver. It reconnects on the shared `broker_backoff` curves (refused: 2 s to 60 s; other: 250 ms to 5 s). Only a session that delivered an event and ended by close or read error resets the curve (`src/agent/supervisor.rs:53-138`). The pump wakes each 5 s to tick the runner watchdog (`src/bin/apk-aes70.rs:26`, `:97-103`).

## Self test

Module `aes70` (`src/self_test.rs:41`). Depth Own: `landing_spots_build`, `config_section_still_names_this_module`, `an_ocp1_command_frame_round_trips_to_its_object_and_method`, `an_ocp1_response_frame_round_trips_to_its_handle_and_status`, `a_frame_whose_sync_byte_is_wrong_is_refused`. Depth Device: `a_live_device_answers_and_this_crate_reads_the_answer`, which opens a TCP session with 2 s timeouts (`src/self_test.rs:56-200`). `self_test_json(depth_word) -> String` is the door to the runner (`:253`).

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

`APK_AES70_HOST`, `APK_AES70_PORT` (`src/config.rs:52-66`; an empty host or an unreadable port is no override; passed by `Docker/docker-compose.yml:58-60`). The base service sets `MQTT_HOST`, `MQTT_PORT` (from `APK_BAREMETAL_MQTT_HOST`/`_PORT`), `APK_MQTT_USERNAME`, `APK_MQTT_PASSWORD`, `APK_NODE`, `APK_IMAGE_REV` (`DISCOVERY.Engine/Docker/plugin-base.yml:54-63`). `APK_BUILD_JOBS` caps the image build (`:30`). The runner also reads `APK_TELEMETRY_PORT` and `APK_PLUGIN_STALL_SECS` (default 120 s).

## Code interface

Public from `src/lib.rs:63-86`: `Aes70Agent` (`new`, `from_config`, `with_idle_timeout`, `with_negotiation`, `session`, `start`), `Session`, `SessionEnd`, `Aes70Event {address, value}`, `PAYLOAD_VERSION`, `Ocp1Reader::{new, buffered, push}`, `ReaderFault`, `frame_status`, `FrameStatus`, `parse_pdu`, `OcaPdu`, `OcaMessage`, `PduType`, `encode_command_rrq`, `encode_keepalive`, `encode_add_subscription`, `encode_add_subscription2`, `configured_target`, `target`, `configured_topic`, `configured_idle_timeout`, `configured_keepalive`, `configured_subscriptions`, `self_test`. `event_for` is internal to the crate (`src/event.rs:36`).

The optional `python` feature builds module `oaaes70core_rs` with class `OcaParser`; `decode(bytes)` returns `None` or `{version, pdu_size, pdu_type, message_count, messages[]}`, each message with a `type` key and its own fields (`src/ocp1.rs:42-136`).

## Container and standards

`Plugin-AES70`, profile `control`, labels `audio.apk.raise=on-sighting`, `audio.apk.serves=aes70`. AES70 (OCA) and OCP.1 (AES70-3), 2015 and 2018 subscription methods. Dependencies are at `sdk-v2.5` (`Cargo.toml:8-9`, `.github/workflows/ci.yml:5`, the shared `plugin-ci.yml`, which gets the caller's secrets).

| Compose item | Value | Kept at |
|---|---|---|
| Project, extension flag | `apk-audio`, `x-apk-plugin: true` | `Docker/docker-compose.yml:10`, `:14` |
| Command | `apk-aes70` | `Docker/docker-compose.yml:39` |
| Labels | `audio.apk.purpose`, `.purpose.what`, `.purpose.why`, `audio.apk.endpoint.1` | `Docker/docker-compose.yml:35-38` |
| Base service | image `apk-plugins:local`, `cap_drop: ALL`, read-only root, tmpfs `/tmp`, healthcheck `apk-plugin-health` each 60 s | `DISCOVERY.Engine/Docker/plugin-base.yml:22-83` |
| Volumes | `apk-audio-logs` at `/logs`, `mac-lookup-cache` at `/var/lib/apkaudio/mac` | `DISCOVERY.Engine/Docker/plugin-base.yml:64-73` |

## Test vectors and test switch

| Item | Value | Kept at |
|---|---|---|
| `vectors/bus_contract.json` | `{contract, payload_version, retain, cases[{name, frame_hex, says[{topic, payload}]}]}`: the bytes-to-bus contract | `src/event/tests.rs:118` |
| `APK_AES70_REGEN_VECTORS` | when set, the test writes that file again; else the test compares it. `payload_version` must be 1 | `src/event/tests.rs:120` |

## Process

The binary `apk-aes70` compiles in `config.ini` and `agent.toml`. It runs one bridge, `run_aes70_bridge`, on the runner (`src/bin/apk-aes70.rs:32`). The runner arguments are `--help` and `--version`. `APK_PLUGIN_STALL_SECS` ends a pump that stops.

## Log lines and problem records (shared runner)

| Topic | Direction | Retained | Content | Kept by (engine tree) |
|---|---|---|---|---|
| `APK.audio/System/Log/aes70/{level}` | publish | no | contract `LogLine`: every line the runner or `elog!` prints | `DISCOVERY.Engine/SRC/RUNNER/src/report.rs:5`, `:273` |
| `APK.audio/System/Problems/aes70/{key}` | publish, clear | yes | contract `ProblemRecord`: raised while a fault lasts | `DISCOVERY.Engine/SRC/RUNNER/src/report.rs:177`, `:185` |

## Audit coverage

Read line by line: every file under `SRC/src/`, `SRC/agent.toml`, `SRC/config.ini`, `SRC/Cargo.toml`, `SRC/vectors/bus_contract.json`, `Docker/docker-compose.yml`, `.github/workflows/ci.yml`. In the engine tree: `Docker/plugin-base.yml`, `Docker/plugin-volumes.yml` and `republish` in `SRC/RUNNER/src/republish.rs`.

Also read: `README.md` and the generated, untracked `SRC/.cargo/config.toml`.

Not read: `SRC/Cargo.lock`, `.gitignore`, the rest of the shared runner (the log and problem rows rest on its file headers and matching lines).

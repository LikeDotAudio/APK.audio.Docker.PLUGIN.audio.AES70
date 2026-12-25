# APK:plugin:AES70

The AES70 bridge — it reads OCP.1 frames from one device over TCP and republishes each message under the crate's configured topic, one container.

| | |
|---|---|
| **Recipe** | `Docker/docker-compose.yml` — no Dockerfile: it runs `apk-aes70` from the shared plugin image built by `PODS/POD.THICK/DISCOVERY.Engine/Docker/Dockerfile` |
| **Source** | `SRC/` (this repository — https://github.com/LikeDotAudio/APK.audio.Docker.PLUGIN.audio.AES70.git) — crate `apkaudio-aes70`, bin `apk-aes70` (under `apk-plugin-runner`); a member of `PODS/POD.THICK/DISCOVERY.Engine/SRC/Cargo.toml`. The `python` feature builds a pyo3 door (`aes70_ocp1`); oaRustCore no longer links it (2026-10-30 audit) |
| **Family / Category** | PLUGINS — control protocol bridge |
| **Profile** | `control`; `DISCOVERY.Engine/Docker/docker-compose.yml` `include:`s this compose file |
| **Talks to** | the broker; the OCP.1 device at `config.ini`'s `host:port` (127.0.0.1:50014), or `APK_AES70_HOST` / `APK_AES70_PORT` |
| **Ports** | none — one outbound TCP client, host networking so `127.0.0.1` still means the host |

Was a pump in `orchestrator/src/services/bridges.rs`. Moved into its own container by PLAN-3316.01 (step 6.4). The bench device it is usually pointed at is `PODS/POD.protocols/PROTOCOL.DEV.AES70`.

**Wiki:** [Documentation/README.md](Documentation/README.md) — principles (with the code that keeps each), architecture, delivery.

## What it does

On every connect the bridge opens the conversation, then reads: it sends a KeepAlive announcing `keepalive_s` (10 s) and re-sends it on that interval, and asks OcaSubscriptionManager (ONo 4) for `AddSubscription2` on the PropertyChanged event of each object in `subscribe_onos` (1, 100), retrying once as the AES70-2015 `AddSubscription` when a device refuses. A device that only talks after negotiation is heard from, and a quiet one answers the KeepAlive inside `idle_timeout_ms`. The Device-depth self test sends one more frame, `encode_command_rrq` (GetModelDescription), to the same `host:port` the bridge dials — the environment override included. Every whole frame read is parsed by the one OCP.1 reader and each message becomes one publish under `<topic>` (`APK.audio/System/Protocols/aes70`):

| Message | Address under `<topic>/` | Payload |
|---|---|---|
| Command | `ONO/<target>/Method/<method>` | `{handle, parameters_len}` |
| Notification | `ONO/<emitter>/Event/<event>` | `{parameters_len}` |
| Response | `Handle/<handle>/Status/<status>` | `{handle, status, parameters_len}` |
| KeepAlive | `KeepAlive` | `{heartbeat_ms}` |

Parameters are counted, not decoded. `apk-plugin-runner` adds the plugin's own `config`, `status`, `host` and self-test topics.

| File | What is in it |
|---|---|
| `SRC/src/wire/` | the ten-byte OCP.1 header (SyncVal `0x3B`, version, PduSize, PduType, MessageCount) and the four message layouts the PduType selects; the writers `encode_command_rrq`, `encode_keepalive`, `encode_add_subscription2`, `encode_add_subscription` |
| `SRC/src/stream/` | `Ocp1Reader` — turns a TCP byte stream into whole frames; `frame_status` tells *short, wait* from *wrong, refuse* |
| `SRC/src/agent/` | `Aes70Agent::start` — a session per connection, reconnecting with `apkaudio_contracts::broker_backoff` pacing for as long as anyone listens; each session opens with a KeepAlive and the subscriptions, re-sends the KeepAlive every `keepalive_s`; a peer silent for `idle_timeout_ms` (30 s) is given up on |
| `SRC/src/event.rs` | `event_for` — the bus address contract above |
| `SRC/src/config.rs` | `configured_target`, `configured_topic`, `configured_idle_timeout`, `configured_keepalive`, `configured_subscriptions` — all read the `config.ini` baked in with `include_str!`; `target()` applies `APK_AES70_HOST` / `APK_AES70_PORT` for the bridge and the self test alike |
| `SRC/src/ocp1.rs` | (feature `python`) `OcaParser.decode(bytes)` over the same `parse_pdu` |
| `SRC/src/self_test.rs` | own-depth checks on captured frames; one Device-depth check that sends GetModelDescription to the device and parses the answer |

## Build and test

```sh
cd PODS/POD.THICK/DISCOVERY.Engine/SRC
cargo test -p apkaudio-aes70            # 46 tests, on captured or third-party frames (src/test_fixtures.rs) + SRC/vectors/bus_contract.json
COMPOSE_PROFILES=control docker compose -f 'PODS/POD.THICK/PLUGINS/PLUGIN.AES70/Docker/docker-compose.yml' up -d --build
```

Checked 2026-10-30: `cargo test -p apkaudio-aes70` — 46 passed.

## Philosophy

- **Fixtures come off the wire, never from the parser.** Every test frame is captured from `aes70_device.py` or produced by the vendored aes70py encoder; a hand-built frame would grade the parser against its own misunderstanding, which is how an eight-byte header passed for a year (`SRC/src/lib.rs` header, `SRC/src/test_fixtures.rs`).
- **One parser.** The Python door calls `parse_pdu`; the copy it used to carry is gone (`SRC/src/ocp1.rs` header).
- **Short is waited on, wrong is refused.** A frame that is not whole yet is held; a frame that can never be one drops the connection rather than hanging it (`SRC/src/stream/frame_status.rs`, `SRC/src/lib.rs`).
- **Keep going on error.** A refused connect, a remote close, a transport error, a reader fault or a silent peer each end one session, and the supervisor reconnects, paced, for as long as the channel has a receiver; a config that cannot parse returns, so the container's restart policy shows it (`SRC/src/agent/supervisor.rs`, `SRC/src/bin/apk-aes70.rs`).
- **One declaration of each fact.** The target, the topic and the idle timeout are read from the crate's own `config.ini`, so the retained config and the live events name one address (`SRC/src/config.rs`; PLAN-796.01, PLAN-836.01).
- **The address is the contract.** `event_for` is a free function so the bus addresses can be asserted without a device (`SRC/src/event.rs`).
- **A Device check that finds nothing says so.** The Device-depth self test fails when no device answers instead of skipping, because the depth was asked for (`SRC/src/self_test.rs`, `device_answers_ocp1`).

---

*© 2026 — Written & Maintained by Anthony P. Kuzub. MIT Licence.*

<!-- wiki:smoke -->
**Smoke test** — ✅ PASS 2/2 since 2026-10-30 14:44 EDT — [results](Documentation/%F0%9F%A7%A9Manual%20and%20Artifacts/SMOKE.md)
<!-- /wiki:smoke -->

## Documentation

- [Manual](Documentation/%F0%9F%A7%A9Manual%20and%20Artifacts/MANUAL.md) (Simplified Technical English, with screenshot)
- [Contracts](Documentation/%F0%9F%A4%9DStandards%20and%20Protocols/CONTRACTS.md)
- [Character](Documentation/%F0%9F%8F%9BPhilosophy/CHARACTER.md)
- [Development ideas](Documentation/%F0%9F%92%A1Notes%20and%20Ideas/DEVELOPMENT-IDEAS.md)

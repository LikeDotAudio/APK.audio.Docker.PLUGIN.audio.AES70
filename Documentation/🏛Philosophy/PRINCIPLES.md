# Principles — PLUGIN.AES70

The rules this bridge keeps, each pointed at the code that keeps it. Ecosystem rules (plugins describe themselves over the bus, unreachable is dead, no hard-coded discovery lists) live in the monorepo's root `Documentation/🏛Philosophy/` and are cited, not copied. The repo [README](../../README.md#philosophy) has the short list.

← [Philosophy](INDEX.md) · [Wiki home](../README.md)

## Kept

| Principle | Where the code keeps it |
|---|---|
| **Fixtures come off the wire, never from the parser.** Every test frame is captured from `aes70_device.py` or encoded by the vendored upstream aes70py; the four writers are asserted byte-for-byte against upstream frames. | `SRC/src/test_fixtures.rs` (provenance block); `SRC/src/wire/encode.rs` tests `our_encoder_reproduces_the_upstream_frame_byte_for_byte`, `the_session_opening_pdus_match_upstream_byte_for_byte` |
| **One parser.** The pyo3 door (`--features python`; oaRustCore stopped linking it in the 2026-10-30 audit) calls the same `parse_pdu`. | `SRC/src/wire/parse.rs:129`; `SRC/src/ocp1.rs` |
| **Short is waited on, wrong is refused.** An incomplete frame is held; one that can never be a frame drops the connection. A buffer past the cap is `Stalled`. | `SRC/src/stream/frame_status.rs:48`; `SRC/src/stream/reader.rs:52` (`push`) |
| **Keep going on error.** Refused connect, remote close, transport error, reader fault and silence each end one session; the supervisor reconnects, paced by `broker_backoff`, for as long as the channel has a receiver. | `SRC/src/agent/supervisor.rs:53` (`start`); `SRC/src/agent/session.rs` (`SessionEnd`) |
| **Silence has a clock.** A connected peer that says nothing for `idle_timeout_ms` ends the session as `Idle`. | `SRC/src/config.rs:157`; `SRC/src/agent/session.rs:72` (`timeout_at`) |
| **Open the conversation the protocol expects.** Each session sends a KeepAlive (`keepalive_s`), re-sends it on that interval, and subscribes to PropertyChanged on each `subscribe_onos` object (AddSubscription2, falling back once to AddSubscription). 10 s against a 30 s idle window is AES70-3's 3·t rule. | `SRC/src/agent/session.rs:72`; `SRC/src/config.rs:84`, `:92`; test `the_shipped_ini_negotiates` |
| **One declaration of each fact.** Target, topic, idle timeout, heartbeat and subscriptions come from the crate's own `config.ini` (compiled in); the environment override is applied in one place, so the bridge and the Device self test aim at one address. | `SRC/src/config.rs:23` (`configured_target`), `:52` (`target`), `:117` (`configured_topic`); `SRC/src/self_test.rs` (`device_answers_ocp1`) |
| **The address is the contract.** `event_for` is a free function, so the bus addresses are asserted without a device. | `SRC/src/event.rs` (`event_for`) |
| **A Device check that finds nothing says so.** The Device-depth self test fails, not skips, when nothing answers. | `SRC/src/self_test.rs` (`device_answers_ocp1`) |
| **A config that cannot parse is a loud exit.** `run_aes70_bridge` returns, the runner exits non-zero, the restart policy shows it. | `SRC/src/bin/apk-aes70.rs` (`run_aes70_bridge`) |
| **Keys declared are keys read.** No `topic_listen` / `topic_publish` / `topic_ignore` in `config.ini`, because the bus ledger renders them as subscriptions and this crate subscribes to nothing. | `SRC/config.ini` (comment block) |

| **The bus contract is data, and versioned.** Every payload says `"v": 1`; the topic + payload list for every captured frame is `SRC/vectors/bus_contract.json`, and a change to either fails a test until the vector is regenerated on purpose. A payload change bumps `PAYLOAD_VERSION` and the crate `version` together (0.2.0 added `v`). | `SRC/src/event.rs` (`PAYLOAD_VERSION`); `SRC/src/event/tests.rs` |
| **CI in step with the dependencies.** The reusable workflow is pinned to the same SDK tag the crate depends on (`plugin-ci.yml@sdk-v2.5`); bump both together. | `.github/workflows/ci.yml`; `SRC/Cargo.toml` |

## Kept by design

- **The build is the pod's, not this repo's.** `Docker/docker-compose.yml` `extends: ../../../DISCOVERY.Engine/Docker/plugin-base.yml` and includes `plugin-volumes.yml` beside it; the crate is built as `members/PLUGIN.AES70` of the DISCOVERY.Engine workspace, whose `[patch]` points the SDK tag at the local runner and contracts. That is the house plugin pattern (`.apk.scripts/plugin_standalone.py` docstring): one image, one lockfile, one base service for every plugin, and a standalone `git archive` still builds against the SDK tag. A copy of the base service here would be the thing that drifts.

## Where the code falls short

- **Parameters are counted, not decoded.** Every event carries `parameters_len`, never the value; a subscriber learns *that* a property changed, not *to what* (`SRC/src/event.rs`).
- **Subscriptions are to fixed object numbers.** `subscribe_onos = 1, 100` is the DeviceManager and the root block; the bridge does not walk the block tree, so a change on a member object is reported only if the device forwards it there.
- **Only the pump ticks.** `run_aes70_bridge` calls `apk_plugin_runner::tick()` on every pass, waking at least every 5 s (`PUMP_WAKE`), so a pump that stops coming round is a stall exit; the reconnect supervisor does not tick, so a supervisor wedged while the pump idles is not caught (`SRC/src/bin/apk-aes70.rs`).
- **Live events are not retained** (`republish` publishes QoS 1, retain false), so a subscriber that arrives late sees nothing until the device next speaks.

# 🔍 Architecture audit — PLUGIN.AES70 (2026-10-30)

Audited against the APK.audio multi-repo architecture standard: coupling, boundaries, duplication, contracts.
← [Audits](INDEX.md) · Improvements: [🛣Roadmap/IMPROVEMENTS.md](../%F0%9F%9B%A3Roadmap/IMPROVEMENTS.md)

## Bounded context
The AES70 (OCA / OCP.1) bridge: one outbound TCP client to one device, parsing OCP.1 frames and republishing each message under `APK.audio/System/Protocols/aes70`. Rust crate `apkaudio-aes70` (~3,100 lines incl. tests), bin `apk-aes70` on `apk-plugin-runner`; optional `python` feature for oaRustCore. Read in full: `SRC/Cargo.toml`, `SRC/config.ini`, `Docker/docker-compose.yml`, `SRC/src/bin/apk-aes70.rs`, `SRC/src/event.rs`; sampled `wire/`, `agent/`, `self_test.rs`, `test_fixtures.rs`.

## Context map
| Talks to | How (topic / endpoint / file / import) | Relationship |
|---|---|---|
| APK.plugin.SDK | `apk-plugin-runner`, `apkaudio-contracts` by git `tag = "sdk-v0.5"` (`SRC/Cargo.toml`); `plugin-ci.yml@sdk-v0.5` (`.github/workflows/ci.yml`) | Shared Kernel (versioned) |
| DISCOVERY.Engine | compose `extends: ../../../DISCOVERY.Engine/Docker/plugin-base.yml` (`Docker/docker-compose.yml:18-19`); built into `apk-plugins:local`; crate is workspace member `members/PLUGIN.AES70` | Customer–Supplier (Engine supplies image, lockfile, base service) |
| OCP.1 device (e.g. PROTOCOL.DEV.AES70) | TCP `config.ini` `host:port` (127.0.0.1:50014) or `APK_AES70_HOST/PORT` | Anti-Corruption Layer (`src/wire/` translates OCP.1) |
| MQTT bus | `<topic>/ONO/<n>/Method/<m>`, `…/Event/<e>`, `Handle/<h>/Status/<s>`, `KeepAlive` (`src/event.rs`); runner's config/status/self-test/`incoming/api` | Published Language |
| oaRustCore | links the crate with `--features python` (`src/ocp1.rs`, `OcaParser`) | Customer–Supplier (this crate supplies) |
| OS bus ledger | reads retained `<topic>/config`; `config.ini` deliberately omits `topic_listen`/`topic_publish` | Conformist |

## Scorecard
| Category | Score (0–3) | Finding |
|---|---|---|
| Coupling & Cohesion | 2 | Runtime coupling only through the bus and SDK tags; build coupling to DISCOVERY.Engine (relative compose `extends`, external workspace + lockfile, no own Dockerfile) — the house plugin pattern, but not standalone. |
| Boundary Integrity | 3 | OCP.1 fully behind `src/wire/` (header, PDU layouts, encoders) and `stream/` (framing); the bus address is one free function `event_for` (`src/event.rs`); payloads are small JSON (`handle`, `parameters_len`), not raw frames. MQTT goes through the runner's `republish`. |
| Duplication Control | 3 | One parser shared by bridge, self test and the Python door (`src/ocp1.rs` "the copy it used to carry is gone"); backoff from `apkaudio_contracts::broker_backoff`; self-test types from contracts. |
| Testing & Contracts | 3 | 46 tests on wire-captured fixtures; `event_for` asserted without a device; the topic + payload list is published as data (`SRC/vectors/bus_contract.json`) for consumers; `configured_topic` pinned to the contract root; CI pinned to `sdk-v0.5`. |
| Change management | 2 | SDK and CI pinned to `sdk-v0.5`; payloads carry `v`, crate bumped to 0.2.0 with the payload change; no git tags yet (publishing them needs the owner). |
Score key: 3 meets the standard · 2 minor gaps · 1 significant gaps · 0 absent / violated.

## Findings
1. **Good — vendor protocol behind an adapter.** `src/wire/{constants,parse,encode,pdu}.rs` own every OCP.1 byte; nothing outside them knows the SyncVal or PDU layout.
2. **Good — address is the contract.** `src/event.rs` `event_for` maps each `OcaMessage` to `address` + JSON value; tests in `src/event/tests.rs` pin it.
3. **Good — fixtures from the wire.** `src/test_fixtures.rs:13-19`: frames from `aes70_device.py` or the vendored aes70py encoder at commit `b01eee8`.
4. **Open — no release tags.** The crate version moves with the payload (0.2.0) but no git tag is published. **Needs owner:** tag and push releases (agents may not publish tags).

Delivered items are recorded in [🌍Publishing/DELIVERY.md](../%F0%9F%8C%8DPublishing/DELIVERY.md#delivered-from-the-2026-10-30-audit).

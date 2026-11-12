# Delivery — PLUGIN.AES70

How it is built, tested and shipped, and where it lands.

← [Publishing](INDEX.md) · [Wiki home](../README.md)

## Build

- **No Dockerfile of its own.** `apk-aes70` is built into the shared plugin image `apk-plugins:local` by `PODS/POD.THICK/DISCOVERY.Engine/Docker/Dockerfile` (`cargo build --release --locked --bins --keep-going` over the `DISCOVERY.Engine/SRC` workspace, which lists `../../PLUGINS/PLUGIN.AES70/SRC` as a member). If the crate fails to compile, its binary becomes a sleeping stub named in `/usr/local/bin/FAILED`.
- The same crate is linked a second time by oaRustCore with `--features python` (the `aes70_ocp1` parser module); nothing in the plugin image turns that feature on.

## Test

By hand, before a push — nothing runs it automatically:

```sh
cd PODS/POD.THICK/DISCOVERY.Engine/SRC
cargo test -p apkaudio-aes70          # 46 tests, incl. the bus-contract vector
cargo check -p apkaudio-aes70 --features python
COMPOSE_PROFILES=control docker compose -f PODS/POD.THICK/PLUGINS/PLUGIN.AES70/Docker/docker-compose.yml config -q
```

On push, `.github/workflows/ci.yml` runs the SDK's `plugin-ci.yml@sdk-v0.9` (pinned to the dependency tag); that workflow copies `sdk/docker/plugin-volumes.yml`, which `sdk-v0.9` carries, so the standalone compose check resolves.

At run time: the runner's self test on `APK.audio/System/Protocols/aes70/outgoing/selftest_run`; the Device depth needs a device at `target()`. `python3 .apk.scripts/smoke.py PODS/POD.THICK/PLUGINS/PLUGIN.AES70` writes [SMOKE.md](../%F0%9F%A7%A9Manual%20and%20Artifacts/SMOKE.md) (pushed? container healthy?).

## Ship

- **Where it lands:** container `Plugin-AES70` in the compose project `apk-audio`, host networking, started by DockTor when a node declares the `control` role; `DISCOVERY.Engine/Docker/docker-compose.yml` `include:`s `Docker/docker-compose.yml`.
- **No port, no volume** beyond the shared log and OUI-cache volumes from `plugin-base.yml`.
- **Live URL:** none. It is reached only through the bus.
- **Source:** pushed with the monorepo's `.apk.scripts/deploy_all.py`.

## Not automated

- The monorepo CI builds and tests nothing here (`.github/workflows/ci.yml` only deploys the website).
- No registry: the image is built on each bench.
- `cargo check --features python` is not part of any routine; the pyo3 door is exercised only when oaRustCore is built, which the NODE.BareMetal image does (its build imports `oaRustCore.aes70_ocp1`).
- Re-capturing the `RSP_*` fixtures after a change to `aes70_device.py` is manual (see `SRC/src/test_fixtures.rs`).

## Delivered 2026-10-31: portable file names (no `:` `|` or case twins)

- The monorepo now checks out on Windows and macOS: no tracked name holds `<>:"|?*`, a trailing dot or space, a device name or a case-only twin. Colon folders became dot folders (the POD.x convention).
- References to the renamed folders updated (`K8.runner.py`). Docs/comments only, no behaviour change.

## Delivered from the 2026-10-30 audit
- **Release tag `aes70-v0.2.0`** — pushed 2026-10-31 with the owner's go-ahead.

- **CI pinned to the SDK tag** — `.github/workflows/ci.yml` now calls `plugin-ci.yml@sdk-v0.5`, the same tag `SRC/Cargo.toml` depends on; the rule "bump both together" is in PRINCIPLES. Verified by reading the workflow; standalone CI of the compose needs the next SDK tag (it carries `plugin-volumes.yml`).
- **Bus-contract fixture + payload version** — every event payload carries `"v": PAYLOAD_VERSION` (1) (`SRC/src/event.rs`); `SRC/vectors/bus_contract.json` lists, for each captured frame, the exact topic and payload the bridge says; `the_bus_contract_vector_is_what_the_bridge_says` pins it. Consumers (bus ledger, OS panels) can read the JSON without linking the crate. `cargo test -p apkaudio-aes70`: 46 passed.
- **`configured_topic` is the contract root of our own section** (handoff from W04 for NODE.BareMetal IMPROVEMENTS #4, PLAN-796.01 plugin half) — test `live_events_go_under_the_contract_protocols_root_of_our_own_section` reads the `[aes70]` section from `SRC/config.ini` and asserts `configured_topic() == topics::protocols("aes70", &[])` and that the pump prefixes with it. Passed.
- **config.ini comment no longer cites another repo's internals** — the `CONTAINER_MODULES … mqtt.rs` reference is replaced by the published rule (`x-apk-plugin: true`; the plugin's runner owns its config/status topics).
- **Version bumped with the payload change** — `apkaudio-aes70` 0.1.0 → 0.2.0 because `v` was added; the policy is in PRINCIPLES. Publishing a git tag is **Needs owner** (still in the audit).
- **One MQTT session constructor** — the bin's `publisher(...)` + hand-spawned `broker_backoff::drain` became `apk_plugin_runner::session::Session::new("aes70", "pump")…spawn_drained()` (unique client id per node and process); the now-unused `rumqttc` dependency is dropped. Standalone builds need the next SDK tag (runner `session` module); the monorepo gets it through the engine `[patch]`.
- **Shared plugin volumes** — the copied `apk-audio-logs` / `mac-lookup-cache` block in `Docker/docker-compose.yml` became `include: ../../../DISCOVERY.Engine/Docker/plugin-volumes.yml`. `docker compose … config -q` passes.
- **Build owned by the pod** — Kept by design: compose `extends` plugin-base.yml and the engine workspace member/`[patch]` are the house plugin pattern (reason in PRINCIPLES "Kept by design").
- **Parameters not decoded** — Kept as a stated scope limit; now guarded: decoding is a payload change that must bump `PAYLOAD_VERSION` (and fails the vector test until regenerated).

The plugin ships in the shared plugin image `apk-plugins:local` (DISCOVERY.Engine) as container `Plugin-AES70`.
- **SDK repinned to `sdk-v0.7`** (a516385) — `SRC/Cargo.toml` takes the runner and contracts, and `.github/workflows/ci.yml` calls `plugin-ci.yml`, at the same tag; it ships `docker/plugin-volumes.yml`, so plugin CI's standalone compose check resolves. Verified 2026-10-31: `git archive HEAD` alone, `cargo test` against GitHub — 46 pass; plugin-ci's compose step reproduced (`plugin-base.yml` + `plugin-volumes.yml` from `sdk-v0.7`, `docker compose config -q`) passes.
- **SDK `sdk-v0.9`** (PLAN-3432.01) — `SRC/Cargo.toml` takes the SDK at `tag = "sdk-v0.9"`; `.github/workflows/ci.yml` calls `plugin-ci.yml@sdk-v0.9`. Verified 2026-10-31: the tree alone (`git archive`, no `.cargo` patch) against GitHub, `cargo test --workspace --locked` in `SRC` — 46 pass; one `apkaudio-contracts` in the lock.

## Delivered 2026-11-11 – 2026-11-12

From this repository's own commits (the commit message is the record):

- pin sdk-v2.4 (ROAD-3731: contracts 2.4.0 published) (`11b1ed1`)
- ROAD-3731: error/warn prints go through apk_plugin_runner::elog! (3 lines) so they reach System/Log/<token>/<level> (`bdfdcb9`)

## Releases
- **Released `2.0.0`, tag `v2.0.0`** (2026-11-01, ROAD-3452, the owner's V2) — on `sdk-v2.0` (contracts 2.0.0); every manifest says 2.0.0; GitHub release `v2.0.0`.

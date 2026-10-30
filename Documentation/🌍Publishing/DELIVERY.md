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
cargo test -p apkaudio-aes70
```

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

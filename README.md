# APK:plugin:AES70

The AES70 bridge — OCP.1 over TCP republished under the crate's configured topic, one container.

| | |
|---|---|
| **Recipe** | `Docker/docker-compose.yml` — no Dockerfile: it runs a binary from the shared plugin image built by `APK:plugins:Build` |
| **Source** | `SRC/` (this repository — https://github.com/LikeDotAudio/APK.audio.Docker.PLUGIN.audio.AES70.git) — bin `apk-aes70`; oaRustCore and the plugin image build it |
| **Profile** | `control` |
| **Talks to** | the broker; the OCP.1 device in `config.ini` (`APK_AES70_HOST` / `APK_AES70_PORT`) |

Was a pump in `orchestrator/src/services/bridges.rs`. Host networking so `127.0.0.1` in `config.ini` still means the host. Moved into its own container by PLAN-3316.01 (step 6.4).

---

*© 2026 — Written & Maintained by Anthony P. Kuzub. MIT Licence.*

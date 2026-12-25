# PLUGIN.AES70 development ideas

Directions that the code and history show. Work items are only in the monorepo `roadmap.htm`; the code cites `ROAD-3535` and `ROAD-3731`.

- **The payload is versioned.** Value decoding is the obvious next shape; it needs a new `PAYLOAD_VERSION` and new vectors.
- **The address is the contract.** `event_for` is a free function so that any consumer can check it without a device.
- **The device's KeepAlive can set the deadline.** A comment in `config.rs` names that as a later step; today `idle_timeout_ms` is a fixed floor.
- **Plugins left the node.** The bridge was part of the orchestrator and is now its own container; the node talks to it over the bus.

# PLUGIN.AES70 character

## What it cares about

It does not trust its own parser to test itself. Each frame in the tests comes from a device or from a third-party encoder.

## Its voice

- "A TCP READ IS NOT A FRAME, IN EITHER DIRECTION." (`SRC/src/lib.rs`).
- "Do not add a frame to that file that was written by hand to match this parser." (`SRC/src/lib.rs`).
- "EVERY VARIANT IS A REASON TO RECONNECT, never a reason to stop" (`SRC/src/agent/session.rs`).
- "IT REPORTS NOTHING IT CAN RETURN." (`SRC/src/agent/session.rs`).
- A log line: `🔊 [AES70 AGENT] Connected to <address>`.

## Scars

| Scar | Rule that came from it |
|---|---|
| The parser read an eight-byte header and its tests agreed with it for a year. | Fixtures come off the wire. |
| Two copies of `parse_pdu` were wrong in the same way. | One parser. |
| Three different endings were printed and returned as success. | Each ending is a value, `SessionEnd`. |
| A silent peer held the session open for ever. | A read deadline, `idle_timeout_ms`. |
| A device spoke only after negotiation and was dropped each 30 s. | The session opens with a KeepAlive and subscriptions. |

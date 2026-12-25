# PLUGIN.AES70 manual

This manual uses ASD-STE100 Simplified Technical English.

## Purpose

The plugin reads OCP.1 (AES70 over TCP) from one device. It publishes each message on the MQTT bus.

## Before you start

- You must have an AES70 device that accepts TCP connections.
- You must have the APK.audio monorepo, Docker and a running broker.
- Know the address and port of the device. The default is `127.0.0.1:50014`.

## Start the plugin

1. Go to the repository root.
2. To use another device, set `APK_AES70_HOST` and `APK_AES70_PORT`.
3. Run `COMPOSE_PROFILES=control docker compose -f PODS/POD.THICK/PLUGINS/PLUGIN.AES70/Docker/docker-compose.yml up -d --build`.
4. Run `docker logs Plugin-AES70`.
5. Find the line that starts with `Connected to`.

## Operate the plugin

1. Subscribe to `APK.audio/System/Protocols/aes70/#` on the broker.
2. Change a value on the device.
3. Read the event that arrives.

The plugin does not send values to the device. It sends a KeepAlive and the subscription requests only.

## The messages

The plugin has no screen. The picture shows the topics and payloads for the captured test frames.

![Topics and payloads for each captured OCP.1 frame](../%F0%9F%93%B8Shots/bus-contract.png)

*Output of a command that prints `SRC/vectors/bus_contract.json`.*

## Troubleshooting

| Problem | Cause | Action |
|---|---|---|
| The log repeats a connect error. | The device is off, or the address is wrong. | Check `APK_AES70_HOST` and `APK_AES70_PORT`. |
| The session ends after 30 s. | The device is silent. | Check that the device answers the KeepAlive. |
| You see no events. | The object is not in the subscription list. | Add its number to `subscribe_onos` and rebuild. |
| You see the event but no value. | Parameters are counted, not decoded. | Read the value from the device. |
| The container stops at once. | The configuration does not parse. | Correct `config.ini` and rebuild. |

## Limits

- One device for each container.
- Events are not retained. A late subscriber gets nothing until the device speaks.
- The plugin does not walk the object tree.

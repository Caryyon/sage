# Obsidian gateway: technical specification

## Purpose

Obsidian is the LoRa-to-internet gateway that every field product reports through. Probes,
radars and classroom sensors talk LoRa to the nearest Obsidian unit, which forwards their
messages to our ingest service over Ethernet or LTE. One gateway typically serves a farm, a
school or a stretch of river.

Obsidian is led by Rafael Quintero-Nash. The gateway team is three engineers plus a share of
the firmware group, and it also owns the network server that de-duplicates messages heard by
more than one gateway.

## Radio

- 8 receive channels, 1 transmit channel, EU868 band.
- Range up to 8 km line of sight; 1 to 2 km in town.
- External N-type antenna connector; the standard antenna is a 3 dBi fibreglass whip.

## Backhaul

Ethernet is preferred. LTE is used where there is no wired network, with a data budget of
about 150 MB a month per gateway. If both links are down, the gateway buffers up to seven
days of messages and sends them when a link returns.

## Management

The admin console listens on port 7443 and is reachable only from the management VPN.
Telemetry goes out over MQTT on port 8883. SSH is disabled in production images; support
staff use the console's diagnostics page instead.

## Power

Power over Ethernet (802.3at) or a 12 V input. Typical draw is 6 W. A supercapacitor gives
the gateway enough time to write its buffer to flash when power is lost.

## Security

Each gateway has a device certificate issued by our internal certificate authority. Device
certificates are valid for 13 months and are renewed automatically 30 days before expiry,
provided the gateway can reach the certificate service. The renewal path was rewritten in
version 4.1 after the October incident.

## Enclosure and installation

IP67 aluminium housing, 2.1 kg, pole or wall mount. Operating range −30 °C to +55 °C.
Obsidian units are shipped to customers by Hoxley Freight from the Calder Wick warehouse,
pre-configured, so installation is mounting, cabling and a single pairing step in the app.

## Versions

- 3.x: the original fleet, still the majority of installed units.
- 4.x: certificate renewal rewrite, LTE fallback improvements, lower idle draw.

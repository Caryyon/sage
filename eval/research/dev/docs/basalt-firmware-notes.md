# Basalt: firmware platform notes

## What Basalt is

Basalt is Priya Venkataraman's project: the shared firmware platform that every device we
make runs on. Soil probes, river radars, classroom sensors and gateways all boot the same
Basalt core and add their own application on top. Basalt owns the bootloader, over-the-air
(OTA) updates, update signing, the device health report and the power-management library.

The point of one platform is that a fix lands everywhere at once. Before Basalt, each
product had its own update mechanism, and the classroom sensors once went fourteen months
without a security patch because nobody owned their updater.

## Where the work happens

The Basalt team sits in the Tallinn office. Stand-up is at 09:30 Tallinn time, which is
07:30 in Calder Wick, so people at headquarters usually join the Thursday demo instead.
Code review needs one approval from someone in Tallinn and one from the product that
consumes the change.

## Hardware targets

Basalt targets the rev-C boards made by Arvola Circuits. Rev-B boards are still supported
for security fixes but get no new features. Every board carries a secure element that
stores the device key; the key never leaves it.

## OTA updates

- A/B partitions: the new image is written to the idle slot and only marked good after the
  device reports healthy for ten minutes.
- Staged rollout: 1% of devices, then 10%, then everyone, over at least 72 hours.
- Images are signed with ed25519 keys held in the hardware security module at Calder Wick.
- A device that fails three boots in a row falls back to the previous slot on its own.

## Release train

Basalt releases monthly, on the second Wednesday. Version numbers are year.month.patch, so
the November release is 2026.11.0. Products may skip a release but not two in a row.

## Device health report

Every device sends a small health record once a day: battery voltage, uptime, reset reason,
radio signal strength and free flash. The dashboard flags any device whose battery voltage
falls faster than its model predicts, which has caught two bad batches of cells before they
reached customers.

## Known gaps

- No delta updates yet; a full image is about 380 KB.
- The health record has no field for enclosure temperature, which the river radar wants.
- Documentation for product teams is thin; a "Basalt for product engineers" guide is
  planned for Q1.

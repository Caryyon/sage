# Feldspar: river-level radar

## What it is

Feldspar is a non-contact radar sensor that bolts to a bridge or a bracket over a river and
measures the distance down to the water surface. From that distance we derive the river
level, and from a sequence of levels the rate of rise. It is solar powered and sends a
reading every five minutes, or every minute while the level is climbing quickly.

Because nothing touches the water, there is no stilling well to dig and nothing for debris
to snag on during a flood. That is the whole selling point compared with pressure
transducers, which work well until a storm bends them or buries them in silt.

## Who

Oona Haverkamp leads Feldspar. She came to us from a hydrographic survey company and still
writes most of the signal-processing code herself. Two engineers work with her full time,
and the firmware group helps with updates and power management.

## Customers

Feldspar's launch customer is the Vale of Tarrow Water Board, which has ordered sixty units
for its upland catchments. Two other water companies are evaluating the sensor on a
three-month loan, and a flood-warning charity in Cumbria has asked for a quote.

The water board wants the readings in its own telemetry system as well as in our
dashboard, so the first release includes an export in the format their control room
already uses.

## Field trials

All field trials for Feldspar take place at the Skarvøy field station, on the north shore.
The station sits next to a tidal channel and a small river, so one site gives us both fresh
water and salt spray. Winter is the hard case: ice on the radome, low sun, and
freeze-thaw cycles in the mounting bolts. Every unit spends at least six weeks there before
it ships.

## Pricing

The list price is £1,450 per unit, including the mounting bracket and a two-year data plan.
Orders above fifty units get a volume discount agreed case by case. Installation is
normally done by the customer's own field staff after a half-day training session.

## Status, November 2026

- Firmware 1.8 in trials; 1.9 adds the faster interval during rapid rises.
- First production batch of sixty built and tested; deliveries start in January.
- Open issue: the solar panel bracket loosens on bridges with heavy lorry traffic.
  A stiffer bracket is on order.

# Project Garnet: Charter

Version 1.3, approved by the product council on 2 September 2026.

## Summary

Garnet is a low-cost soil-moisture probe for small and mid-sized farms. A probe is pushed
into the ground, measures volumetric water content at three depths (10, 20 and 30 cm) and
reports every half hour over the farm's radio gateway. Growers see the readings on their
phone and get a nudge when a field is drying out faster than the forecast expects.

The commercial bet is simple: irrigation is the largest variable cost on most of the farms
we interviewed, and almost none of them measure soil water directly. They irrigate by habit
and by the calendar. A probe that costs less than a tank of diesel and lasts three seasons
should pay for itself in the first dry month.

## People

Project Garnet is led by Teodor Malik, who joined from the agronomy side of the business.
The core team is four people: two hardware engineers on loan from the lab, one firmware
developer, and an agronomist who spends half her week with growers. Teodor answers to the
CTO for budget and to the product council for scope. Weekly check-ins are on Thursday
mornings, and the decision log lives in the shared drive under `garnet/decisions`.

## Why now

Three things changed this year. Capacitive sensing elements dropped in price by roughly a
third. Our radio gateways are already installed on many of the farms we want to reach, so a
grower doesn't need new infrastructure. And two regional grant schemes now pay part of the
cost of water-saving equipment, which shortens the sales conversation considerably.

## Pilot

The pilot runs at Hallgarth Farms Cooperative near Linthorpe, across 40 hectares of
grazing and barley. Thirty probes will be installed in the first wave, spread over fields
with different soils, so that we see clay, loam and the sandy strip along the beck.

The pilot starts on 3 March 2027 and lasts one full growing season. We will report to the
cooperative's members at the end of each month.

Success criteria for the pilot:

- at least 90% of scheduled readings arrive at the server;
- at least two thirds of participating growers open the app twice a week or more;
- at least one documented irrigation decision is changed by the data;
- no probe needs a site visit more than once in the season.

## Budget

The charter budget is £96,000 over 18 months, of which £38,000 is hardware for the pilot
and the rest is people time. Spend above 10% of any line goes back to the product council.

## Probe specification (target)

- Measurement: capacitive, three depths, ±3% volumetric water content after calibration.
- Interval: every 30 minutes, every 10 minutes after rainfall.
- Power: two AA-size primary lithium cells, three years of life at the default interval.
- Body: UV-stabilised polycarbonate tube, 45 cm, with a stainless tip.
- Radio: LoRa through the farm's existing gateway; no SIM card in the probe.
- Weight: under 400 g, so one person can carry a crate of twelve.

## Risks

1. Calibration drift in heavy clay. Mitigation: a calibration session with the
   cooperative's agronomist in week 2 of the pilot.
2. Probes struck by machinery. Mitigation: bright caps and GPS positions in the app.
3. Growers ignoring nudges. Mitigation: weekly summary instead of daily alerts if
   engagement drops.

## Out of scope

Irrigation control (valves, pumps), yield prediction, and anything that needs a camera.
Those may come later; the charter is about trustworthy water readings first.

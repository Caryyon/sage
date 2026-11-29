# Project Ptarmigan: Customer Events Pipeline

Status: in delivery
Sponsor: Data Platform group, Corvane Systems
Charter approved: 6 March 2026

## Summary

Ptarmigan replaces the nightly CSV exports that marketing and finance have relied on since 2019 with a streaming pipeline for customer events. Clicks, sign-ups, plan changes and cancellations are captured as they happen, validated against a schema registry, and made queryable within five minutes instead of the next morning.

The project is expected to retire four legacy export jobs and roughly 11,000 lines of shell scripts that nobody on the current team wrote.

## Team

- Project manager: Maria Lindqvist
- Technical lead: Tomas Brennan
- Data engineers: Aisha Rahimi, Colm O'Driscoll
- Analytics liaison: Benedikt Saar (finance analytics)
- Executive sponsor: Hollis Grant, VP Data

Maria Lindqvist runs the fortnightly steering meeting on Thursdays and owns the risk register. Technical decisions are recorded as ADRs in the ptarmigan-docs repository and approved by Tomas Brennan.

## Goals

1. Make customer events available for analysis within five minutes of the event.
2. Retire the legacy exports by the end of Q2 2027.
3. Cut the monthly cost of the reporting warehouse by at least 20 percent.
4. Give finance a single, reconciled source for subscription revenue.

Non-goals: real-time personalisation, and anything that requires event data to leave the EU region.

## Architecture

### Ingestion

Producers publish events to the Kafka topic cust-events-v3, which has 48 partitions keyed by customer ID. Each event must carry a schema version; the ingestion workers reject anything that does not match a registered schema and send it to the dead-letter topic cust-events-dlq.

### Processing

A Flink job deduplicates events using a ten-minute window and enriches them with plan and region data. The job checkpoints to object storage every 45 seconds.

### Storage

Validated events are written as Parquet files to the bucket ptarmigan-raw-eu, partitioned by event date. Raw files are retained for 400 days. Curated tables in the warehouse are rebuilt hourly from the raw layer.

### Query API

A small read API serves aggregated metrics to internal dashboards. It is deliberately limited: no row-level customer data, and a maximum of 10,000 rows per response.

## Deployment

### Staging

The Ptarmigan query API listens on port 7310 in staging, and the Flink dashboard is exposed on port 7320. Staging consumes a sampled copy of production traffic, about 2 percent of events, with customer identifiers replaced by hashes.

### Production

In production the query API listens on port 7410. Production changes are rolled out region by region, starting with the smaller Dublin deployment and moving to Frankfurt after 24 hours without alerts. Flink job upgrades require a savepoint taken no more than 15 minutes before the deploy.

## Milestones

- M1, schema registry live: completed 22 May 2026.
- M2, Flink processing in staging: completed 14 August 2026.
- M3, production ingestion for web events: planned for 19 January 2027.
- M4, finance revenue tables signed off: planned for 30 April 2027.
- M5, legacy exports switched off: planned for 25 June 2027.

M3 slipped by six weeks from its original date because the mobile team's SDK upgrade was delayed.

## Risks

### Schema drift

Product teams sometimes add fields without registering a new schema version. Mitigation: the ingestion workers reject unregistered changes, and a weekly report lists the top rejecting producers.

### Vendor lock-in

The managed Flink offering we use has no direct equivalent at our second cloud provider. We have accepted this risk for now; the job code avoids provider-specific connectors so that a move would take weeks rather than months.

### Key person dependency

Only one engineer currently understands the legacy export scripts. Colm O'Driscoll is documenting them, with a target of finishing before the end of February 2027.

## Budget

The approved budget is EUR 284,000 for the 2026 and 2027 financial years, of which EUR 61,000 is set aside for cloud costs during the parallel-run period. Spending above 10 percent of any budget line needs approval from the executive sponsor.

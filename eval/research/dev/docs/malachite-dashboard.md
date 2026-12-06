# Malachite dashboard: README

## What it is

Malachite is our analytics dashboard: the web application customers log into to see their
devices, readings and alerts. It also hosts the internal views that support and field
operations use. Mei-Lin Thorsby leads Malachite, and the data team of five builds both the
dashboard and the pipelines behind it.

## Data flow

1. Devices report through gateways to the ingest service.
2. Readings land in a time-series store, partitioned by customer.
3. Hourly jobs compute derived values: rate of rise for river levels, soil water deficit,
   classroom ventilation scores.
4. The dashboard reads from the store and the derived tables.

The dashboard refreshes every 15 minutes. Alerts don't wait for a refresh: they are pushed
as soon as the ingest service sees a reading that crosses a threshold.

## Retention and hosting

Raw readings are kept for three years, hourly aggregates for ten. Everything is hosted in
the Frankfurt region of our cloud provider, with nightly backups to a second region.
Customers can export their own data at any time as CSV or Parquet.

## Users and roles

- Viewer: sees dashboards and alerts.
- Operator: can acknowledge alerts and edit thresholds.
- Admin: manages users and integrations.

Single sign-on is available for customers with more than twenty users. The water board uses
it; the schools trust logs in with ordinary accounts.

## Integrations

- Export to a customer's telemetry system (used by the water board).
- Webhooks for alerts.
- A read-only API for researchers, rate limited to 60 requests per minute.

## Development

The front end is TypeScript; the pipelines are Python and SQL. Feature flags live in the
config service, and every change ships behind one. The data team demos on alternate
Wednesdays and publishes release notes for each minor version.

## Roadmap

- Shared views: one link a customer can send to a colleague without an account.
- Seasonal comparison charts for soil moisture.
- Better mobile layout for alert acknowledgement in the field.

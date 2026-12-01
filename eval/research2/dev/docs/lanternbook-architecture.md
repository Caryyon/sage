# Lanternbook architecture overview

Lanternbook is Pellucid's booking system for clubs, venues and community halls. This page is for new developers; the runbook covers day-to-day operations.

## Components

- **Web app**: server-rendered pages plus a little JavaScript for the calendar view.
- **API**: the same codebase, exposed to customers' own websites and to the mobile app.
- **Workers**: send reminder emails and text messages, generate invoices and sync calendars.
- **Database**: production runs on PostgreSQL 15, with one read replica.

## Queues

The worker pool reads jobs from Redis on port 6380. Reminder jobs are scheduled 24 hours and 2 hours before each booking. Failed jobs are retried three times, then parked for a human to look at in the admin dashboard.

## Versions

Production runs Lanternbook 5.3. The mobile app is released separately and is at version 2.8 on both iOS and Android.

## Local development

Clone the monorepo, run the setup script and you will get a seeded database with three fake clubs. Never copy production data to a laptop.

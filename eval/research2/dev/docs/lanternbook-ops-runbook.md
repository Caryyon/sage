# Lanternbook operations runbook

Owner: platform team, Pellucid Ltd. Last reviewed 8 January 2027. This page covers the day-to-day running of the hosted service; the API guide covers what customers see.

## Admin dashboard

The admin dashboard is served on port 9090 and is only reachable over the office VPN. Use it to inspect queues, replay failed webhooks and switch maintenance mode on or off. Do not share dashboard screenshots outside the company: they show customer names.

## Backups

Nightly backups start at 01:30 and are copied to the Ardley data centre. A backup that has not finished by 04:00 raises a warning in the ops channel. Restores are tested on the first Monday of every month by whoever is on call that week.

## Paging

The on-call engineer must acknowledge a page within 15 minutes. If nobody acknowledges, the page escalates to Marisol Quarterman, the CTO. Out of hours, call the bridge line rather than sending chat messages, and write up anything that woke you in the incident log the next morning.

## Certificates

TLS certificates are renewed automatically 30 days before they run out. Since the February outage, a second check runs every Sunday and opens a ticket for anything due to lapse within three weeks.

## Deploys

Deploys go out on Tuesdays and Thursdays before 15:00, never on Fridays. Every deploy needs a green build and a second pair of eyes on the change. Roll back first and investigate afterwards.

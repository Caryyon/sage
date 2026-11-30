# Kestrel Payments Gateway: Operations Runbook

Owner: Payments Platform team, Corvane Systems
Last reviewed: 14 August 2026 by Maria Okafor
Document ID: RB-PAY-007

## 1. Overview

Kestrel is the internal gateway that sits between Corvane's checkout services and the three external card processors we use: Ardent Pay, Northline Clearing and Sabre Merchant Services. It normalises authorisation requests into a single internal format, asks the Wren fraud service for a risk score, routes each request to a processor, and writes every outcome to the ledger.

On a normal weekday Kestrel handles roughly 1.8 million authorisations. The highest sustained load on record was 410 requests per second, reached during the Black Friday sale on 28 November 2025. Capacity planning assumes we can absorb twice that figure without adding nodes.

This runbook is for on-call engineers. It assumes you have access to the production cluster, the release dashboard and the payments incident channel.

## 2. Architecture

### 2.1 Components

Kestrel is made of four deployable pieces:

- kestrel-api: the stateless HTTP front end, written in Go. Production runs six replicas spread across two availability zones.
- kestrel-router: picks a processor for each request based on the card's BIN range, the merchant's contract and the live health score of each processor.
- kestrel-settler: a nightly batch job that reconciles captured payments against processor settlement files. It starts at 02:15 UTC and normally finishes within forty minutes.
- kestrel-console: the internal admin UI used by the support team to look up transactions and issue manual refunds.

### 2.2 Data stores

The ledger is a PostgreSQL 15.4 database named kestrel_ledger on the shared cluster pg-pay-03. Writes go to the primary in eu-west; two synchronous replicas serve the console's read traffic.

Idempotency keys are kept in Redis for 36 hours, after which a retried request with the same key is treated as brand new. Processor health scores are also cached in Redis but expire after 90 seconds.

### 2.3 Fraud scoring

Every authorisation calls the Wren service with a hard timeout of 120 milliseconds. If Wren does not answer in time, the request proceeds with a neutral score of 50 and is flagged for asynchronous review. Requests scoring above 85 are declined before they reach a processor.

## 3. Deployment

Kestrel is deployed with the standard Corvane pipeline. Container images are built by the CI job kestrel-build and tagged with the short commit hash.

### 3.1 Staging

Staging runs in the pay-stg namespace. In staging the Kestrel API listens on port 8441 and the admin console on port 8451. Every merge to the main branch is deployed to staging automatically, and the synthetic checkout suite runs against it within ten minutes.

Staging talks to the processors' sandbox environments only. Never point staging at a live processor endpoint, even briefly.

### 3.2 Production

Production deploys are manual and need two approvals in the release channel, at least one from a senior engineer on the Payments Platform team. In production the Kestrel API listens on port 9441, behind the edge load balancer, and the admin console on port 9451, reachable only from the corporate VPN.

A production release starts as a canary that receives 5 percent of traffic for 20 minutes. The canary is promoted only if its error rate stays below 0.4 percent and its p99 latency is within 10 percent of the current release.

### 3.3 Deploy freeze

There are no production deploys between 20 November and 2 December, covering the Black Friday and Cyber Monday period. Emergency fixes during the freeze need sign-off from the Director of Engineering.

## 4. Monitoring

The main dashboard is "Kestrel / Golden Signals". It shows request rate, error rate, p50 and p99 latency, and decline rate per processor.

Alerts that page the on-call engineer:

- p99 latency above 850 ms for five consecutive minutes.
- Overall decline rate above 12 percent for ten minutes.
- Any processor health score below 0.6 for three minutes.
- The nightly settler job not finished by 04:00 UTC.

Lower-priority alerts go to the team channel only, for example when the Redis memory usage passes 75 percent.

## 5. Incident response

### 5.1 Severity levels

SEV1 means customers cannot pay at all, or money is being moved incorrectly. SEV2 means a single processor is down or degraded and traffic has failed over. SEV3 covers anything else that affects the console or internal reporting but not live payments.

For a SEV1, declare the incident in the payments incident channel within five minutes, page the incident commander rota, and post a customer-facing status update every 30 minutes.

### 5.2 Processor outage

The router marks a processor unhealthy after three consecutive timeouts or when its health score drops below 0.6. Traffic then fails over to the next processor allowed by the merchant's contract. Some merchants are contracted to Sabre Merchant Services only; their payments will fail during a Sabre outage and there is nothing the router can do about it.

To force a failover by hand, set the processor's weight to zero in the router config map and wait for the next config reload, which happens every 60 seconds.

### 5.3 Ledger lag

If the console shows transactions that the ledger has not yet recorded, check replication lag on pg-pay-03. A lag above 30 seconds should be escalated to the database on-call.

## 6. Rollback

Pick the previous green build from the release dashboard and redeploy it with the skip-canary option enabled. Expect the whole procedure to take about seven minutes from approval to full traffic. Do not roll back database migrations as part of this; migrations are written to be backward compatible for one release, so the old build will run against the new schema.

After the old build is serving, open a follow-up ticket and attach the error-rate graph from the failed release.

## 7. On-call and contacts

The primary on-call rotation hands over on Mondays at 10:00 local time. The secondary is the previous week's primary.

Escalation path: first Maria Okafor, engineering manager for Payments Platform; then Desmond Achterberg, Director of Engineering.

Processor support contacts:

- Ardent Pay: 24-hour support desk, quote merchant reference ARD-55102.
- Northline Clearing: open a ticket in their partner portal; urgent issues by phone after a ticket exists.
- Sabre Merchant Services: email escalation only, response target four hours.

# Lanternbook API: guide for customers' developers

The Lanternbook API lets a club or venue show its availability on its own website, take bookings from its own app, or export bookings to an accounting package.

## Endpoints

The production API listens on port 8443 behind the load balancer. Use HTTPS only; plain HTTP requests are refused rather than redirected. Every request needs an API key, which an administrator can create under Settings, Integrations.

## Limits

Each key may make 600 requests a minute. Bulk exports are limited to one running export per account. If you hit a limit, the response tells you how many seconds to wait.

## Webhooks

Lanternbook can call your server when a booking is made, changed or cancelled. Webhook calls are signed; check the signature before trusting the body.

## Who to ask

Questions about the data model go to Maren Vardakis, the product manager for Lanternbook. Bug reports go to the support inbox, with the request ID from the response headers.

---
title: Heron Deployment Guide
owner: platform-team
tags: [deploy, heron]
---

# Heron Deployment Guide

Heron is the internal job scheduler. This guide covers how to ship it.

## Environments

Heron runs in two environments. Both are managed by the platform team.

### Staging

Staging listens on port **7311** and deploys automatically from the `main` branch.
See the [dashboard](https://dash.example.internal/heron) for the current build.

### Production

Production listens on port 7411. Deploys need an approved change ticket.

| Setting | Staging | Production |
|---------|---------|------------|
| Port | 7311 | 7411 |
| Replicas | 2 | 6 |

## Rollback

1. Pause the scheduler queue.
2. Run the rollback script:

   ```sh
   heronctl rollback --to previous
   heronctl status
   ```

3. Resume the queue.

> Expect the whole procedure to take about four minutes.

![Rollback flow diagram](rollback.png)

- Owners
  - Primary: Ines Valdivia
  - Backup: Tomasz Orlik

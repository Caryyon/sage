# Incident review: API outage on 3 February 2027

**Summary.** For part of the morning of 3 February, customers could not reach the Lanternbook API or the mobile app. The cause was an expired TLS certificate on the load balancer: the automatic renewal had been failing silently since a DNS change in December.

**Timeline.**

- 06:04 First failed health checks.
- 06:12 Kip spotted the expired certificate while looking into an unrelated alert, and declared an incident.
- 06:31 A new certificate was issued by hand.
- 06:51 Traffic back to normal.

**Impact.** The outage lasted 47 minutes and affected about 1,900 bookings, mostly reminder texts that went out late. No data was lost.

**What we are changing.**

1. A weekly check for certificates that expire within 21 days (owner: platform team).
2. Alerts for failed renewals go to the on-call phone, not just email.
3. The status page will be updated within 10 minutes of an incident being declared.

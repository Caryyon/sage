# Malachite 2.4: release notes

- Dashboards now refresh every 5 minutes, after the move to the new time-series cluster.
  Alerts are still pushed immediately and are unaffected.
- Shared views: a customer can send a read-only link that expires after 30 days.
- Seasonal comparison charts for soil moisture (this year against last year).
- Fixed: alert acknowledgement buttons were too small on phones.
- Fixed: CSV exports used the server's time zone instead of the customer's.

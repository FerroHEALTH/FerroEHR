- FerroEHR takes `ferrohealth-smart` 0.41.3, `ferrohealth-telemetry` 0.6.3,
  `ferrobridge-term` 0.34.1 and `ihe-iti` 0.38.1. The token check reads no
  segment of a bearer token into a JSON value before its signature is
  checked, and refuses a segment longer than 16 KiB before decoding it. The
  JSON and text console joins the lines queued when its writer wakes into one
  write, with line order and the drain at shutdown unchanged. `ihe-atna` and
  `ehds-logging` stay at 0.43.0, the line `ihe-iti` 0.38.1 builds on.
  Configuration and the REST surface are unchanged.

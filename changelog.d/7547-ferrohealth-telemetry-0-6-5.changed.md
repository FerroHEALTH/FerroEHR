- `ferrohealth-telemetry` 0.6.5: under the `json` console with no OTLP export the
  server opens no span per request, so a request and every database row stream
  polled under it enter and exit none. The request line and, with
  `[telemetry.otlp]` set, the exported request span are unchanged.

- The `unverified_database` refusal under `deployment.profile = "production"`
  lists each database URL in the words of the family's shared transport rule
  from `ferrohealth-config` 0.5.2, which names the key, the `sslmode` and the
  `verify-full` rule. A URL that names no `sslmode` is reported as naming
  none, where it was reported as `prefer`, and the posture document's
  `unverified_databases` entry gives its `mode` as `null`.
  `UnverifiedDatabase` carries that shared `TransportError` as its source and
  adds only FerroEHR's profile and how the gap is accepted.

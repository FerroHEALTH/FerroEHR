- The SQLite findings CVE-2026-161338 and CVE-2026-161339 are `not_affected` in
  the `ferroehr-postgres` image: both are in the FTS5 extension of
  `libsqlite3-0`, and nothing the image runs loads that library. The judgements
  are in `security/vex/postgres-os.openvex.json`.

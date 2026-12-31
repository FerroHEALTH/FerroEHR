- The SQLite findings CVE-2026-162442 and CVE-2026-162672 are `not_affected` in
  the `ferroehr-postgres` image: only `liblastlog2` links `libsqlite3-0` there, and
  nothing the image runs loads that library. The judgements are in
  `security/vex/postgres-os.openvex.json`.

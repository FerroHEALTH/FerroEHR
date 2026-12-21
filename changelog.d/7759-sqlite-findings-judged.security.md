- The thirteen SQLite findings Debian has not fixed for trixie
  (CVE-2026-154739 to CVE-2026-154742 and CVE-2026-156327 to
  CVE-2026-156335) are `not_affected` in the `ferroehr-postgres` image: ten
  are in code only SQL text or a database file reaches, and in that image
  SQLite is linked only by liblastlog2, which only `lslogins` names and
  nothing runs; the other three are in the SHA1 extension, the shell's query
  result formatter and a compile option, none of which the library carries.
  The judgements are in `security/vex/postgres-os.openvex.json`.

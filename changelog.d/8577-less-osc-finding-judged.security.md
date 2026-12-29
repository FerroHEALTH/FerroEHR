- The less finding CVE-2026-158802 is `not_affected` in the `ferroehr-postgres`
  image: the overflow came in with less 669, and the image carries Debian's
  668-1, which does not hold that code. The judgement is in
  `security/vex/postgres-os.openvex.json`.

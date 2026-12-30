- The OpenSSL findings CVE-2026-72896, CVE-2026-107495, CVE-2026-133887 and
  CVE-2026-136763 of 29 December are `not_affected` in the three images: the
  server and the viewer load no OpenSSL, and nothing the `ferroehr-postgres`
  image runs uses a CCM cipher apart from TLS, X9.31 padding or the GOST engine.
  The judgements are in `security/vex/ferroehr-os.openvex.json` and
  `security/vex/postgres-os.openvex.json`.

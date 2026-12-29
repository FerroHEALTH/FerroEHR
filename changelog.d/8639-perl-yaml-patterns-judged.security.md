- The Perl findings CVE-2026-147836 and CVE-2026-147837 are `not_affected` in
  the `ferroehr-postgres` image: both are slow patterns in
  `CPAN::Meta::YAML`, which only the CPAN and test toolchain loads, and nothing
  in the image runs it. The judgements are in
  `security/vex/postgres-os.openvex.json`.

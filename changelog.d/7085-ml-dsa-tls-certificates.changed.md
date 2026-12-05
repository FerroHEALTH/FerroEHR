- TLS certificate authentication with ML-DSA certificates (RFC 9881) is
  held by tests: the REST listener presents an ML-DSA certificate and admits
  an ML-DSA client certificate, the ITI-20 syslog connection and the
  outbound integration client verify an ML-DSA chain to their trust roots
  and present an ML-DSA client identity, and on Linux the outbound client
  verifies an ML-DSA chain to a platform root, all in TLS 1.3. The three
  certificate rows of `docs/post-quantum.md` count as safe, the
  platform-root row on the Linux release targets, and the README badge
  reads 21/24.

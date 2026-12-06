- The revocation check asks its CRL and OCSP sources over TLS 1.3 alone
  unless `min_version` is lowered, with X25519MLKEM768 first, where it took
  the HTTP client's defaults, which spoke TLS 1.2; `healthcheck` speaks the
  versions its listener speaks (`ferrohealth-server` 0.16.3). The
  post-quantum inventory lists the revocation sources.

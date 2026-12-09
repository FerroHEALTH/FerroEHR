- FerroEHR runs on `ferrohealth-smart` 0.41.4, whose gate reads the TLS
  client certificate of a mutual-TLS connection from the listener itself, so
  a certificate-bound token (RFC 8705 §3) is held to it as before and
  FerroEHR keeps no copy of that step.

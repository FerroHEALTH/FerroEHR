- A client FerroEHR builds over the rustls defaults, the multimedia S3
  client and the ITS-REST client included, falls back to X25519 again with a
  peer that lacks X25519MLKEM768, where rustls 0.23.48 made it agree on
  P-384. FerroEHR takes `ferrohealth-server` 0.16.5, whose `run::Run`
  installs the family provider as the rustls process default, with
  `ferrohealth-telemetry` 0.6.4 and `ferrohealth-usage-report` 0.9.1.

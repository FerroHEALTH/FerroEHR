- **The FerroSMART overlays write a whole key for FerroSMART's console.** Where
  `tail` writes a pipe in pieces, as the Rust coreutils of Ubuntu 26.04 do,
  `docker/ferrosmart/secrets.sh` cut the console's public key short in about one
  setup of ten, and nobody could sign in: FerroSMART's console said that it was
  unavailable. If you run a FerroSMART overlay set up on such a system, run the
  script of this release again with the same directory and start the overlay
  again. It writes `console_client.json` anew when its key is short, from the
  `console_key.pem` you have, and `viewer_client.json` as on every run; it keeps
  every other file (#8293).

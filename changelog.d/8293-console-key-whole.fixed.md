- **The FerroSMART overlays make a whole key for the console.** On a system with
  the Rust coreutils, such as Ubuntu 25.10 and later, `docker/ferrosmart/secrets.sh`
  cut the console's public key short about one time in ten, and nobody could sign
  in. If your console answers "unavailable", delete `console_key.pem` and
  `console_client.json` from the secrets directory, run the script again and
  start the overlay again (#8293).

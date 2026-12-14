- The eleven `openehr-*` crates move in lockstep to 0.18.0, which the
  publish lane uploads between releases. The canonical-JSON reader in
  `openehr-base` holds the members it reads ahead of `_type` as their raw
  JSON text, which changes the public types of its slot buffer (#7639),
  and `openehr-sdt`'s public items changed, so the set takes the next minor.

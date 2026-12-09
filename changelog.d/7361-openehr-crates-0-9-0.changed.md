- The eleven `openehr-*` crates move in lockstep to 0.9.0, which the publish
  lane uploads between releases, `openehr-proc` and `openehr-cds` among them.
  `cargo-semver-checks` and the public-item diff find breaks against 0.8.1 in
  `openehr-base`, `openehr-lang`, `openehr-am` and `openehr-sdt`, so the set
  takes the next minor: a dependant on `^0.8` moves to `0.9`.

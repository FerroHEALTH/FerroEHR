- The eleven `openehr-*` crates move in lockstep to 0.10.0, which the publish
  lane uploads between releases. The public-item diff finds breaks against
  0.9.0 in `openehr-cds`, which follows the FerroTASK #321, #323 and #335 GDL2
  patches, so the set takes the next minor: a dependant on `^0.9` moves to
  `0.10`.

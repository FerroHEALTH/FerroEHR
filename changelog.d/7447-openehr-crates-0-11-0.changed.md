- The eleven `openehr-*` crates move in lockstep to 0.11.0, which the publish
  lane uploads between releases. The public-item diff finds breaks against
  0.10.0 (the ITS-JSON keyed-hash form and `RmAttribute::keyed_by` of #7423,
  the boxed `openehr-proc` and `openehr-cds` fields of #7425, and the class
  tables `openehr-adl` reads), so the set takes the next minor: a dependant on
  `^0.10` moves to `0.11`.

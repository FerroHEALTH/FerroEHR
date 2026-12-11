- The eleven `openehr-*` crates move in lockstep to 0.14.0, which the publish
  lane uploads between releases. `openehr-proc` and `openehr-cds` drop their
  PROC 1.7.0 and CDS 2.0.1 generations and keep only their drafts (#7445), a
  removal of public items, so the set takes the next minor.

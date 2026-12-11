- The eleven `openehr-*` crates move in lockstep to 0.13.0, which the publish
  lane uploads between releases. The regenerated PROC 2.0.0 draft in
  `openehr-proc` adds `ALLOCATION_EVENT.previous_owner` and the
  `EXECUTION_UPDATED_EVENT` class (#7482), a new public field and enum variant,
  so the set takes the next minor: a dependant on `^0.12` moves its requirement.

- The eleven `openehr-*` crates move in lockstep to 0.12.0, which the publish
  lane uploads between releases. The public-item diff finds a break against
  0.11.0 (the new `RmClass::functions` field of #7469, beside the
  `TypeEnv` operator and conversion hooks of #7468), so the set takes the next
  minor: a dependant on `^0.11` moves to `0.12`.

- The eleven `openehr-*` crates move in lockstep to 0.19.0, which the
  publish lane uploads between releases. The generated EHR and demographic
  `contribution_create` of `openehr-its` take a `NewContribution<V>` over
  any serializable version data (#7635), which changes their public
  signatures, so the set takes the next minor.

- The eleven `openehr-*` crates move in lockstep to 0.19.0, which the
  publish lane uploads between releases. `openehr-its`'s generated EHR and
  demographic `contribution_create` take a `NewContribution` over any
  serializable version data, so a client can send pre-encoded compositions
  (#7657); that changes two of its public items, so the set takes the next
  minor.

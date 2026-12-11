- The eleven `openehr-*` crates move in lockstep to 0.12.1, which the publish
  lane uploads between releases. The public-item diff finds only additions
  against 0.12.0 (the `openehr_adl::instance` check of #7476), so the set
  takes the next patch: a dependant on `^0.12` takes it without a change.

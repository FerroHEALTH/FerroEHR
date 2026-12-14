- The eleven `openehr-*` crates move in lockstep to 0.15.0, which the publish
  lane uploads between releases. It carries the PROC and CDS drafts' REST
  binding classes in `openehr-proc` and `openehr-cds` (#7560). In
  `openehr-cds`, `INPUT_RECORD.version_uid` became optional, a changed public
  item, so the set takes the next minor.

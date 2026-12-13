- The eleven `openehr-*` crates move in lockstep to 0.17.0, which the publish
  lane uploads between releases. `openehr-cds` and `openehr-proc` are
  regenerated from FerroTASK's restructured CDS 3.0.0 and Task Planning 2.0.0
  drafts (#7598, #7599), which removes and renames public classes, so the set
  takes the next minor.

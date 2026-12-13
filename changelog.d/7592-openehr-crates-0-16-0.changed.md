- The eleven `openehr-*` crates move in lockstep to 0.16.0, which the publish
  lane uploads between releases. `openehr-its` adds the error variant
  `XmlError::Unrepresentable` for a value XML 1.0 cannot carry (#7583), a
  change to its public API, so the set takes the next minor. It also carries
  the check of a generated attribute value against XML 1.0's `Char` (#7589).

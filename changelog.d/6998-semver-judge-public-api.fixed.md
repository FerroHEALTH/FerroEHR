- The crates publish's SemVer judge also diffs each `openehr-*` crate's
  public items with `cargo-public-api`, every feature on, against its newest
  release. A removed or changed item now counts as a break and raises the
  lockstep minor. cargo-semver-checks does not catch a changed type, so the
  break `openehr-query` 0.6.1 carries went out as a patch release.

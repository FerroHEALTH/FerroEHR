---
name: sm-not-an-authority
description: "Owner ruling 2026-12-01: the openEHR Service Model (SM) is being deprecated; FerroEHR never cites it and does not vendor it. The oracles are what goes in and comes out, and the service layer is FerroEHR's own design"
metadata:
  node_type: memory
  type: feedback
---

Owner ruling (2026-12-01, issue #6967): the openEHR Service Model is being
deprecated. FerroEHR never cites it and no longer vendors it
(`docs/specs/openehr/SM/` is removed). This tightens the ruling of 2026-10-27
(#4211), which had already made SM reference text only. The oracles are the
specifications of what goes in and comes out: BASE, RM, AM, TERM, QUERY/AQL,
ITS-REST, ITS-JSON, ITS-XML and the serialisation formats. How FerroEHR is
built inside is its own design.

**How to apply:** never cite SM, and never justify, add or keep a feature
because it names one. Cite the wire specification, or write "no
specification governs this: our own design". Never mark something "not
realised" against SM as if it were a conformance gap. Veredictum's
`catalogue/id-map.yaml` and the CNF case ids (`I_EHR_SERVICE.create_ehr-*`)
keep SM operation names as identifiers only. The SM chapter-audit program in
[[spec-chapter-audit-programs]] stays retired.

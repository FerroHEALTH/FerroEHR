---
name: badge-icons
description: every badge in every FerroHEALTH README shows an icon and a label from one family vocabulary, held by the shared badge-logos guard in CI (owner 2026-12-09, every family repo)
metadata:
  type: feedback
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

Every badge a README shows carries a logo and a label. The icons come from
one vocabulary, the same in every repository:

- workflow status (CI and every other lane): the shields.io
  `github/actions/workflow/status` badge with `logo=githubactions`,
  `logoColor=white` and the lane's name as `label`; CodeQL takes
  `logo=github`, as do release, releases, issues and image pulls;
- licence (BUSL-1.1, Apache-2.0, brand rights): the `scale` pictogram as a
  data URI (`badge_logo_uri scale`);
- OpenSSF Scorecard: the shields.io `ossf-scorecard` badge with the
  `shield-check` pictogram; OpenSSF Best Practices: `award`;
- SonarQube Cloud: `sonarqubecloud`; crates.io: `rust`; docs.rs:
  `docsdotrs`; GHCR: `docker`; the book: `mdbook`; a DOI: `zenodo`;
  a Helm chart: `helm`;
- EU law and EU programmes (EHDS, CRA, Xt-EHR, MyHealth@EU, EUDI):
  `europeanunion` in `#FFCC00` on the EU blue label `#003399`
  (`badge_logo_fields eu`); OpenID specifications: `openid`;
- a specification simple-icons has no logo for (HL7 FHIR, HL7 v2, openEHR,
  IHE, FHIRconnect, OMOCL, SMART, AQL) and post-quantum: a pictogram of
  `scripts/checks/badge-logos/`, written into the endpoint JSON by its
  generator through `badge_logo_fields`, never by hand.

GitHub's own `badge.svg` and the `api.scorecard.dev` badge draw no icon and
are never used. A third-party image stays only when it draws its own logo
(the SLSA level badge, the Codespaces button, the Artifact Hub endpoint).

**Why:** the owner, 2026-12-09, stated very firmly that every badge in every
FerroHEALTH README must have a proper icon and a proper label; some did not.

**How to apply:** `badge_logo_readme` in the vendored
`scripts/checks/badge-logos/logo.sh` (master copy in FerroSMART) fails a
README badge without a logo, a static badge without a label and a badge
image from a host that draws no logo, and `badge_logo_check` fails an
endpoint JSON without one; both run in this repository's guards. A new
badge picks its icon from the list above. Related:
[[every-measure-a-badge]].

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

---
name: official-specs-lead
description: the EU texts and the official HL7, IETF and OpenID specifications lead every design; a product's own architecture document only records what was built and never decides (owner 2026-11-23, every family repo)
metadata:
  type: feedback
---

A design starts from the official sources and maps the code onto them:
- the EU texts: EHDS, eIDAS 2.0, GDPR and their implementing acts, and the
  EEHRxF and xShare guides;
- HL7 FHIR, SMART App Launch and the HL7 Europe guides;
- the IETF RFCs and OpenID specifications;
- openEHR for the clinical model.

A repository's `docs/architecture.md` describes what exists. Where it adds
what no official source asks for, or disagrees with one, the official source
wins and the document changes. Owner, 2026-11-23: "this architecture document
is not leading ... the EU specs is, with everything and FHIR".

**Why:** the products accumulated their own concepts and configuration that
no specification needs, which is complexity and a config nightmare.

**How to apply:** every design or review brief names the official sources as
the authority and the architecture document as an inventory only; a concept
with no source behind it is deleted unless a stated security rule needs it.
Related: [[ehds-above-openehr]], [[no-compat-shims]],
[[lean-comments-no-history]].

Owner, 2026-12-01: "we should always read the official documentation ...
and do less of 'our own design'". "No specification governs this: our own
design" is a last resort, written only after the governing sources (and the
official docs of the tool or crate in use) were searched and named. A
"cannot / needs / blocked" claim is re-checked before it is repeated: the
FerroTERM LOINC lanes sat marked "needs a loinc.org account" while the full
LOINC 2.83 release was on the owner's disk.

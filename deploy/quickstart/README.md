<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The quickstart's examples

The book uses these files by name: `vital-signs.*` in
<https://ferroehr.eu/docs/latest/getting-started.html>, and `coded-text*` in
<https://ferroehr.eu/docs/latest/installation/compose-overlays.html>. Every
person and value in them is made up.

| File | What it is |
|---|---|
| `vital-signs.opt` | The template "Vital signs" of the openEHR Clinical Knowledge Manager, as it exports it (<https://ckm.openehr.org/ckm/templates/1013.26.380>) |
| `vital-signs.json` | A composition for that template |
| `coded-text.opt` | A small template of our own whose one field takes a code from a value set of made-up codes |
| `coded-text.json` | A composition for it with a code of that value set |
| `coded-text-not-in-value-set.json` | The same with a code outside it |

**Licence.** The template "Vital signs" and the archetypes in it are works of the
openEHR community under CC BY-SA 3.0 or CC BY-SA 4.0, and `vital-signs.json` is
made from it; both licences are in this folder. The other files are Cadasto
B.V.'s, under the licence of FerroEHR.

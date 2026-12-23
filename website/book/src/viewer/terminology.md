# Terminology

The terminology pages read the CDR's own terminology extension, which answers
for the openEHR terminology itself and asks the terminology server for every
other one. The extension is off by default: until the CDR runs with
`FERROEHR__API__TERMINOLOGY=true`, these pages show its `404`. See
[Terminology servers](../beyond-core/terminology.md).

## A value set

A value set's page, at `/terminology/value-sets/{value_set_id}`, shows the
codes of the set with their display texts, in code order, a page at a time
(`GET {extensions}/terminology/{terminology_id}/value_set/{value_set_id}`).
The line under the title names the terminology, its version when the CDR knows
it, and the number of codes. The button at the top copies the set's id, which
is a canonical URL on a terminology server.

`?terminology=` in the address names the terminology the set is read from.
Without it the page reads the openEHR terminology, whose value sets are its
groups, such as `composition_category`.

**Validate a code** asks the CDR whether the set holds a code of a code system
(`…/validate?candidate_code=`) and shows the answer. The code system and the
code are in the address, so a check can be shared as a link.

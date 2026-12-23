# Terminology

The terminology pages read the CDR's own terminology extension, which answers
for the openEHR terminology itself and asks the terminology server for every
other one. The extension is off by default: until the CDR runs with
`FERROEHR__API__TERMINOLOGY=true`, it answers `404` and these pages say so. See
[Terminology servers](../beyond-core/terminology.md).

## Looking a code up

**Look up**, at `/terminology`, searches a code system by text and lists the
concepts that match, with their preferred term and whether each is still in
use (`GET {extensions}/terminology/{terminology_id}/concept?filter=`). A code
opens its concept: the other names, the parents and the children
(`…/concept/{code}`). Choose the code system by name or give its URL. What
matches is the terminology server's decision; the openEHR terminology is
searched by the CDR itself.

## The hierarchy

**Hierarchy**, at `/terminology/hierarchy`, shows one concept between its
parents and its children, and each of them opens in turn. **Test subsumption**
asks whether code A falls under code B or the other way round
(`…/subsumes?ref_code=&candidate=`). A code does not fall under itself. The
openEHR terminology is flat, so its concepts stand alone.

## The value sets

**Value sets**, at `/terminology/value-sets`, lists the value sets of the
terminology server by title, a page at a time, or the groups and code sets of
the openEHR terminology (`…/value_set?title=&cursor=`). Each row counts its
codes with a read of its own (`…/count`), and shows *unknown* when the server
does not say. A value set opens its own page.

## A value set

A value set's page, at `/terminology/value-sets/{value_set_id}`, shows the
codes of the set with their display texts, in code order, a page at a time
(`GET {extensions}/terminology/{terminology_id}/value_set/{value_set_id}`).
The line under the title names the terminology, its version when the CDR knows
it, and the number of codes. The button at the top copies the set's id, which
is a canonical URL on a terminology server.

`?terminology=` in the address names the terminology the set is read from.
Without it a set named by a URL is read from the terminology server, and any
other from the openEHR terminology, whose value sets are its groups, such as
`composition_category`.

**Validate a code** asks the CDR whether the set holds a code of a code system
(`…/validate?candidate_code=`) and shows the answer. The code system and the
code are in the address, so a check can be shared as a link.

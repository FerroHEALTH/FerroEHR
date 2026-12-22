# Archetypes

The archetype list, at `/archetypes`, shows every archetype the CDR stores,
ADL 1.4 and ADL 2 together, ordered by id. **Archetypes** under Definitions
in the sidebar opens it.

Each row shows the archetype's id, the text of its concept code in its
original language, its release, how many templates use it, its lifecycle state
(`RESOURCE_DESCRIPTION.lifecycle_state`) and when the CDR stored it. The CDR
answers them all at `GET /definition/archetype/adl1.4/summaries` and
`GET /definition/archetype/adl2/summaries`, its own extension: the released
Definition API puts no archetype on the wire.

The filter box keeps the archetypes whose id or concept holds the text, in
any case. **ADL** keeps one release, and **In use** keeps the archetypes a
template uses, or those none uses. The filters are in the address, so a
filtered list can be shared as a link.

## An archetype

An archetype's page, at `/archetypes/{archetype_id}`, draws its source
(`GET /definition/archetype/adl1.4/{archetype_id}` or `…/adl2/…`, the CDR's
extension):

- **Definition:** its nodes as a tree, each with its code, its name and its
  RM type. An `ELEMENT` shows the type of its value.
- **The chosen node:** its RM type, occurrences, units, range, coded values
  and description, the external terms it is bound to, and whether it is a
  slot another archetype fills. A bound outside the range is written as
  `< 1000`, a bound within it as `≤ 1000`.
- **Used by templates:** each template that names the archetype, with the
  compositions that use the template. A count the CDR does not answer shows
  *unknown*, never zero.
- **Description:** its purpose, author, languages and licence.

**Download ADL** saves the source as the CDR stores it, `.adl` for ADL 1.4
and `.adls` for ADL 2.

# Archetypes

The archetype list, at `/archetypes`, shows every archetype the CDR stores,
ADL 1.4 and ADL 2 together, ordered by id. **Archetypes** under Definitions
in the sidebar opens it.

Each row shows the archetype's id, the text of its concept code in its
original language, its release, how many templates use it, its lifecycle state
(`RESOURCE_DESCRIPTION.lifecycle_state`) and when the CDR stored it. The CDR
answers them all at `GET /definition/archetype/adl1.4/summaries` and
`GET /definition/archetype/adl2/summaries`, its own extension below
`extensions/v1`: the released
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
  compositions you may read that use the template. A count the CDR does not answer shows
  *unknown*, never zero.
- **Description:** its purpose, author, languages and licence.

**Download ADL** saves the source as the CDR stores it, `.adl` for ADL 1.4
and `.adls` for ADL 2.

## Uploading an archetype

**Upload an archetype** on the list opens `/archetypes/upload`. Choose ADL
1.4 (`.adl`) or ADL 2 (`.adls`) and one file; the release follows the file's
ending. Before anything is sent, the page reads the file in the browser and
shows the archetype's id, concept, lifecycle state, parent and languages, and
says when the CDR already stores the id.

**Upload the archetype** posts the source as `text/plain` to
`POST /definition/archetype/adl1.4` or `POST /definition/archetype/adl2`, the
CDR's extension, and opens the list on the new archetype. The CDR validates
the file. An ADL 1.4 archetype replaces the one stored with the same id; an
ADL 2 id the CDR already holds is refused (`409`). A file the CDR refuses is
drawn on the file field with what the CDR said of it, and nothing is stored.
The viewer takes a file of at most 16 MiB, and the CDR one within its
[`server.body_limit`](../installation/config-server.md#server).

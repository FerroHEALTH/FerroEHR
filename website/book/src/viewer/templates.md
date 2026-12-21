# Templates

The template list, at `/templates`, shows every operational template the CDR
holds, ADL 1.4 and ADL 2 together, ordered by id. **Templates** under
Definitions in the sidebar opens it.

Each row shows:

- **Template id, Concept and Uploaded:** from the CDR's lists,
  `GET /definition/template/adl1.4` and `GET /definition/template/adl2`
  (ITS-REST 1.1.0, Definition API).
- **ADL:** the release of the template, 1.4 or 2.
- **Archetypes:** the archetypes the template uses. For an ADL 1.4 template
  these are the archetype roots of its web template
  (`Accept: application/openehr.wt+json`); for an ADL 2 template, its root
  archetype and the component archetypes of its operational template.
- **Compositions:** the compositions that use the template, an AQL `COUNT`
  over `c/archetype_details/template_id/value`.

A count the CDR does not answer shows *unknown*, never zero.

The filter box keeps the templates whose id or concept holds the text, in any
case. **ADL** keeps one release, and **In use** keeps the templates a
composition uses, or those none uses, read with
`SELECT DISTINCT c/archetype_details/template_id/value`. A template id is no
patient data, so the filters are in the address and a filtered list can be
shared as a link.

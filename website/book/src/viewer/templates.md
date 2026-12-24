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
  over `c/archetype_details/template_id/value`. The CDR counts the
  compositions you may read, without the EHRs whose status is not queryable,
  so a template with a count of 0 can be in use in records you may not read.

A count the CDR does not answer shows *unknown*, never zero. **View**
chooses which columns the list shows.

The filter box keeps the templates whose id or concept holds the text, in any
case. **ADL** keeps one release, and **In use** keeps the templates a
composition you may read uses, or those none uses, read with
`SELECT DISTINCT c/archetype_details/template_id/value`. A template id is no
patient data, so the filters are in the address and a filtered list can be
shared as a link.

## A template

A template's id opens its page, at `/templates/{template_id}`. Its header
names the concept, the release, the archetypes, the compositions and the
upload day. **Download OPT** saves an ADL 1.4 template's operational
template as XML; an ADL 2 template offers **Download source**.
**Build a query** opens the query builder on an ADL 1.4 template.

**More** holds two actions:

- **Download an example composition** saves the canonical JSON the CDR
  generates for the template
  (`GET /definition/template/{release}/{template_id}/example`).
- **Delete template** asks for the template id and then calls the CDR's own
  `DELETE /admin/template/{template_id}` below `extensions/v1`, which
  needs the admin API and the ADMIN role. While a composition uses the template the CDR answers `409`,
  and the page says so.

The page has four tabs:

- **Tree:** every node of the web template
  (`GET /definition/template/adl1.4/{template_id}` with
  `Accept: application/openehr.wt+json`, ITS-REST Simplified Formats, "Web
  Template Metadata"), indented by depth with its RM type and occurrences.
  An arrow beside a node opens and closes it. Selecting a node shows its
  AQL path, its FLAT path and the constraint on its value: a quantity's
  units, each with its range, or a coded value's codes.
  **Copy path** copies the AQL path, and **Use in Build** opens the query
  builder on the template.
- **Web template:** the FLAT path of every node a composition fills, with
  its type, occurrences and units or values, beside the web template's
  version and languages. A FLAT path is the web template ids from the root
  joined by `/` (Simplified Formats, "FLAT format").
- **Source:** an ADL 1.4 template as its OPT (`Accept: application/xml`) or
  as ADL 2, one converted source per archetype root from the CDR's
  `GET /definition/template/adl1.4/{template_id}/adl2` below `extensions/v1`.
  An ADL 2 template shows its source (`Accept: text/plain`). The size and the SHA-256 of the
  text stand above it.
- **Compositions:** the compositions committed against the template, at
  `/templates/{template_id}/compositions`, newest first.

The CDR serves a web template for an ADL 1.4 template only, so an ADL 2
template's Tree and Web template tabs say so and point to its source.

### The compositions of a template

Each row shows the patient (name, sex, date of birth and the last characters
of the identifier), the composition, when its context started, the composer
and the version. The list is an AQL query run as you
(`c/archetype_details/template_id/value = $template`), so the CDR leaves out
the records you may not read and writes your view to its access log.

- **Search by patient** takes a part of a name, a date of birth, an
  identifier or an EHR id and asks the CDR's patient list. A search that finds
  more than 20 patients lists nothing and says how many it found.
- **Period** keeps the last 7, 30 or 365 days by the start of the context.
- **Composer** offers the first 200 composers by name.

The search and the filters travel in a `POST` body, so no name is in an
address. The line under the list counts it, and for the whole list also the
compositions that started today in the site's time zone. An EHR whose status is
not queryable is in neither: the CDR leaves it out of every query over the
population.

## Uploading a template

**Upload a template** on the list opens `/templates/upload`. Choose ADL 1.4
or ADL 2 and one file: an OPT (`.opt`) or an ADL 2 operational template
(`.adlt`). The release follows the file's extension when it names one.
Before anything is sent, the page reads the file in the browser and shows
the template id and the archetypes it names, each marked *Yes* when the
CDR stores that archetype (`GET /definition/archetype/adl1.4` and
`…/adl2`, the CDR's extension below `extensions/v1`).

**Upload the template** posts the file to `POST /definition/template/adl1.4`
as `application/xml` or to `POST /definition/template/adl2` as
`text/plain` (ITS-REST 1.1.0 Definition API) and opens the new template's
page. The CDR validates the file: an id it already holds (`409`) or a file
it refuses (`400`, `422`) is drawn on the file field with what the CDR said of
it, and nothing is stored. The viewer takes a file of at most 16 MiB, and the
CDR one within its [`server.body_limit`](../installation/config-server.md#server).

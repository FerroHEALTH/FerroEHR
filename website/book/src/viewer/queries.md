# Queries

Queries in the sidebar holds the query builder, the AQL editor and the
stored queries.

## Build

**Build**, at `/queries/build`, writes an AQL query from one operational
template. Pick the template, then what the query returns: data points (one
row per value), compositions, a count of documents, or the EHRs that match. The data
points come from the Web Template the viewer builds from the operational
template (`GET /definition/template/adl1.4/{template_id}` as
`application/xml`, ITS-REST 1.1.0 Definition API), the one the composition
form is built from, each named with its entry. Two entries of one archetype,
such as "Pulse at rest" and "Pulse after exercise", are read apart by their
name (AQL 1.1, "Node predicate"), and one in two sections by its section. The
page says which data types it does not offer, such as `DV_PROPORTION`; read
those in AQL. Add the data points to
read and the conditions on them, match all or any of the conditions, and
set the order and the limit. **Add a group** adds conditions that count as
one beside the others, each group matching all or any of its own, so you can
ask for a systolic pressure of 140 or more and either of two other values.

The query asks for what a value means beside the value, and the table writes
them together, as "< 5 mg/L" or "72 /min (mean)". In the AQL these are columns
of their own: `systolic_bound` for `systolic` (`magnitude_status`),
`systolic_unit` (`units`) and `systolic_function`, what an interval's value is
(`INTERVAL_EVENT.math_function`), empty for a reading at one moment. The chart
gives a value with a bound a mark of its own, as the Results tab does. It leaves
out a value of an interval and says how many.

A condition needs its value before the query runs, and a unit where the
template allows more than one. Where the template lists the codes of a coded text, you pick one
and the query compares the code, since its text is in the language of each
record. A field that holds yes or no offers the two.

A value with a bound counts wherever it may meet the condition, so no patient is
left out in silence:

| Stored | at least 250 | at least 350 | at most 350 | at most 250 |
|---|---|---|---|---|
| 300 | yes | no | yes | no |
| > 300 | yes | yes, it can be 400 | yes, it can be 320 | no |
| < 300 | yes, it can be 260 | no | yes | yes, it can be 200 |

"Equal to" and "not equal to" work alike. An approximate value ("~ 300") counts
by its number, because it states no range. A bound at the limit itself counts
too: "< 300" is found by "at least 300". List the value as a data point to see
its bound in the rows; a count or a list of patients does not show which rest on
one. RM 1.2.0 compares magnitudes alone (`DV_QUANTIFIED.less_than`) and AQL
1.1.0 does not speak of a bound: our own design.

A record can hold an entry about a foetus, a donor or a relative
(`ENTRY.subject`). **Entries about** keeps the query to the patient's own unless
you choose **Everyone**; the rows then say in `about_patient` and
`relationship` whose an entry is. An entry is the patient's when its subject is
a `PARTY_SELF` or has the relationship `0`, "self".

A document that lacks one of the entries still counts when the match does not
need it: "match any", or a second data point to list. The AQL reads such an
entry by its path from the composition, and names an entry every match needs
in `CONTAINS`.

The AQL beside the form is what **Run** sends with `POST /query/aql`. It
keeps to the template with `$template`, and every value a condition compares
is a parameter (`$v1`, `$v2` and on), never text in the AQL. The CDR's own
parser checks it as it changes, and **Save to the CDR** saves it as a stored
query, as on the AQL page. **Open in AQL** takes the query and its values to
the AQL page.

![The query builder with a template, a condition, the AQL it writes and one page of its rows](img/query-build.png)

[The same page in the dark theme](img/query-build-dark.png)

## AQL

**AQL**, at `/queries/aql`, is an editor for one AQL query. As you write,
the viewer checks the text with the CDR's own AQL parser and shows either
that it is valid AQL with its `$` parameters, or each place it leaves the
grammar by line and column. **New query** on the stored queries list opens
it empty, and **Open in Query** on a stored query opens it with that query's
latest AQL.

**Open in Build** goes back to the builder's form with a query that came from
**Build**. The button is off for any other AQL, and once you change the text,
because the builder reads back only what it wrote; the page says which.
The query stays in the browser tab's memory on the way, never in an address.

The **Parameters** card has a field for each `$` parameter, bound as on a
stored query's **Run** tab. **Run** sends `POST /query/aql` with the AQL
and the values in the body, under your own credential, and the CDR logs
every run. The result shows 25 rows a page with `offset` and `fetch`; a
query with its own `LIMIT` or `TOP` is sent without them, because ITS-REST
1.1.0 lets `fetch` not combine with `TOP`, and shows the rows it answered.
A column whose path ends in `ehr_id/value` shows each patient's name, date
of birth and sex. When a column holds times
and others hold numbers, **Chart** draws the numbers over time, on
the same periods as the Results tab.

The arrows turn the pages of the query that ran, whatever you write meanwhile;
the page says when the rows on it are of an earlier text. A query without
`ORDER BY` has no fixed order, so a page can repeat rows of another or miss
some, and the page says that too. An absent value reads *no value*.

![The AQL editor with a valid query, its parameter and one page of its rows](img/query-aql.png)

[The same page in the dark theme](img/query-aql-dark.png)

**Save to the CDR** stores the AQL as a new version of a stored query with
`PUT /definition/query/{qualified_query_name}/{version}` and a `text/plain`
body (ITS-REST 1.1.0 Definition API), then opens it. A name and version the
CDR already holds are refused with `409` and the dialog asks for a higher
version; the name `aql` is reserved.

![The dialog that saves a query as a stored query version](img/save-query.png)

[The same dialog in the dark theme](img/save-query-dark.png)

## Export a result

After a run, **Export CSV** and **Export JSON** save every row of that run, from
the builder, the AQL page and a stored query's **Run** tab. The JSON is the
result set as the CDR answered it. The CSV (RFC 4180) has the column names in
its first line; text a spreadsheet would run as a formula gets a `'` in front.
A column that holds a whole quantity, count, proportion, ordinal or scale is
written as the record pages write it, with its bound and its unit (`< 5 mg/L`).
Any other whole value is its JSON. A column that selects the magnitude alone
holds that number and no bound: select the whole value, or its
`magnitude_status` too, to keep it.

An export holds every row or none. It runs the query again without a page, and
a CDR refuses a query of more rows than `record.query.max_result_rows` (10,000
unless configured). The page then shows the status: narrow the query, or give
it a `LIMIT`. The file is named by its day, and the query and its values reach
no address, file name or log.

## Cohort

The cohort page at `/queries/cohort` counts the records that match a list
of criteria without opening any of them. A criterion is a problem by its
SNOMED CT concept, with or without its subtypes, a laboratory result above
a value within a number of days, or an age of at least a number of years.
The page counts the EHRs after each criterion, so you see how far each one
narrows the cohort, against every EHR the CDR holds. The value a result is above
is typed the way your language writes it: `7.5` in English, `7,5` in Dutch. Two ages count
as both, so the higher one decides. A count below 10 shows as "fewer than 10".
A count the CDR withholds under its own small-cell threshold shows as
"withheld", since its answer does not say what the threshold is. The page says
at what time it counted.

No count, and not the total either, holds a record that is not queryable
(`EHR_STATUS.is_queryable`), one under a restriction of processing, one with an
objection to research, or one you may not read. The page says so under the
counts.

A problem or a result counts only when it is the patient's: an entry about a
foetus, a donor or a family member is left out (RM 1.2.0 `ENTRY.subject`).

A result stored with a bound counts only when the bound puts it above the
value: "< 150" does not count as above 100, and "> 100" does. The page says so
under the counts.

A problem is named by its SNOMED CT code alone.

A problem and a result are counted with one AQL count over the EHRs, which
**Show the AQL** shows and **Save as stored query** saves. An EHR holds no
date of birth, so an age is counted through the CDR's cohort query over its
`age_band` predicate (`POST /query/cohort`). That query answers only on a
deployment that binds the predicate, and a cohort with an age is not saved
as AQL.

![The cohort page with three criteria and the count after each](img/cohort.png)

[The same page in the dark theme](img/cohort-dark.png)

## Stored queries

**Stored queries** under Queries in the sidebar, at `/queries/stored`, lists
every stored query the CDR holds, one row per qualified name: its name,
its namespace, its latest version, how many versions it has, the `$` parameters of
its latest version and when that version was saved. The filter box narrows
the list by any part of the qualified name, **Namespace** narrows it to
one or more namespaces, and **Parameters** to the queries that take one of
the parameters you pick. The list is the CDR's `GET /definition/query`, read
with your own credential.

![The stored queries: each query's namespace, name, latest version, versions, parameters and when it was saved](img/stored-queries.png)

[The same page in the dark theme](img/stored-queries-dark.png)

Each row's menu opens the query's run, its AQL in the editor (**Open in
Query**) or its versions, copies its qualified
name, or deletes its latest version.

### One stored query

A stored query's page, at `/queries/stored/{qualified name}`, has three
tabs. The versions come from `GET /definition/query/{qualified_query_name}`
(ITS-REST 1.1.0 Definition API); the CDR reads that name as a prefix, so the
page keeps only the versions of the name itself.

- **Definition:** the AQL of the latest version with a copy button, its
  parameters, and its qualified name, type, version and save time. The
  ITS-REST stored query records no author, no change note and no parameter
  type, so the page shows none.
- **Run:** the version that runs (the latest, the latest a `{major}` or
  `{major}.{minor}` prefix matches, or one exact version), a field for each
  `$` parameter of that version, and the AQL that runs. **Run** sends
  `POST /query/{qualified_query_name}[/{version}]` with the values as
  `query_parameters` in the body, so no value reaches an address or a log
  line. A value written as a number is sent as a JSON number, a value in
  double quotes as the text inside them, and any other value as text; an
  empty field is left out. The result shows 25 rows a page,
  each page its own run with `offset` and `fetch`, and names the request it
  sent. A query with `TOP` is sent without them and shows the rows it answered.
  A version the CDR does not hold shows no AQL and does not run. The CDR logs
  every run.
- **Versions:** every version, highest first, with when it was saved and a
  run of it, and a line comparison of two versions' AQL.

![A stored query's definition: its AQL, its parameters and what the CDR records of it](img/stored-query.png)

[The same page in the dark theme](img/stored-query-dark.png)

![A run of a stored query at a version prefix, with its parameters and one page of its rows](img/stored-query-run.png)

[The same page in the dark theme](img/stored-query-run-dark.png)

![The versions of a stored query, with the lines the newer version changes](img/stored-query-versions.png)

[The same page in the dark theme](img/stored-query-versions-dark.png)

### Deleting a version

Whoever runs the CDR deletes one version of a stored query with
`ferroehr definitions delete-query`, which the Versions tab names to an
administrator. Clients that ask for that version get `404` from then on,
and the query's other versions stay.

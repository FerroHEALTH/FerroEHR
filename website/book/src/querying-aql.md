# Querying with AQL

The **Archetype Query Language (AQL 1.2, development)** is how you read data out
of FerroEHR. Instead of querying hidden database tables, you query the clinical model
directly: you name the RM types and archetypes you want, express structural
nesting with `CONTAINS`, and select values by their path within an archetype. A
query in standard AQL is not tied to FerroEHR. Where AQL is silent another system
may answer it differently, and it may refuse what this chapter calls FerroEHR's
own. This chapter is a
practical walkthrough: the language, how to run queries over HTTP, parameters,
stored queries, version scope, terminology, pagination and limits, and the
supported feature envelope.

<!-- toc -->

## The shape of a query

An AQL statement has the familiar `SELECT … FROM … WHERE … ORDER BY` skeleton,
but the "tables" are RM types and the "columns" are archetype paths:

```text
SELECT
    c/name/value AS composition_name,
    o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude AS systolic
FROM EHR e
    CONTAINS COMPOSITION c
        CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2]
WHERE o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude > 140
ORDER BY o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude DESC
```

- **`FROM`** binds variables to RM types (`EHR e`, `COMPOSITION c`,
  `OBSERVATION o`). A type can be constrained by archetype id in square brackets
  (`OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2]`). Naming a
  **parent** archetype also returns data recorded under its specialisations, as
  openEHR requires: for ADL 1.4 identifiers the specialisation is the
  hyphen-extended concept (`…blood_pressure` matches `…blood_pressure-cuff`),
  and for ADL 2 identifiers (where the hyphen carries no such meaning) the
  lineage is read from the ADL 2 archetypes and templates you have uploaded, so
  the parent matches every stored specialisation of it whatever its concept is
  named. In both cases the major version is a hard boundary: `.v1` never matches
  `.v2` data. Within a major, the version you name is the oldest release you
  accept: `.v1` matches every `v1` release, `.v1.2` matches data recorded under
  `v1.2.0` or any later `v1` release, and `.v1.2.3` matches `v1.2.3` and later.
  Data recorded under an ADL 1.4 id (`.v1` alone) is found only by a `.v1`
  query. The namespace must match exactly: `org.example::…` finds only data
  recorded in `org.example`, and an id without a namespace finds only data
  recorded without one.
- **`CONTAINS`** expresses structural containment: "an EHR that contains a
  composition that contains a blood-pressure observation". Chains can nest
  several deep, and combine with `AND`, `OR`, and `NOT`. Folder containment
  follows the RM's reference model: `FOLDER f CONTAINS COMPOSITION c` matches
  the compositions a folder's `items` reference, transitively over the
  folder's sub-tree, and `FOLDER f1 CONTAINS FOLDER f2` matches strict
  sub-folders plus the folders of a versioned folder the `items` reference,
  one reference hop, so a chain of references is expressed by chaining
  `CONTAINS`. A pair the RM defines no containment relationship for (say
  `COMPOSITION CONTAINS COMPOSITION`) is refused with a typed error.
  Containment is strict: a node does not contain itself, so
  `CLUSTER cl1 CONTAINS CLUSTER cl2` binds only clusters nested inside
  another cluster. A variable declared inside an `OR` branch can be read in
  `SELECT`, `WHERE`, and `ORDER BY`: a row where its branch did not match
  reads `null` for it, and when both branches match, each match of one pairs
  with each match of the other. This holds for a branch that is a versioned
  object of its own too: `EHR e CONTAINS (COMPOSITION c1[...] OR COMPOSITION
  c2[...])` returns the current version of each matching composition, its
  `c1/uid/value` included, and a `FOLDER` branch reads the compositions the
  folder references.
- **`SELECT`** projects values by path. Paths use archetype node ids (`at0004`)
  and RM attribute names (`value/magnitude`); `AS` names a column. A path
  through a repeated node returns one row per node it reaches: selecting the
  systolic and the diastolic of a blood-pressure `EVENT` returns one row per
  event, each pairing that event's own two values, with `null` where an
  event lacks one. Paths that share a prefix share that node in a row, and a
  path that reaches nothing reads `null` without removing the row. The AQL
  specification does not define this row shape; it is this engine's
  documented convention.
- **`WHERE`** filters on typed leaf values, with comparisons, `EXISTS`, `LIKE`,
  `MATCHES`, and boolean combinators. The AQL specification does not say how a
  test behaves on a path that reaches several nodes; this engine's rule is:
  - Every repeated step a `WHERE` path descends, and the `SELECT` has not
    already bound, is bound **once for the whole `WHERE` clause**, the way a
    `SELECT` path binds it: one node per binding, and one `null` binding when
    nothing matches. Steps written identically (predicate included) are one
    binding, so `events[at0006]` and `events` are two.
  - A row is kept when **some** assignment of those bindings makes the whole
    clause true, with SQL's three-valued logic: a test of a `null` value is
    unknown, and an unknown clause does not keep the row.
  - A path that shares a prefix with a selected path reads the node that row
    is bound to.

  The boolean laws therefore hold. `<systolic> >= 140 AND <diastolic> >= 90`
  holds only for an event carrying both values, also under `OR` and `NOT`,
  whether or not the `SELECT` reads the event; `NOT (<systolic> > 140)` holds
  when some event's systolic is 140 or lower, and is unknown when the path
  reaches nothing; `NOT (A OR B)` equals `NOT A AND NOT B`; adding a test with
  `AND` never adds rows. Paths compared with each other, and paths inside a
  function call, read through the same bindings.

  A list inside one node's data (`links`, `context/participations`, the
  `identifiers` of a performer, ...) binds the same way, one **element** per
  binding. `WHERE c/context/participations/function/value = 'surgeon' AND
  c/context/participations/performer/name = 'B'` holds only when one
  participation is the surgeon and is B. A test on an empty list is unknown,
  so `NOT (c/links/target/value = 'x')` drops a composition without links,
  and keeps one with **some** link to another target. That is the rule for the
  systolic above, so `NOT` means one thing for both kinds of list.

  A predicate on a step asks of one element of the list whether it meets a
  comparison, or several joined by `AND` and `OR`, so with `EXISTS` you can
  ask for one, for none and for all:

  | Question | Write |
  |---|---|
  | some link has the target `x` | `c/links/target/value = 'x'` |
  | no link has the target `x` | `NOT EXISTS c/links[target/value = 'x']` |
  | every link has the target `x` | `NOT EXISTS c/links[target/value != 'x']` |
  | one participation is the surgeon and is B | `EXISTS c/context/participations[function/value = 'surgeon' AND performer/name = 'B']` |
  | the surgeon has an identifier `A2` | `EXISTS c/context/participations[function/value = 'surgeon']/performer/identifiers[id = 'A2']` |

  "No" and "every" also hold for a composition without links; add `EXISTS
  c/links` to leave it out. A predicate takes `=`, `!=`, `<`, `<=`, `>` and
  `>=` with a value or a `$parameter`. AQL has no `LIKE` and no
  `MATCHES` value list in a predicate: write the values with `OR`. A predicate
  inside another predicate is refused; name the inner list in the path, as the
  last row does.

  `EXISTS <path>` asks whether the data at that path exists (the AQL
  specification's own definition). It reads through the `SELECT` bindings,
  and otherwise looks at the whole path on its own, outside the clause's
  bindings: `EXISTS` holds when any node on the path carries the data and
  `NOT EXISTS` when none does, whatever the other tests bind.

  A list in a projected path answers one **row** per element, both a list of
  structure nodes (`c/content`, `p/identities`, `.../items`, `.../events`)
  and a list inside one node's data (`links`, `context/participations`,
  `composer/identifiers`, `mappings`, `other_reference_ranges`,
  `feeder_audit/originating_system_item_ids`). AQL 1.1.0 does not say how many
  rows such a path answers, so this is FerroEHR's own decision. A visit with a
  surgeon and an anaesthetist answers two rows:

  ```text
  SELECT c/context/participations/function/value AS role,
         c/context/participations/performer/name AS name
  FROM EHR e CONTAINS COMPOSITION c
  ```

  | role | name |
  |---|---|
  | surgeon | A |
  | anaesthetist | B |

  - Paths over the same list read the same element, so a role stands beside its
    own name, in `SELECT`, `WHERE` and `ORDER BY`. With `WHERE
    c/context/participations/function/value = 'surgeon'` only the first row is
    left.
  - An empty list answers one row with a `null` cell, never no row.
  - A path that ends on the list answers each element whole. To read a list in
    one cell, select the object that holds it: `c/context`, or `s/name` for a
    name with its `mappings`.
  - The references of a folder (`f/items`) to objects you may not read answer
    no row, and a condition, a sort or a count does not see them. A folder
    with only such references answers as an empty one.
  - A list below an element of another list (`participations/performer/identifiers`)
    answers a row per element of the inner list, beside its own outer element.
  - Two different lists answer every combination of their elements, and so do
    two steps over one list with different predicates. Read them in two
    queries when you do not want the combinations.
  - A list you name only in `WHERE` adds no rows. A list you name only in
    `ORDER BY` adds none either and sorts by its first element, so select the
    list you sort on.
  - `LIMIT` and `OFFSET` count the rows. Add a key that tells the elements
    apart to `ORDER BY` when you page through them.

  Paths through different repeated steps of one variable are bound
  independently, so selecting both returns every combination of their nodes.
- **Aggregates read every data item of their path** in the rows `FROM` and
  `WHERE` select: `MAX(<systolic>)` over an observation measured twice sees
  both events, and `COUNT` over a list attribute counts its elements. An item
  counts when some assignment of the `WHERE` bindings, with the steps the
  item shares fixed to its own nodes, makes the clause true, so
  `SELECT COUNT(<systolic>) ... WHERE NOT (<systolic> < 140)` counts exactly
  the readings that selecting `<systolic>` would return. The elements of a list
  inside one node are filtered the same way: `COUNT(<links path>)` under a
  `WHERE` on that path counts the links the clause keeps. An aggregate adds
  no rows, so `COUNT(*)` counts the rows the `WHERE` clause keeps whatever
  other aggregates sit beside it. `MIN` and `MAX` over a date or time compare
  instants and answer the value as it is stored, so `2024-05` stays `2024-05`
  and an offset stays the one it was written with. On a path that may hold any
  data value they answer the first and the last value of `ORDER BY` on that path,
  as a number, a string or the stored date/time: over a whole `DV_QUANTITY` that
  is its magnitude, whatever its units, so over 9000 g and 10 kg `MAX` is 9000.
  Where a path holds more than one unit, narrow it by `value/units` first.
  `COUNT(DISTINCT)` compares numbers by value
  (`120` and `120.0` are one value), a stored JSON `null` counts as no value,
  and `AVG` returns a decimal mean. `SUM` and `AVG` add numbers and amounts:
  over a whole data value they read the magnitude of a `DV_QUANTITY`,
  `DV_COUNT`, `DV_PROPORTION` or `DV_DURATION`, and refuse a date, time,
  date-time, ordinal or any other value with a 400, since the RM defines
  addition for amounts only.
- **`ORDER BY`**, **`LIMIT`**, and **`OFFSET`** behave as you expect. A sort
  key is an identified path, not a column alias (AQL 1.1.0 §ORDER BY). An
  aggregate answers one row, so an `ORDER BY` beside it changes nothing; quantities
  order by their openEHR magnitude semantics. A `DV_DURATION`'s `value` is a
  string and orders as text (`P40D` after `P30M`); the whole `DV_DURATION`
  orders by the duration it names.
- **What is stored decides how it compares.** An `ELEMENT` may hold any data
  value, so on its `value` and on `value/value` FerroEHR looks at the type of
  the stored value, row by row:

  | stored value | compares with | by |
  |---|---|---|
  | `DV_QUANTITY`, `DV_COUNT`, `DV_PROPORTION`, `DV_ORDINAL`, `DV_SCALE`, a whole `DV_DURATION` | a number | its magnitude or value |
  | `DV_DATE`, `DV_DATE_TIME` | an ISO 8601 date or date-time | the instant, whatever the offset, format or precision |
  | `DV_TIME` | an ISO 8601 time | the time with its offset applied, whatever the format or precision |
  | the `value` of a date or time | a string that names neither | its text |
  | the `value` of a text, a URI, a `DV_PARSABLE` or a `DV_DURATION` | a string | its text |
  | the `value` of a `DV_BOOLEAN` | `true` or `false` | the Boolean |

  The same rule holds for a literal, a parameter, another path and a function
  such as `NOW()`, on either side, and `matches {a, b}` answers what
  `= a OR = b` answers. Any other pair is unknown, so neither the comparison
  nor its `NOT` keeps the row. A quoted number still equals the number of an
  ordinal on `value/value` (`= '3'`) and `!=` tells them apart, but a path that
  holds the text `3` is unknown to one that holds the number. A date and a time
  are unknown to each other, under `!=` too, while `value/value != 'unknown'`
  keeps every date. `ORDER BY` sorts dates and
  times first, then numbers, then texts, each by its own order. AQL 1.1.0 does
  not say how values of two types compare; this reading is FerroEHR's own. The
  [changelog](changelog.md) of 6.0.0 lists the queries that gave other rows before,
  each with another way to ask it.
- **Two times with an offset compare on one timeline**: `10:45:00+02:00` is
  `08:45:00Z` and comes before `09:00:00Z`. The openEHR Reference Model asks for
  the offset so that times from different time zones can be compared. FerroEHR's
  own part, on which openEHR is silent: a time without an offset is read in the
  time zone of the database server, and a time does not wrap at midnight, so
  `23:00-05:00` comes after `23:30Z`. A named zone gives its standard time, in
  summer too, since a time alone names no day: on `Europe/Amsterdam`, `10:45` is
  `10:45+01:00`. That is the smaller of the offsets the zone has on 1 January and
  on 1 July of this year. Write the offset where it matters.
  On a path that holds dates alone, a time is before every date.
- **A date is an instant too**, the start of its day: `2026-06-01` is
  `2026-06-01T00:00:00`, a partial date its first day, and a partial time zero in
  what it leaves out, so `2026-06` is the first of June and no later than
  `2026-06-01`. A value without an offset is read in the time zone of the database
  server. openEHR does not say how a partial date or one without an offset
  compares; this reading is FerroEHR's own. On a path that holds a date/time alone,
  such as `c/context/start_time`, a string that is no ISO 8601 date/time, or names
  a day or an hour that does not exist (`2026-02-30`), is refused with a 400.
- **A text such as `2026` or `104500` may be a date and a time.** The stored
  value decides: `= '2026'` finds a `DV_DATE` of 2026, a `DV_TIME` of 20:26 and
  the text `2026`. `'2026-05'` is a month and no time: for 20:26 five hours
  behind UTC, write `'T2026-05'`.
- **Two whole values compare only where openEHR calls them strictly
  comparable**: two of the same type, two `DV_QUANTITY` of the same units and
  units system (UCUM where none is set), two `DV_PROPORTION` of the same
  `type`. So 10 mg and 9 g, or a `DV_DATE` and a `DV_DATE_TIME`, are unknown to
  each other. No unit is converted. A number you write has no unit, so `value > 100` looks at the
  magnitude alone: compare `value/units` beside it. To compare without this
  rule, compare the `magnitude` or the `value` of both.
- **A whole text, code, identifier or Boolean is unknown to a value you
  write**: `c/name = 'Report'`, `c/name != 'Report'` and `c/language = 'en'` keep
  no row, nor does their `NOT`. Name the attribute: `c/name/value != 'Report'`,
  `c/language/code_string = 'en'`. A language is stored in the case it was sent in
  and compared as text, so `'pt-PT'` does not find `pt-pt`: ask for both with
  `matches {'pt-PT', 'pt-pt'}`. The same holds for the `value` of an `ELEMENT`
  and for a whole duration beside a string. AQL does not say how a whole text
  compares; this reading is FerroEHR's own. Two whole texts are unknown to each
  other too: compare `c/name/value = o/name/value`.
- **`LIKE`, the string functions, `ORDER BY`, `MIN` and `MAX` read the string of
  a whole text or code**, and `LIKE` and the string functions the ISO 8601 text
  of a date, a time or a duration, as it is stored: `c/name LIKE 'Rep*'`.
- **`DISTINCT` and `COUNT(DISTINCT)` go by the value as it is stored**:
  `10:00+02:00` and `08:00Z` are one instant to `=` and two values to
  `DISTINCT`.
  A whole object is compared by all it holds: numbers by value, a list in its order, and
  attributes in any order.
  It is compared as it is stored. The content of a contribution its client signed, and a
  draft, are stored as they were sent, so such an object without a `_type` its place
  implies counts apart from the same object with it.
- **An equality of `value/value` with a string** uses an index, for a date with
  every text it may be stored as. A string that can be read as a time
  (`10:45`, `104500`, and also `12` and `2026`) also reads every stored time of the
  node the path names, through an index that holds the times alone. A query that
  names an EHR or an archetype, or has a condition elsewhere, reads those records
  instead.
- **Numbers compare exactly**: a Real literal or parameter compares as the
  decimal written, so a magnitude of 17 significant digits equals the same
  literal. A Boolean compared with a number, or a number with a Boolean, is
  refused with a 400.
- **A `uid/value` predicate on a `COMPOSITION`** (`c[uid/value=$uid]`) selects
  the version it names, as `WHERE c/uid/value = $uid` does. Under `OR` or
  `NOT CONTAINS` the predicate is refused with a 400.
- **A comparison in a predicate answers as the same comparison in `WHERE`**:
  `CONTAINS ELEMENT el[value/magnitude > 100]` compares numbers, a date/time
  compares instants and a whole data value compares with a value of its own
  kind, by the rules above. This holds on every step of a path, a list inside
  one node's data included.
- **A predicate compares two paths of one object**: `ELEMENT
  el[value/magnitude > value/precision]` and `COMPOSITION
  c[context/end_time/value > context/start_time/value]`. Both paths start at the
  object the predicate stands on, and two paths through one list read one item
  of it, as in `WHERE`. So do two conditions that `AND` joins:
  `OBSERVATION o[data/events/time/value >= '2026-01' AND data/events/time/value <
  '2026-02']` asks for one event in January. An `EHR` and a `VERSION` compare two of their own
  attributes the same way. A path of another variable has no place in a
  predicate: compare it in `WHERE`.
- **Every predicate counts, or the query is refused**: a predicate stands on an
  object of the record, on its variable (`c[name/value = 'x']/uid/value`) or on
  a step of its path. An `EHR`, a `VERSION` and a `VERSIONED_OBJECT` take none
  in a path, and a `VERSIONED_OBJECT` none in `FROM`: the query is refused with
  a 400 that names the place. Compare the same path in `WHERE`, as in `WHERE
  vo/uid/value = $uid` or `WHERE e/ehr_status/uid/value = $uid`. An `EHR` and a
  `VERSION` also take a predicate in `FROM`, on their own attributes: `VERSION
  v[commit_audit/change_type/value = 'creation']`, `EHR e[time_created/value >=
  '2026-01']`. A path below `ehr_status` is compared in `WHERE`.
- **A function compares as a literal of the value it gives**: `LENGTH(p) = 2`
  compares numbers, `CONTAINS(p, 'x') = true` Booleans, and a date/time path
  or an `ELEMENT` that holds a date or a time compares with `NOW()`,
  `CURRENT_TIME()` or `SUBSTRING(p, 1, 7)` as with the same text. A text that
  writes no number beside a number, or one other than `true` and `false` beside
  a Boolean, is refused with a 400. A pair that does not compare, such as a magnitude with a
  `CONCAT`, and an argument of another kind, such as `ABS` of a name, are
  refused with a 400 that names the function. Every value may stand where a
  function takes a text, a number as it is written.
- **A function without a result answers `null`**, so one stored value never
  fails the whole query: `MOD(x, 0)`, `SUBSTRING` with a position below 1 or a length
  below 0, and `SUBSTRING` or `ROUND` with a fraction where an Integer stands. A
  comparison with it is unknown and keeps no row. AQL 1.1.0 does not say what
  these answer; this is FerroEHR's own decision.
- **`LIKE` and the string functions read a time the server recorded**
  (`time_committed` of a version, `time_created` of an EHR) as the result set
  writes it: `e/time_created/value LIKE '2026-0?-*'`.
- **`SELECT DISTINCT`** changes no order: `ORDER BY` sorts the rows that are left
  as it sorts them without `DISTINCT`, by the value and not by its text. A sort
  key must be a selected column. Rows with the same selected values are one row,
  which stands where the first of them would. Rows whose keys tie follow their
  selected columns, so pages neither repeat nor skip a row.

### Entries about someone else

An EHR also holds entries about a donor, a foetus or a relative. The RM says
whose an entry is by the class of its `subject`: a `PARTY_SELF` is the patient.
`subject_is_self`, a function of the RM's `ENTRY`, tells you in a path:

```sql
SELECT COUNT(DISTINCT e/ehr_id/value)
FROM EHR e CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]
WHERE o/subject_is_self = true
```

Without the condition the count includes the donor's results. The function
reads the class alone, so it is `false` for a `PARTY_RELATED` whose
relationship is coded `0`, "self". To count those as the patient's too:

```sql
WHERE o/subject_is_self = true
   OR (o/subject/relationship/defining_code/terminology_id/value = 'openehr'
       AND o/subject/relationship/defining_code/code_string = '0')
```

It works in every clause, and in a predicate:
`CONTAINS OBSERVATION o[subject_is_self = true]`. The openEHR texts do not
agree on functions in a path: the BASE Architecture Overview says paths follow
"attribute and function names" (§Paths within Top-level Structures), while AQL
speaks of attributes only. FerroEHR follows the first for this one function
and refuses every other by name, so another server may refuse this path.

## Running a query over HTTP

The query API lives under the base path at `/query/aql`. The simplest form is a
`POST` with a JSON body:

```shell
curl -u ferroehr:ferroehr \
  -H 'Content-Type: application/json' \
  -d '{"q":"SELECT e/ehr_id/value FROM EHR e"}' \
  http://localhost:8080/ferroehr/rest/openehr/v1/query/aql
```

The body fields are:

| Field | Meaning |
|---|---|
| `q` | The AQL text (**required**). |
| `offset` | Rows to skip (default 0). |
| `fetch` | Maximum rows to return. |
| `query_parameters` | An object of named parameter values (see below). |

There is also a `GET /query/aql` form taking `q`, `offset`, `fetch`, an optional
`ehr_id`, and `query_parameters` as query-string parameters, convenient for
simple, cacheable reads.

`offset`, `fetch`, `ehr_id` and named parameters are accepted in the query string
on the `POST` forms too. A value supplied in **both** the body and the URL must
agree; a disagreement is a **400 Bad Request** rather than a silent choice
between them.

The query API is **JSON only** (`Accept: application/json`).

### Scoping to an EHR

You can restrict a query to one EHR without writing the constraint into the AQL:
pass an `ehr_id` query-string parameter, or the `openehr-ehr-id` request header.
Both forms work on **every** execution endpoint: ad-hoc and stored, `GET` and
`POST` alike. (`openEHR-EHR-id` is the deprecated spelling of the same header and
still resolves, HTTP header names being case-insensitive.)

If a request carries **both** forms they must name the **same** EHR; a request
whose parameter and header name **different** EHRs is self-contradictory and is
rejected with a **400 Bad Request**. So is a request repeating the header with
two different values. An empty header value counts as "not supplied" and
conflicts with nothing.

The id must exist: a **malformed** id is a **400**, and a well-formed id that
matches **no EHR** is an honest **404 Not Found** rather than an empty result
set, so a typo cannot masquerade as "no data".

**Name the EHR this way for every query about one patient, also when the AQL text names it**
(`EHR e[ehr_id/value=$ehr_id]`). Only then does the answer tell, in the header `ferroehr-notices`,
what holds of the whole record, such as documents that can be missing or be another patient's:
[what holds of the whole record](using-the-api/resources.md#what-holds-of-the-whole-record).

### What your scopes leave out

A caller with SMART scopes needs an `aql-` scope to run a query and a `composition-`
scope with read permission for the templates it reads.

- **A query that reads what your scopes do not cover answers `403`** and names the scope
  that is missing.
- **A `200` holds the compositions of the templates you may read, and nothing in it says
  that others were left out.** No rows, or a `COUNT` of 0, means: none that you may read.
  Never show it as "no documents". To know what you miss, compare the `composition-`
  scopes you were granted, the `scope` of the token response, with the templates your
  application needs.

Which query needs which scope is on [SMART App
Launch](smart-app-launch.md#what-a-query-returns).

## The result set

A query returns a `RESULT_SET`: a description of the columns and an array of row
tuples.

```json
{
  "meta": {
    "_type": "RESULTSET",
    "_schema_version": "1.0.0",
    "_created": "…",
    "_executed_aql": "SELECT e/ehr_id/value FROM EHR e"
  },
  "q": "SELECT e/ehr_id/value FROM EHR e",
  "columns": [
    { "name": "#0", "path": "/ehr_id/value" }
  ],
  "rows": [
    [ "7d44b88c-4199-4bad-9764-5da0e2a97441" ],
    [ "b1e2c3d4-5678-90ab-cdef-1234567890ab" ]
  ]
}
```

Each entry in `columns` names the column (the `AS` alias, or `#<index>` when you
did not alias it) and its `path`. Each row in `rows` is an array of cells, one
per column in column order. A cell can be a scalar or a full RM object (for
example `{"_type":"DV_TEXT","value":"Labs"}`) depending on what you selected. A
stored-query execution additionally carries the query's `name`.

The `meta` block's `_executed_aql` field is the AQL the server actually ran, with
your named parameters substituted in as literals. Paste it straight back into an
ad-hoc query when debugging a parameterised call. The top-level `q` keeps the
text exactly as you submitted it, and `_created` stamps when this response was
produced.

Query responses carry a weak **`ETag`** that is a content digest of the result
set: two runs returning identical results carry the identical tag, so a client
can cheaply detect "nothing changed" between polls. The digest deliberately
covers the query, the executed AQL, the columns and the rows, and **not** the
per-response `_created` stamp, so an unchanged result does not mint a new tag
every second.

## Parameters

Parameterise a query with named placeholders (a name preceded by a dollar sign)
and supply the values in `query_parameters`. This is the safe way to inject
values, with no string concatenation:

```shell
curl -u ferroehr:ferroehr -H 'Content-Type: application/json' -d '{
  "q": "SELECT c FROM EHR e CONTAINS COMPOSITION c WHERE c/name/value = $name",
  "query_parameters": { "name": "Vital signs" }
}' http://localhost:8080/ferroehr/rest/openehr/v1/query/aql
```

On the URL, each parameter can also be its **own query-string key**, which is
the form the openEHR request documentation shows. Write a space as `%20`: a `+` in
the URL is a plus sign (RFC 3986), and `curl --data-urlencode` writes a space as `+`:

```shell
curl -u ferroehr:ferroehr \
  'http://localhost:8080/ferroehr/rest/openehr/v1/query/aql?q=SELECT%20c%20FROM%20EHR%20e%20CONTAINS%20COMPOSITION%20c%20WHERE%20c/name/value%20=%20$name&name=Vital%20signs'
```

Four details about the URL form: the leading `$` is optional (`$name` and `name`
bind the same parameter); a value in double quotes binds the JSON string it
denotes, so `uid="123"` binds the text `123`, as `{"uid": "123"}` does in a
`POST` body (a value that only starts with a quote keeps its text); any other
value that parses as a JSON scalar binds as that type (`36` as a number, `true`
as a boolean) while everything else binds as text; and the reserved keys `q`, `offset`, `fetch`, `ehr_id` and `query_parameters` are
request controls, never parameters. A parameter given twice is a **400**, also as
`$name` beside `name`, or as its own key and inside `query_parameters`.

## Narrowing a query to your caseload

A professional's worklist ("my patients") is a query narrowed to your
[caseload](care-relationships.md#the-caseload). FerroEHR takes three
members beside `q` in the JSON body of `POST /query/aql` and of a stored
query's `POST` execution. They are a FerroEHR extension (the draft access
control package, Queries and the Caseload); the AQL text stays standard and
portable.

| Member | Values | Meaning |
|---|---|---|
| `caseload` | `direct`, `team`, `all`, `none` (default) | `direct`: relationships that name you or a `ROLE` you perform; `team`: relationships that name a care team or unit you are a member of; `all`: either. |
| `caseload_roles` | a list of role codes | Narrows further to relationships in one of these roles, each `terminology::code` (such as `local::lead`) or a bare code of `HL7_ParticipationType` (such as `RESP`). Absent means any role. |
| `caseload_episodes` | a list of episodes, each `issuer\|id` | Narrows each EHR of the caseload to the data placed in one of these episodes, the data placed in none and the data your access policy's `episode_shared` names. Absent means every episode your relationships cover. |

```json
POST /ferroehr/rest/openehr/v1/query/aql
{
  "q": "SELECT e/ehr_id/value, c/uid/value FROM EHR e CONTAINS COMPOSITION c",
  "caseload": "direct",
  "caseload_roles": ["HL7_ParticipationType::RESP"]
}
```

- The caseload only narrows. The access decision still applies to every
  row, so a record you may not read never appears, whatever the members say.
- The narrowing is a condition of the query's one SQL statement, so `COUNT`,
  `LIMIT`, `offset` and `fetch` see only the narrowed rows.
- A relationship counts while it is live, with the access policy's
  `relationship_grace` after its end, for a provider you act for, as the
  access decision counts it. A self-declared relationship is never part of a
  caseload, and neither is one you wrote naming yourself.
- `400` names the member for an unknown value, for `caseload_roles` or
  `caseload_episodes` without a caseload or with `none`, for an episode none
  of your live care relationships names, for an access policy whose `caseload` is `false`,
  for a declared purpose outside the policy's `care_purposes`, and for a
  query rooted at a demographic class, which reads no EHR.
- A `GET` execution takes no caseload: every member of its query string stays
  an AQL parameter bind.

## Stored queries

You can register a query once, under a qualified name and version, and execute it
by name later. Storing is done through the definition API with the AQL as a
plain-text body; executing is done through the query API.

```shell
# Store a query as org.example::bp_over, version 1.0.0
curl -u ferroehr:ferroehr -X PUT -i \
  -H 'Content-Type: text/plain' \
  --data-binary 'SELECT o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude FROM EHR e CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2]' \
  http://localhost:8080/ferroehr/rest/openehr/v1/definition/query/org.example::bp_over/1.0.0

# List and fetch stored queries
curl -u ferroehr:ferroehr \
  http://localhost:8080/ferroehr/rest/openehr/v1/definition/query/org.example::bp_over

# Execute it
curl -u ferroehr:ferroehr \
  http://localhost:8080/ferroehr/rest/openehr/v1/query/org.example::bp_over/1.0.0
```

**Storing.** Both store forms answer **200 OK** with an empty body and a
`Location` header naming exactly the version that was written:

- `PUT /definition/query/{name}/{version}` stores at that exact SemVer. The pair
  is immutable (re-storing an existing `(name, version)` is a **409 Conflict**,
  never an overwrite) and a partial or malformed version segment is a **400**.
- `PUT /definition/query/{name}` (no version) stores or updates at the default
  version `1.0.0`.

The body must be `text/plain`: declaring another media type is a **415**, and an
absent `Content-Type` reads as the plain-text body. The AQL is parsed at store
time, so a syntactically invalid query is rejected **400**; the server never
stores a query it cannot execute. An optional `query_type` parameter names the
formalism, default `AQL` (case-insensitive); anything else is rejected **400**
with an honest "unsupported formalism" message rather than a misleading "invalid
AQL".

**Naming.** The qualified name is `[{namespace}::]{query-name}`, each part over
the characters `a-z`, `A-Z`, `0-9`, `_`, `.` and `-`; a name outside that
grammar, a three-part `{namespace}::{formalism}::{query-name}` included, is a
**400**, and the formalism goes in the `query_type` parameter. The namespace is optional: a bare name is stored under the assumed namespace
`misc`, so `my_compositions` and `misc::my_compositions` are the same query and
listings show the qualified form. Identity is case-insensitive while the casing
you stored is preserved. The query-name `aql` is **reserved** (case-insensitive; it would collide with
the ad-hoc `/query/aql` route) and is rejected with a
**400**.

**Reading and executing.**

- `GET /definition/query/{pattern}` lists every version of the queries the
  pattern matches, where an empty part is a wildcard: `org.example` lists the
  names that start with `org.example`, `org.example::` every query in that
  namespace, `org.example::bp` the names in it that start with `bp`, and
  `::bp` the names that start with `bp` in any namespace. `GET
  /definition/query` (no name at all) lists every stored query, a FerroEHR
  convenience, since the openEHR API defines only the named form.
- `GET /definition/query/{name}/{version}` fetches one, by exact SemVer or by
  prefix (`1`, `1.0` → the highest matching stored version).
- `GET|POST /query/{name}` executes the **latest** version;
  `GET|POST /query/{name}/{version}` executes that version, again by exact SemVer
  or prefix. Both take the same `offset`, `fetch`, `ehr_id` and named parameters
  as ad-hoc queries; a `POST` body of `{}` executes a parameterless stored query.
- A `{version}` segment on these reads that is no SemVer and no `{major}` or
  `{major}.{minor}` prefix (`v1.x`, `01`) is a **400**; a well-formed version
  that is not stored is a **404**.

A stored query's definition holds no personal health data, so storing,
listing and reading one writes a system record and no access-log entry;
running it is an access to EHR data and is logged as one
([Access log](access-log.md)).

No route deletes a stored query. An operator does it with
`ferroehr definitions delete-query`
([Admin & messaging APIs](operations-admin-apis.md)).

## Cohort queries across the pseudonymisation boundary

Some questions are about a population rather than a patient: the blood pressures
of everyone in a city, the medication history of an age band, the readmissions
of the people one organisation cares for. Answering them normally means someone
producing a list of patient identifiers first, which is exactly the disclosure
the split between clinical and demographic storage exists to avoid.

`POST /ferroehr/rest/extensions/v1/query/cohort` answers them without producing that list. It is a FerroEHR
extension; no openEHR spec governs it: AQL is defined over the clinical domain
and has no demographic source, and ITS-REST publishes an ad-hoc and a stored
query and nothing else.

**How it runs.** Three steps:

1. A predicate from the deployment's allow-list selects **parties** in the
   demographic domain. It reads one archetype leaf and returns identifiers,
   nothing else: no name, address or national identifier leaves that domain.
2. Those parties resolve to **EHRs** two ways, and an EHR reached both ways
   counts once. One is the EHR whose `EHR_STATUS.subject` names the party:
   the `external_ref` whose `id.value` is the party's uid without
   `::<system>::<version>`, the reference `POST /ehr` stores. The other is
   the EHR of each record subject a selected `PERSON` declares (an `ELEMENT`
   in its `details` named `openehr_access::record_subject` whose value is a
   `DV_IDENTIFIER`), which the `[pixm]` provider resolves as it resolves a
   named subject, below. Identifiers in, identifiers out: a record subject
   reaches the provider and never you.
3. Your AQL runs on the clinical pool, scoped to exactly those EHRs.

The demographic and the clinical statements never meet. With
`[database.party] url` set, each pool authenticates as a role revoked from the
other, and the server refuses to boot if one can read across. You never receive a party
identifier: the response carries what your AQL projected, plus counts.

**The allow-list.** A cohort predicate can only name something the deployment
declared, under `[privacy.cohort.predicates]`; the surface is off until at least one is
bound, and the route answers `404` until then. Five keys are bindable:
`city`, `postcode_area`, `sex`, `age_band` and `organisation`. Each binding
names the archetype of the leaf's nearest archetyped ancestor, the leaf's
node code (an ADL 1.4 at-code such as `at0012`, or an ADL 2 id-code such as
`id5`), and how a value is matched. See
[Privacy & data minimisation](installation/config-privacy.md#privacycohort) for the
keys and their defaults.

**Naming subjects by identifier.** With `[privacy.cohort] subjects = true` a request
may carry `subjects`, a list of `{ "id": …, "namespace": … }` identifiers in
any identifier domain (an optional `type` defaults to `PERSON`). Each one
resolves to the EHR whose `EHR_STATUS.subject.external_ref` names it, after the
`[pixm]` provider has put it in the clinical domain, and the result
intersects with what `cohort` selects. Under `subject_index = "local"` the
identifier names itself, so an EHR created over `POST /ehr` with that subject
in its `EHR_STATUS` is found. Under an IHE patient identity source FerroEHR
asks the PIX Manager to translate the identifier forward into its own clinical
domain (ITI-83 with `targetSystem` set to that domain) and finds the EHR whose
`EHR_STATUS` carries that pseudonym. A subject no EHR belongs to adds nothing. A subject
that cannot be resolved, because the identity source fails or no provider is
installed, fails the whole query rather than shrinking the cohort.

**Under an IHE patient identity source** an `EHR_STATUS` names its patient
by the clinical pseudonym, never by a party of this server, and FerroEHR never
asks the source to translate a pseudonym back into another domain (openEHR RM
`EHR_STATUS.subject`; GDPR Art. 4(5) and Art. 25). So a predicate reaches
EHRs there only through the record subjects of the `PERSON`s it selects: a
record subject already in the clinical domain names its EHR, and any other is
translated forward by the PIX Manager, as a named subject is. A `PERSON` that
declares no record subject adds no EHR. The cohort digest takes each subject
by its namespace alone, so the access record carries no identifier value.

**Running one.**

```shell
curl -u ferroehr:ferroehr -X POST \
  -H 'Content-Type: application/json' \
  -d '{
        "q": "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c",
        "cohort": [{ "name": "city", "value": "Groningen" }],
        "purpose": "secondary-use",
        "fetch": 100
      }' \
  http://localhost:8080/ferroehr/rest/extensions/v1/query/cohort
```

`q`, `offset`, `fetch` and `query_parameters` mean what they mean on the ad-hoc
body. There is no `ehr_id`: the cohort **is** the scope, and supplying one is a
`400`. A record's person, their representative and a token confined to one
patient's EHR are refused with `403`, since a cohort is about others. Several `cohort` entries **intersect**: city *and* sex, not city *or*
sex.

The response is an ordinary `RESULT_SET` with one extra block:

```json
{
  "meta": {
    "_type": "RESULTSET",
    "cohort": {
      "size": 412,
      "served_ehrs": 388,
      "suppressed": false,
      "definition": "9f2c…"
    }
  },
  "rows": [["8849fd1e-…::local::1"]]
}
```

`size` is how many EHRs the cohort resolved to, of those you may see,
`served_ehrs` how many the rows actually came from, and `definition` a SHA-256
digest of the predicate list:
the cohort's identity, carrying none of its values.

**Small-cell suppression.** A result set narrow enough to name one person
re-identifies that person out of content you hold no individual entitlement to.
When fewer EHRs are served than `privacy.cohort.small_cell_threshold` (default `5`), the
rows are withheld and `suppressed` is `true`. The response says so rather than
looking like an empty cohort: a caller who cannot tell the two apart will keep
widening the predicate until the boundary leaks. Set the threshold to `0` to
disable suppression.

**The access record.** Every execution, suppressed and failed ones included,
records one `linkage`-domain access event naming the cohort by its digest, the
purpose you declared, and how many EHRs were served. A crossing of this boundary
that nobody can reconstruct afterwards is what the access log exists to prevent.
The predicate values are never recorded: they *are* the cohort, and a trail
carrying them would be a second copy of it.

**Limits.** A predicate matching more than `privacy.cohort.max_cohort_size` parties
(default `100000`) is refused `422` rather than truncated: a silently shortened
cohort is a wrong denominator with nothing on the wire to say so. More named
subjects than that ceiling are refused the same way. An unbound predicate
name, a malformed age band (the form is `<min>-<max>` whole years, both
inclusive), or a request with neither a predicate nor a subject is a `400`.
A record subject the provider cannot resolve fails the query, as a named
subject does. An empty
cohort runs no AQL and answers an empty result set.

**Measured.** The committed record `docs/benchmarks/cohort/record.json`
in the repository (produced by the ignored `cohort_bench` test, not by the
conformance instrument) measures the whole call, predicate to result set, over
a corpus of 100 000 parties, each the subject of one EHR holding one
composition, seeded through the service API, with the database in a local
container. Selecting one composition path per EHR:

{{#include ../generated/cohort-bench.md}}

The difference between the statement times and the wall clock is result
assembly and the access records. In the recorded plans both statements run on
indexes, and no sequential scan appears. The record names the commit it was
measured at, and the storage has changed since; a re-run replaces it.

## Queries rooted at a demographic class

The Demographic API reads a party by its identifier and has no search. To find
a party or a relationship by what it holds, such as an identifier in its
`details`, FerroEHR serves a subset of the experimental AQL demographic
extension on the same `POST /query/aql` and `GET /query/aql` routes. No openEHR
specification governs it: QUERY 1.1 lets `FROM` name any Reference Model class
but gives semantics only to the clinical repository, so everything below is
FerroEHR's own design, and the extension may change.

```
SELECT p/uid/value
FROM PERSON p
WHERE p/details[at0001]/items[at0002]/value/id = $identifier
ORDER BY p/uid/value
```

**The grammar served.** The query is ordinary AQL 1.1 syntax with these rules on
the `FROM` clause:

- The outermost class is a demographic root, optionally under a `VERSION`
  class, and it is the only demographic class at the root of the query. The
  roots served are:

  | Root | What it reads |
  |---|---|
  | `PERSON`, `ORGANISATION`, `GROUP`, `AGENT`, `ROLE` | the parties of that class |
  | `ACTOR` | every `PERSON`, `ORGANISATION`, `GROUP` and `AGENT` |
  | `PARTY` | every party of the five classes |
  | `PARTY_RELATIONSHIP` | the relationships stored as their own object on FerroEHR's relationship routes |

  The abstract `PARTY` and `ACTOR` cover the concrete classes the RM places
  below them, so `FROM PARTY p WHERE …` finds a party by an identifier
  without knowing its class. Every root reads parties of any archetype. A
  relationship held inside its source party's `relationships` is part of that
  party, so you read it through a path such as
  `p/relationships[at0030]/target/id/value`, never as a root.
- Below it, `CONTAINS` may name the content classes a party holds: `CLUSTER`,
  `ELEMENT`, the item structures, and the party containers `PARTY_IDENTITY`,
  `CONTACT`, `ADDRESS` and `CAPABILITY`, with archetype and node predicates as
  usual, for example
  `CONTAINS CLUSTER c[openEHR-DEMOGRAPHIC-CLUSTER.person_identifier.v2]`.
- `SELECT`, `WHERE` and `ORDER BY` take paths inside the party: its `details`
  tree, its `identities`, `contacts` (with their `addresses`) and
  `capabilities` (with their `credentials`), its `relationships` and
  `roles`, `p/uid/value`, and the whole party (`SELECT p`). A path through any of
  these lists answers a row per element, as above. Named parameters, `LIMIT`/`OFFSET`, the REST
  `offset` and `fetch`, and the functions and aggregates of the clinical
  envelope apply unchanged.

**What a row is.** The query reads the latest version of each party. A
logically deleted party, and a party under a restriction of processing, answers
no row. `p/uid/value` is the version identifier the Demographic API returns.

**What is refused.** Each of these is a **400 Bad Request** naming the
construct, so you can tell a refusal from an empty result:

- a demographic class anywhere but the root, or a second one, including
  `PARTY p CONTAINS PARTY_RELATIONSHIP r`;
- a `PARTY_RELATIONSHIP` root that names an `EHR`, because a relationship is
  the subject of no EHR;
- a query that names `EHR` or a clinical versioned object such as
  `COMPOSITION` anywhere but directly under the root (see the join below);
- an `ehr_id` scope (query parameter or `openehr-ehr-id` header), because a
  party is in no EHR.

**Joining a party to its EHR.** An `EHR` operand directly under the root
reaches the EHR the party is the subject of:

```
SELECT p/uid/value, c/name/value
FROM PERSON p CONTAINS EHR e CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.encounter.v1]
WHERE p/details[at0001]/items[at0002]/value/id = $identifier
ORDER BY c/context/start_time/value DESC
```

A party is the subject of an EHR when the EHR's current `EHR_STATUS.subject`
is a `PARTY_SELF` whose `external_ref` names the party: its `id.value` is the
party's uid without `::<system>::<version>`, and its `type` is the root class
or one of its abstract RM ancestors (`ACTOR` for `PERSON`, `ORGANISATION`,
`GROUP` and `AGENT`, `PARTY` for all five). Under the abstract `PARTY` or
`ACTOR` root each party joins under its own class, so a reference that names
a `PERSON` as an `ORGANISATION` joins under no root. This is the reference `POST /ehr` stores, so an EHR
created with that subject joins with no other call.

The `namespace` of the reference is not
compared: BASE `OBJECT_REF.namespace` takes any name a deployment chooses
(`local`, `demographic`, or your own), and the id and the class already name
one party. A deployment that pseudonymises the subject stores a pseudonym in
`id.value`, and a pseudonym is not a party uid, so its EHRs do not join.

Party classes may sit beside the `EHR` in an `AND`
(`PERSON p CONTAINS (CLUSTER id[…] AND EHR e CONTAINS COMPOSITION c)`). A row
is a party row together with a clinical row of an EHR that party is the subject
of, so a party with no EHR, and an EHR whose subject has no party, answer no
row. FerroEHR runs the query as three statements, each on one database
credential: the party half, the EHRs whose subject names those parties, and
the clinical half scoped to those EHRs. With SMART scopes the join needs `composition-*` with
read permission, since it reads the subject of the `EHR_STATUS`. It
then joins, orders and pages the rows. The rules that follow:

- each column, each `WHERE` condition joined by `AND`, and each `ORDER BY` key
  reads one side only, the party or the EHR; a condition comparing the two, or
  an `OR` across them, is a **400**;
- aggregates and `SELECT DISTINCT` are a **400**;
- each half, and the joined rows, may hold at most `record.query.max_result_rows`
  rows; above that the query is a **400** asking you to narrow it, never a
  shortened answer;
- the clinical half carries your per-EHR access decision as any query does, and the party read and the crossing to the EHRs each leave
  an access record in their own domain.

**Who may run it.** The query runs under the authorisation of a Demographic API
read: the role check that admits a party read admits the query, and the per-EHR
access decision, which governs EHR content, does not apply to parties. The SMART `aql-…` scopes that govern every
query still apply. The query runs on the demographic database credential, and
its access record is filed under the demographic domain with the number of rows
served. The record names each party the answer came from, also when the query
shows only a part of it, and an aggregate names every party it read: a query
that served several writes one access-log entry with a member per party, and one
that served a single party writes the record a read of that party by its id
does ([the access log](access-log.md)). A care relationship is
recorded by its subject, and a query joined to an EHR by the EHR. Recording
never changes the answer: it refuses, limits and orders nothing. A `SELECT
DISTINCT` that does not select the `uid/value` of its parties cannot say which
they were, and an aggregate that
read more than 10,000 rows does not name them; the one record of the statement [says
so](audit.md#what-a-querys-record-does-not-name) (`parties_unnamed` in its
`summary`).

**Policy parties.** A caller without the administrator role never receives
a policy party through any root: a system's `AGENT`, a policy `ROLE`, an
acts-for `PARTY_RELATIONSHIP`, or a party that holds an acts-for
relationship. The rule applies under every root, the abstract `PARTY` and
`ACTOR` included, to the nodes reached through `CONTAINS` and to the party
half of a join, and counts, pages and aggregates see only what you may read
([Operational policy](operational-policy.md) has the rule in full).

## Querying the access log

The access log is queryable with AQL as its own top-level class,
`ACCESS_LOG_ENTRY`, on the same `POST /query/aql` and `GET /query/aql` routes
and through stored queries. It serves review and analysis of the log (EHDS
Annex II 3.3) and record demerging. No openEHR specification defines AQL over an
access log: the class comes from the draft access-log model FerroEHR proposes,
and everything below is FerroEHR's own design.

```
SELECT l/time_recorded/value, l/ehr_id/value, l/accessor/party/external_ref/id/value
FROM ACCESS_LOG_ENTRY l
WHERE l/items/version_id/value = $version
ORDER BY l/time_recorded/value DESC
```

**The class stands alone.** `ACCESS_LOG_ENTRY` is the one class of its `FROM`
clause. It never appears inside an `EHR` containment, it never contains an
`EHR` or any other class, and it takes no predicate in `FROM`, so no query
returns log entries and clinical data in one result. A query that breaks this
gets `400` with a message naming the rule.

**Who may run it, and what they see.** The log has its own access control,
apart from any clinical query right, and the query follows the rules of the
[access log's own resources](access-log.md#reading-the-access-log-over-its-rest):

| Caller | Reads |
|---|---|
| A caller the admin class admits | every EHR's entries in the full view; an `ehr_id` scope narrows them |
| The patient, or a representative bound to them | the entries of the EHR they are confined to, named by `ehr_id`, or for a person without an EHR those that name their `PERSON`, in the subject view, without those about data held from them; for a representative also [without those the directives of the record keep from them](access-log.md#reading-the-access-log-over-its-rest) |
| Anyone else | nothing: `403` |

In the subject view a path the view leaves out (the credential, the delegation,
the binding, the channel, the query text and digest, the security labels,
`other_details`, each origin's endpoint and the link) reads as absent: its
column is `null` and a condition on it matches nothing, so it cannot be probed
through `WHERE`. An accessor member the access policy's EHDS Art. 9(3)
restrictions withhold is left out of the column for the accessor kinds they
name, and reads as absent in a condition for every entry, since a condition
cannot tell the kinds apart without reading the member. A person without an
EHR, whose login is bound to a `PERSON`, reads the entries that name that
`PERSON` with a query that names no `ehr_id`. For a person who has an EHR such a
query is refused with `403`, whatever they sign in with, and so is any other
query of a person that names no EHR. A person who scopes
another EHR gets `404`. The SMART `aql-…`
scopes that govern every query still apply.

**Paths and conditions.** Paths name the entry's attributes as the draft model
defines them, checked against that model. A path that crosses a list, such as
`l/items/version_id/value`, answers a row per element, as a list in a
composition does: the paths over one list read one element, in `SELECT` and in
`WHERE`, an empty list answers one row with a `null` cell, and a condition on it
is unknown. The rows of one entry come in the order of its list, and `LIMIT`
and `fetch` count rows. `WHERE` takes the comparison
operators, `LIKE`, `matches` over a value list, `EXISTS`, `AND`, `OR` and `NOT`;
`ORDER BY`, `LIMIT`, `OFFSET` and the `offset` and `fetch` parameters page the
entries as they page any query. Without `ORDER BY` the newest entries come
first. `l/time_recorded/value` compares as an instant, written as an ISO 8601
date-time with its offset. A predicate on a step, such as
`NOT EXISTS l/items[rm_type = 'COMPOSITION']`, asks of one element as it does
in a composition. Aggregates, functions, `SELECT DISTINCT`, a predicate on the
variable (`l[...]`) and `TERMINOLOGY()` are refused.

**Every query is recorded.** A query of the log is a read of the log, and it
writes its own access-log entry: the action `read`, the query named by its
digest, and for the person the log of their EHR.

## Version scope: LATEST_VERSION and ALL_VERSIONS

By default a query sees the **latest** version of each object. FerroEHR also
supports querying the **entire version history**.
Wrap a source in `VERSION` and choose the scope:

```text
SELECT v/commit_audit/time_committed, c/name/value
FROM EHR e
    CONTAINS VERSION v[ALL_VERSIONS]
        CONTAINS COMPOSITION c
```

`LATEST_VERSION` (the default) reads the version of each object that was added
last. That is a branch version (`…::2.1.1`) when a version received from another
system was changed here, and the received one is then read with `ALL_VERSIONS`.
A version is named by its id, on the trunk or a branch:
`VERSION v[uid/value = '…::2.1.1']`.
`ALL_VERSIONS` reads across history (including branch versions, where a version
tree has any) so you can see how a record changed over time. A standard
predicate on a version attribute selects the versions it holds for, with the
operator you write: `VERSION v[commit_audit/time_committed/value > $t]` reads
every version committed after `$t`, and `>=`, `=`, `<`, `<=` and `!=` read the
versions their comparison admits. The bound is an ISO 8601 date, time or
date-time; a number, boolean or `NULL` literal there, or a string no ISO 8601
form reads, is refused with **400**. The `VERSION` variable also exposes commit
metadata: the audit, the committed time, and the version uid.

A `VERSION` needs no class below it. `EHR e CONTAINS VERSION v` answers the
versions of every object the EHR holds: its compositions, its `EHR_STATUS`,
its directory and its `EHR_ACCESS`, as far as you may read each. That
includes the version that logically deletes an object, whose lifecycle state has
the code `523`; a class named below the `VERSION` leaves that version out, since
it has no content.

```text
SELECT v/commit_audit/time_committed/value, v/commit_audit/change_type/value,
       v/contribution/id/value
FROM EHR e
    CONTAINS VERSION v[ALL_VERSIONS]
ORDER BY v/commit_audit/time_committed/value DESC
```

A `VERSION` stands under `OR` and `NOT CONTAINS` like any other class. This
finds the EHRs that never held a composition, a deleted one included:

```text
SELECT e/ehr_id/value
FROM EHR e
    NOT CONTAINS VERSION v[ALL_VERSIONS]
        CONTAINS COMPOSITION c
```

Without `ALL_VERSIONS` it asks of the latest versions, so an EHR whose
compositions are all deleted is found too. What a `VERSION` contains is asked of
one version, under `CONTAINS`, `OR` and `NOT CONTAINS` alike: with an `AND` below
it, one version has to hold both, and `VERSION v[ALL_VERSIONS] CONTAINS
(OBSERVATION a AND OBSERVATION b)` answers no pair from two versions or two
compositions.
`CONTAINS` takes the whole `AND` or `OR` that follows it, so put a `VERSION` with
a class below it in parentheses: `EHR e CONTAINS ((VERSION v CONTAINS
COMPOSITION c) OR FOLDER f)`. A version you may not read, a restricted one and an
archived one count as not there, in every form. A version whose attribute is
absent meets no predicate on it. `VERSION v NOT CONTAINS COMPOSITION c` answers
the versions without one, a deleting version included.

A `VERSION` stands under the EHR, under a `VERSIONED_OBJECT`, or, with a class
below it, under a `FOLDER`, whose references it follows within its EHR. Any other
class of the record holds no version, and `COMPOSITION c CONTAINS VERSION v` is
refused with a **400** that names both. Three forms have a meaning and are not
supported yet; they are refused with a **400** too:

- `VERSION v CONTAINS VERSION w`, an imported version and the original in it;
- `FOLDER f CONTAINS VERSION v CONTAINS OBSERVATION o`. Name the composition
  between them: `FOLDER f CONTAINS VERSION v CONTAINS COMPOSITION c CONTAINS
  OBSERVATION o`;
- a `VERSIONED_OBJECT` over a `VERSION` under `NOT CONTAINS`, `AND` or `OR`.

What a `VERSION` selects, by a predicate or by `ALL_VERSIONS`, is versions of the
object below it. When that is a `FOLDER`, what the folder refers to is another
object, and is read at its latest version: `VERSION v[uid/value = '…'] CONTAINS
FOLDER f CONTAINS COMPOSITION c` answers the current compositions of that version
of the folder. A folder nested in it is part of the same version. To read every
version of what a folder refers to, name them: `FOLDER f CONTAINS VERSION
v[ALL_VERSIONS] CONTAINS COMPOSITION c`. An older version asked for by its uid
below the folder answers nothing, in the predicate and in `WHERE`; `FOLDER f
CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c[uid/value = '…']` answers
it.

A `VERSIONED_OBJECT` operand between the EHR and the version names the
versioned object itself. Its variable answers `uid/value`, the object id every
version of it shares, and `owner_id/id/value`, the EHR that owns it; any other
path on it is refused. It sets no version scope of its own: the `VERSION`
below it does.

```text
SELECT vo/uid/value, v/uid/value, c/name/value
FROM EHR e
    CONTAINS VERSIONED_OBJECT vo
        CONTAINS VERSION v[ALL_VERSIONS]
            CONTAINS COMPOSITION c
```

### VERSION paths

A `VERSION` variable answers these paths:

| Path | Reads |
|---|---|
| `uid/value` | the version id, `object_id::creating_system_id::version_tree_id` |
| `contribution/id/value` | the CONTRIBUTION the version was committed in |
| `lifecycle_state/value`, `lifecycle_state/defining_code/code_string`, `lifecycle_state/defining_code/terminology_id/value` | the lifecycle state as text, code or terminology |
| `commit_audit/time_committed`, `commit_audit/time_committed/value`, `commit_audit/system_id`, `commit_audit/committer` | the commit audit |
| `commit_audit/committer/name`, `commit_audit/committer/external_ref/id/value`, `.../external_ref/namespace`, `.../external_ref/type` | the committer's name and the party it refers to; empty where the committer holds none, as a `PARTY_SELF` has no name |
| `commit_audit/change_type/value`, `.../defining_code/code_string`, `.../defining_code/terminology_id/value` | the audit change type as text, code or terminology |
| `commit_audit/description`, `commit_audit/description/value`, `.../defining_code/code_string`, `.../defining_code/terminology_id/value` | the audit description |
| `commit_audit/is_pending`, `commit_audit/reason`, `commit_audit/reason/value` | the `ATTESTATION` attributes of a commit audit that is an `ATTESTATION`; empty on a plain `AUDIT_DETAILS` |
| `attestations`, `attestations[<predicate>]`, `attestations/<path>` | the version's `ATTESTATION`s, see below |
| `LAST(v/attestations/<path>)` | the path on the most recent `ATTESTATION`, a FerroEHR extension function |

Any other path on a `VERSION` variable is refused with a typed error.

The `value` of a lifecycle state or a change type is the text its committer
stated, such as "aanmaak", and the English rubric when it stated none. A
condition on the `value` compares that text alone. `change_type/value =
'creation'` misses a creation stated as "aanmaak" or "Creation", and
`lifecycle_state/value != 'deleted'` lets a deletion stated as "verwijderd"
through. Compare the code, in stored queries as well: `249` is a creation and
`523` a deletion.

```text
SELECT v/uid/value
FROM EHR e CONTAINS VERSION v
WHERE v/lifecycle_state/defining_code/code_string != '523'
```

### Attestations and the review worklist

A version carries the attestations committed with it and every attestation
added to it afterwards through a `666|attestation|` contribution (RM common,
change control package, §Attestation). `ATTESTATION` is not `LOCATABLE`, so
you reach it by path from the `VERSION` variable, not with
`CONTAINS ATTESTATION`. A path below `attestations` is any attribute of
`ATTESTATION`: `is_pending`, `reason/value`, `proof`, `items/value`,
`committer/name`, `time_committed/value` and the others the class declares.
Selected without `LAST`, the attestations of a version are one cell with the
array of the values the path reaches, and a condition holds when any of them
meets it.

When a pending attestation is signed, the RM adds a second `ATTESTATION`
with `is_pending = false` and keeps the pending one. A version that was
signed can also be marked pending again later, when further action turns out
to be needed. Only the most recent attestation says whether a version waits
for signature, so the review worklist reads that one:

```text
SELECT e/ehr_id/value, c/uid/value, v/commit_audit/time_committed
FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c
WHERE LAST(v/attestations/is_pending) = true
```

`LAST(<path below v/attestations>)` reads the path off the most recent
attestation of the version: the last one in the list, those committed with
the version first and then in commit order. A predicate on `attestations`
filters first, so `LAST(v/attestations[reason/value='authorisation']/is_pending)`
reads the latest attestation with that reason. `SELECT LAST(v/attestations)`
returns the latest `ATTESTATION`. On a version with no attestation it reads
nothing, so the comparison keeps no row. `LAST` takes exactly one path below
`attestations`; any other argument is refused.

> **`LAST` is a FerroEHR extension.** AQL 1.1.0 has no way to select the last
> element of a list. It admits functions an implementation adds (QUERY,
> §Functions), and `LAST` is one. Another CDR refuses the query as an unknown
> function. FerroEHR follows a standard form once a later AQL release
> defines one.

`EXISTS v/attestations[is_pending=true] AND NOT EXISTS
v/attestations[is_pending=false]` is portable AQL. It finds versions that
were marked pending and never signed, but it misses a version that was
signed and then marked pending again, so it is not the worklist.

- **`SELECT v/attestations`** returns the version's attestations as one flat
  list in one cell, each the `ATTESTATION` the version read returns, those
  committed with the version first, then in commit order. A path below it
  returns the flat list of that attribute, one entry per attestation that
  has it, so `v/attestations/committer/name` over two attestations answers
  `["A", "B"]`. A version with no attestation answers `null` in each of
  these columns, never `[]`.
- **A predicate on `attestations`** tests attributes of each attestation
  (`[is_pending=true]`, `[reason/value=$reason]`). An archetype or name
  predicate is refused: `ATTESTATION` has neither.
- **A comparison on a path below `attestations`** holds when any attestation
  of the version satisfies it: `v/attestations/is_pending = true` keeps a
  version with at least one pending attestation, signed or not. On a version
  with no attestation the comparison is unknown, so neither it nor its `NOT`
  keeps the row. AQL 1.1.0 does not say how a comparison over a multi-valued
  attribute evaluates; this reading is FerroEHR's own decision.
- **`LATEST_VERSION`** (the default) reads the attestations of each
  composition's current version only, which is what the worklist counts.
  Attestations do not carry over to a new version (§Attestation), so an
  older version raises no responsibility; `ALL_VERSIONS` still finds it.

## Terminology in queries

Value filters can be backed by terminology in three ways:

- `TERMINOLOGY('expand', …)` as (or inside) a `matches` operand expands a value
  set so a coded field matches any code in it, rather than listing codes by
  hand;
- `TERMINOLOGY('validate'|'subsumes', …) = true` as a boolean condition
  evaluates a code-membership or subsumption test once per query;
- a terminology URI operand (`matches { terminology://… }`) expands the set the
  URI identifies.

These require a terminology source; if no terminology server is configured,
the in-process openEHR bundle is used. See
[Terminology servers](beyond-core/terminology.md) for wiring the FHIR
terminology server.

Two rejections to expect here: only `expand` may stand as a `matches` operand
(the other operations have no value-list meaning), and only `validate` and
`subsumes` have boolean semantics, so `TERMINOLOGY('lookup', …) = true` is
refused rather than guessed at. A value set the configured server does not know
is a **400** naming it; a terminology server that fails mid-query is a **500**,
kept distinct from a bad query on purpose.

## Pagination and limits

Combine `LIMIT`/`OFFSET` in the AQL with the `fetch`/`offset` request parameters
to page through large result sets. Three bounds interact, and it is worth knowing
which one you hit:

| Bound | Where it comes from | Effect |
|---|---|---|
| `LIMIT`/`OFFSET`, or `fetch`/`offset` | your query or request | Exactly the window you asked for. |
| [`record.query.max_result_rows`](installation/config-integrations.md#recordquery) | server config, default `10000` | The largest page one execution serves. A query with no `LIMIT` and no `fetch` that selects more rows is a **400**, never a shortened answer; a `LIMIT` or `fetch` above it is a **400** too. `0` means unbounded. |
| [`record.query.timeout`](installation/config-integrations.md#recordquery) | server config, default `30000` | Per-query database execution budget. **On by default**; `0` disables it. |

Two bounds on the shape of the query text are fixed in the server. Brackets
and `CONTAINS` may nest at most 64 levels, and a `WHERE` expression may be at
most 512 levels deep, where each `AND`, `OR`, `NOT`, `CONTAINS` and bracket on
a path counts one level. A query beyond either returns **400 Bad Request**
naming the bound, and a stored query beyond either is refused when you store
it. `AND` and `OR` chain one level per operator, so a long list of
alternatives over one path belongs in `MATCHES {…}`, which the bound does not
count:

```sql
WHERE c/name/value MATCHES {'Blood pressure', 'Pulse', 'Body weight'}
```

A query that exceeds the time budget returns **408 Request Timeout**; narrow it
(add archetype constraints, an `ehr_id` scope, or a `WHERE` filter) rather than
retrying it unchanged. A `LIMIT` or `fetch` larger than the row ceiling returns
**400 Bad Request** naming the ceiling; the page is never silently shortened,
because a client paging with its own `fetch` as the stride would skip rows
without noticing. Page with `offset` and a `fetch` at or below the ceiling.

### Always order a query you intend to page

`OFFSET` skips rows of a result, and without `ORDER BY` a result has no defined
row order. Two requests for consecutive pages can then repeat a row or miss one
entirely, and nothing in the response says so. Give any query you page an
`ORDER BY` on something unique, such as `c/uid/value`.

Ordering also changes what paging costs, in the direction that helps you. An
ordered query sorts the whole matched set to answer any page, so the first page
already pays most of the work and a deep page costs little more than a shallow
one. An unordered query skips rows one at a time, so its cost grows with the
offset, from almost nothing on page one. Either way what dominates is how much
your `FROM`/`CONTAINS` matched, not how deep you paged.

One more reason to order a paged query, if the deployment runs attribute-based
authorization: the authorization decision is made over every EHR and template
the query would touch, not over the page it served, so that set is collected
whatever the page size. An ordered query pays nothing extra for it, because it
was producing the whole matched set anyway. An unordered page that looks cheap
carries the whole collection on top of it. Narrow the query, and order it.

> [!TIP]
> The more specific your `FROM`/`CONTAINS` (name the archetype, scope by
> `ehr_id`), the faster the query: those constraints map to indexed columns,
> while broad "everything that contains anything" queries do the most work.
> Repeated identical query text reuses a cached plan, so parameterising a
> recurring query beats rewriting its literals.

## What is supported

FerroEHR implements the core AQL 1.1 envelope and refuses a construct outside it
with a typed error. Supported today includes:

- `SELECT` of paths, literals, aliases, `DISTINCT`, and the aggregates `COUNT`
  (including `COUNT(DISTINCT)`), `MIN`, `MAX`, `SUM`, `AVG`. `MIN` and `MAX`
  order their operand by type (a quantity by its openEHR magnitude, a date/time
  chronologically, text lexically) so they work over non-numeric leaves;
- `FROM` over `EHR`, `VERSIONED_OBJECT` (its `uid` and `owner_id`), `VERSION`
  (`LATEST_VERSION` / `ALL_VERSIONS`, its commit metadata and its
  attestations, see [VERSION paths](#version-paths)), and the RM
  structure classes, with archetype, name and comparison predicates joined by
  `AND` and `OR`, and over the
  demographic classes (`PARTY`, `ACTOR`, their five concrete classes and a
  standalone `PARTY_RELATIONSHIP`) as the experimental demographic extension;
- `CONTAINS` trees with `AND`, `OR`, and `NOT CONTAINS`;
- `WHERE` comparisons on typed leaves (with openEHR magnitude ordering for
  quantities), `EXISTS`, `LIKE`, `MATCHES` value lists, and range predicates;
- `ORDER BY` typed leaves, `LIMIT`/`OFFSET`, `TOP n`, named query parameters,
  and the `ehr_id`, `offset`, and `fetch` request parameters;
- the single-row functions: `LENGTH`, `SUBSTRING`, `POSITION`, the string
  `CONTAINS`, `CONCAT`/`CONCAT_WS`, `ABS`, `MOD`, `CEIL`, `FLOOR`, `ROUND`, and
  `CURRENT_DATE`/`CURRENT_TIME`/`CURRENT_DATE_TIME`/`NOW`/`CURRENT_TIMEZONE`;
- terminology-backed `TERMINOLOGY()` operands and terminology-URI `matches`
  operands (see above).

### What is refused, and why

Every refusal below is a typed error naming the construct, so you can tell it from
an empty answer:

- **Demographic forms outside the served subset.** A demographic class below
  the root, and a query mixing a demographic root with `EHR` or clinical
  content other than the join (see
  [Queries rooted at a demographic class](#queries-rooted-at-a-demographic-class)).
- **The access log beside anything else.** `ACCESS_LOG_ENTRY` inside an `EHR`
  containment, over or beside another class, or with a predicate in `FROM`
  (see [Querying the access log](#querying-the-access-log)).
- **`TOP … BACKWARD`.** `TOP` is deprecated as of AQL 1.1.0 and the direction
  variant is not implemented; the error carries the specification's own rewrite
  (`ORDER BY <path> DESC LIMIT n`). `TOP` and `LIMIT` in one query are also
  refused; pick one.
- **Regex node predicates.** `[{/…/}]` is archetype-definition syntax, not AQL
  value matching.
- **Reading a variable declared under `NOT CONTAINS`.** `NOT CONTAINS` states
  that no such node exists, so a path through its variable has nothing to
  read.
- **`SELECT DISTINCT` ordered by an unselected expression.** De-duplication and
  sorting by something the projection dropped have no defined meaning together;
  sort by a selected column.
- **Analysis failures**, which are precise: an unknown RM
  class or attribute, an unbound `$parameter`, a duplicate `FROM` variable name,
  `LIMIT 0`, a negative `OFFSET`, wrong function arity, `SUM`/`AVG` over a
  non-numeric path, and an `archetype_node_id` criterion that is neither an
  archetype identifier nor a node code. Variable names are case-insensitive, as
  the specification requires.

### The specification generation is an acceptance boundary

Which Reference Model classes and attributes a query may name depends on the
deployment's [`deployment.spec_profile`](installation/configuration.md#deploymentspec_profile). On the
default `development` profile the query surface is the full RM 1.2.0 model. On
`stable` (RM 1.1.0), a `FROM` class or a path attribute that only a newer
generation defines is refused with **400 Bad Request**, and the message names
both the offending class or attribute and the active profile. A server of that
generation would answer "unknown", so returning rows instead would silently
overclaim the profile the deployment advertises.

Nothing else about querying changes with the profile: paths, predicates, and the
result-set shape are identical.

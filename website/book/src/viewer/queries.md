# Stored queries

**Stored queries** under Queries in the sidebar, at `/queries/stored`, lists
every stored query the CDR holds, one row per qualified name: its namespace,
its name, its latest version, how many versions it has, the `$` parameters of
its latest version and when that version was saved. The filter box narrows
the list by any part of the qualified name, and **Namespace** narrows it to
one or more namespaces. The list is the CDR's `GET /definition/query`, read
with your own credential.

![The stored queries: each query's namespace, name, latest version, versions, parameters and when it was saved](img/stored-queries.png)

[The same page in the dark theme](img/stored-queries-dark.png)

Each row's menu opens the query's run or its versions, copies its qualified
name, or deletes its latest version.

## One stored query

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
  line. A value written as a number is sent as a JSON number and any other
  value as text; an empty field is left out. The result shows 25 rows a page,
  each page its own run with `offset` and `fetch`, and names the request it
  sent. The CDR logs every run.
- **Versions:** every version, highest first, with when it was saved and a
  run of it, a line comparison of two versions' AQL, and **Delete a
  version**.

![A stored query's definition: its AQL, its parameters and what the CDR records of it](img/stored-query.png)

[The same page in the dark theme](img/stored-query-dark.png)

![A run of a stored query at a version prefix, with its parameters and one page of its rows](img/stored-query-run.png)

[The same page in the dark theme](img/stored-query-run-dark.png)

![The versions of a stored query, with the lines the newer version changes](img/stored-query-versions.png)

[The same page in the dark theme](img/stored-query-versions-dark.png)

## Deleting a version

**Delete this version** in a row's menu, or **Delete a version** on the
Versions tab, asks you to type the version before it deletes it with the
CDR's `DELETE /admin/query/{qualified_query_name}/{version}`. The CDR's
admin API (`api.admin`) has to be on, and with `[authz.rbac]` on, you need
the admin role. Clients that ask for that version get `404` from then on,
and the query's other versions stay. A refusal of the CDR is shown with its
status.

![The confirmation before a stored query version is deleted, with the version typed](img/delete-query-version.png)

[The same dialog in the dark theme](img/delete-query-version-dark.png)

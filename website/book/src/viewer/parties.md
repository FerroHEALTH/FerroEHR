# Parties

The party list, at `/parties`, shows every party of the CDR's demographic
store, newest first: persons, organisations, groups, roles and agents.
**Parties** under Records in the sidebar opens it.

![The party list: each party with its kind, identifier, roles and relationships, a search box and the Kind and Has relationships filters](img/parties.png)

[The same page in the dark theme](img/parties-dark.png)

Each row shows:

- **Party:** the text its first identity holds, such as a person's given
  and family names, or the party's own name when its identity holds no
  text.
- **Kind:** its class, `PERSON`, `ORGANISATION`, `GROUP`, `ROLE` or `AGENT`.
- **Identifier:** the first `DV_IDENTIFIER` of its details, after who issued
  it. A person's identifier shows only its last four characters;
  **Reveal** reads the person again
  (`GET /demographic/person/{uid_based_id}`) and masks it again after 15
  seconds. Another party's identifier is shown whole.
- **Roles:** the names of the roles it holds (`PARTY.roles`), each read
  from the Demographic API (`GET /demographic/role/{uid_based_id}`). When
  the CDR refuses one, the list says so under the table with its status.
- **Relationships:** how many relationships it holds
  (`PARTY.relationships`).

The search box takes a part of a name or a whole identifier. **Kind** keeps
one kind and **Has relationships** the parties that hold one. A search and
the filters travel in a `POST` body, and the term reaches the CDR as a query
parameter, so no name or identifier is in an address, a browser history or
a proxy log.

The Demographic API has no read of a collection, so a page and its count
are the CDR's AQL over its demographic store (`POST /query/aql`, see
[demographic AQL](../querying-aql.md)): `SELECT p FROM VERSION v CONTAINS
PARTY p` ordered by the commit time, or one kind's class for **Kind**. The
CDR applies its access policy inside the query and writes every page,
search and reveal to its access log.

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

## A party

A party's name in the list, or **Open party** in its row's menu, opens the
party at `/parties/{uid}`. Its header shows the name, the kind, the first
identifier (a person's masked with **Reveal**) and the version you see. The
party is the CDR's demographic AQL matching every version of its id
(`SELECT p FROM PARTY p WHERE p/uid/value LIKE $uid`), so a party of any
kind opens at one address.

![A group's relationships: the party on the other end, the relationship, its direction and its period](img/party.png)

[The same page in the dark theme](img/party-dark.png)

**Relationships** lists the relationships the party holds itself
(`PARTY.relationships`), *Outgoing*, and those other parties hold with it as
their target, *Incoming*, read with
`SELECT p FROM PARTY p WHERE p/relationships/target/id/value = $party`.
Each row names the party on the other end, which opens that party, the
relationship's name and its period (`time_validity`), *open* while it has no
last day.

![A person: the identifier masked behind Reveal, and the relationships the person holds](img/person.png)

[The same page in the dark theme](img/person-dark.png)

**Details** shows the values the party's details hold, its contacts and its
languages; its identifiers with their type and issuer, a person's masked;
and its versions with when and by whom each was saved
(`GET /demographic/versioned_party/{uid}/revision_history`).

![A party's details: its values, identifiers and versions](img/party-details.png)

[The same page in the dark theme](img/party-details-dark.png)

## Adding a relationship

**Add a relationship** on a party's page opens a dialog. Search the other party
by a part of its name or a whole identifier and choose it, name the
relationship (*Part of*, *Member* or your own words), say which way it points,
and give its first and last day; leave the last day empty while it is open.

A relationship is part of its source party, so **Add relationship** saves an
outgoing one as the next version of the party you see, and an incoming one as
the next version of the other party, with `PUT /demographic/{kind}/{uid}` and
`If-Match`. Everything else the party holds stays as it was. If someone saved
that party in the meantime the CDR answers `412`, and the dialog keeps what
you filled in and says to add it again. The search travels in a `POST` body
and the CDR writes it to its access log.

## A new party and editing one

**New party** above the list opens `/parties/new`. Choose the kind, then
give the name, a type (*Care unit*, *Laboratory*), an identifier with its
namespace, an address, and the organisation the party is part of; for a role,
the person who performs it. **Create party** sends the party to the CDR with
`POST /demographic/{kind}` and opens its page. The CDR refuses a new party
that already carries a relationship, so the viewer writes *Part of* with a
`PUT` once the party exists. If the CDR refuses that second write, the edit
form opens with a note to choose it again.

![A new group: its kind, name, type, identifier with its namespace, address and the organisation it is part of](img/party-new.png)

[The same page in the dark theme](img/party-new-dark.png)

**Edit** on a party's page opens `/parties/{uid}/edit` with what the party
holds, and **Save version n** commits the next version with
`PUT /demographic/{kind}/{uid}` and `If-Match` naming the version the form
was drawn from. Everything the form does not show (other relationships,
contacts, languages, roles) stays as it was. A person's identifier is shown
masked; leave the field empty to keep it. If someone saved a newer version
since you opened the form, the CDR answers `412` and the form says to reload.
The kind is shown but cannot change, because the update names it in its path.

![Editing a group: the form holds what the party holds, and saves it as the next version](img/party-edit.png)

[The same page in the dark theme](img/party-edit-dark.png)

The CDR keeps no demographic archetypes, so it checks a party against the
openEHR Reference Model alone. Where the form places each value in the
party (an identity holding the name, a `Type` element and an identifier
cluster in the details, an address in the first contact) is the viewer's own
design.

# Parties

The party list, at `/parties`, shows every party of the CDR's demographic
store, newest first: persons, organisations, groups, roles and agents.
**Parties** under Records in the sidebar opens it.

![The party list: each party with its kind, identifier, roles and relationships, a search box and the Kind and Has relationships filters](img/parties.png)

[The same page in the dark theme](img/parties-dark.png)

Each row shows:

- **Party:** the full name, where the CDR's default patient and healthcare
  professional definitions place one; else the texts of its first identity
  joined, such as a given and a family name; else the party's own name.
- **Kind:** its class, `PERSON`, `ORGANISATION`, `GROUP`, `ROLE` or `AGENT`.
- **Identifier:** the first `DV_IDENTIFIER` of its details, with who issued
  it beneath. A person's identifier shows only its last four characters;
  **Reveal** reads the person again
  (`GET /demographic/person/{uid_based_id}`) and masks it again after 15
  seconds. Another party's identifier is shown whole.
- **Roles:** the names of the roles it holds (`PARTY.roles`), each read
  from the Demographic API (`GET /demographic/role/{uid_based_id}`). When
  the CDR refuses one, the list says so under the table with its status.
- **Relationships:** how many relationships it is the source of, those held
  in the party (`PARTY.relationships`) and those the CDR stores on their own.
  Care relationships are not counted, so the list reads no patient for a
  number; the party's page lists them. When the CDR refuses the count, the
  column stays empty and the list says so with its status.

The search box takes a part of a name or a whole identifier. **Kind** keeps
one kind. A search and
the filter travel in a `POST` body, and the term reaches the CDR as a query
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

**Details**, the first tab, shows the values the party's details hold, its contacts and its
languages; its identifiers with their type and issuer, a person's masked;
and its versions with when and by whom each was saved
(`GET /demographic/versioned_party/{uid}/revision_history`).

![A party's details: its values, identifiers and versions](img/party-details.png)

[The same page in the dark theme](img/party-details-dark.png)

![A group's relationships: the party on the other end, the relationship, its direction and its period](img/party.png)

[The same page in the dark theme](img/party-dark.png)

**Relationships** (`/parties/{uid}/relationships`) lists, a page at a time, the
relationships the party holds itself
(`PARTY.relationships`), *Outgoing*, and those other parties hold with it as
their target, *Incoming*, read with
`SELECT p FROM PARTY p WHERE p/relationships/target/id/value = $party`.
The CDR stores a coded relationship on its own: a membership of a care team,
a care relationship, a representation and a kinship, and any written at
`/demographic/party_relationship`. The page reads those from either end with
`SELECT r FROM PARTY_RELATIONSHIP r WHERE r/source/id/value = $party OR
r/target/id/value = $party`, and the CDR leaves out a care relationship you
may not read. It writes an access-log entry for the patient of each one it
answers, so a party opens on **Details**, the tab reads only the rows it shows,
and no other tab reads any. The CDR counts no care relationship, so the list has no total.
Each row names the party on the other end, which opens that party, the
relationship's name and its period (`time_validity`), *open* while it has no
last day.

![A person: the identifier masked behind Reveal, and the relationships the person holds](img/person.png)

[The same page in the dark theme](img/person-dark.png)

**Care** (`/parties/{uid}/care`) lists the patients the party cares for
today: each care relationship that reaches it as carer, with the patient, the
care role and the first day. The list is
`GET /ferroehr/rest/extensions/v1/care_relationship?carer={uid}`, a page at a
time by `offset` and `fetch`, and holds only the relationships you may read.
The CDR gives no total, so the pager offers the next page while the page is
full. On a group or an organisation, **Members** counts the persons whose
membership (a `PARTY_RELATIONSHIP` coded `member_of`) holds today. On any
other party, **Held by** says whether the party holds the relationship itself
or through a team, with that team's members. A patient's identifier is masked
with **Reveal**. The CDR writes an access-log entry for each patient on the
page.

**Contributions** (`/parties/{uid}/contributions`) lists the changes to
compositions the party and its members committed, newest first: when, by whom,
and the version of the composition, which opens it. You pick the days; without
a choice it shows the last week. The members are the persons whose membership
holds today, so a change of a former member is not in the list. It is one AQL
query over `VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c` that compares
`v/commit_audit/committer/external_ref/id/value` with the party and its
members, a page at a time. A deletion holds no composition, and the EHR status,
the directory and the access settings are no compositions, so their changes are
not in the list; the page says so. The CDR leaves out the records you may not
read and writes an access-log entry for each record on the page.

## A new party and editing one

**New party** above the list opens `/parties/new`. Choose the kind, then
give the name, a type (*Care unit*, *Laboratory*), an identifier with its
namespace, an address, and the organisation the party is part of; for a role,
who performs it, a person, an organisation, a group or an agent. Both are found
by a search on a part of a name or a whole identifier. **Create party** sends
the party to the CDR with
`POST /demographic/{kind}` and opens its page. The CDR refuses a new party
that already carries a relationship, so the viewer writes *Part of* with a
`PUT` once the party exists. If the CDR refuses that second write, the edit
form opens with a note to choose it again.

![A new group: its kind, name, type, identifier with its namespace, address and the organisation it is part of](img/party-new.png)

[The same page in the dark theme](img/party-new-dark.png)

**Edit** on a party's page opens `/parties/{uid}/edit` with what the party
holds, and **Save version n** commits the next version with
`PUT /demographic/{kind}/{uid}` and `If-Match` naming the version the form
was drawn from. A save changes only what you changed: a part you leave alone
stays exactly as it is stored, with its codes and its missing values, and so
does everything the form does not show (other relationships, contacts,
languages, roles). A person's identifier is shown masked; leave the field
empty to keep it. An address, a type or another party's identifier that you
empty is removed. **Part of** names the party's organisation. A search offers
another, and nothing changes until you choose one; the cross behind the name
removes it. A part the form cannot carry, such as a name stored in several parts, is
locked and says so. If someone saved a newer version
since you opened the form, the CDR answers `412` and the form says to reload.
The kind is shown but cannot change, because the update names it in its path.
A new name for a patient or a healthcare professional is written as the full
name. The given and the family name stay when the new name still holds their
words, and are removed when it does not.

![Editing a group: the form holds what the party holds, and saves it as the next version](img/party-edit.png)

[The same page in the dark theme](img/party-edit-dark.png)

The CDR keeps no demographic archetypes, so it checks a party against the
openEHR Reference Model alone. Where the form places each value in the
party (an identity holding the name, a `Type` element and an identifier
cluster in the details, an address in the first contact) is the viewer's own
design.

# Parties

The party list, at `/parties`, shows every party of the CDR's demographic
store, newest first: persons, organisations, groups, roles and agents.
**Parties** under Records in the sidebar opens it.

![The party list: each party with its kind, identifier, roles and relationships, a search box and the Kind filter](img/parties.png)

[The same page in the dark theme](img/parties-dark.png)

Each row shows:

- **Party:** its own name, the one its first identity holds, with the type of
  party beneath (its `name` attribute, RM `PARTY.type()`). A name held in parts
  is joined, such as a given and a family name. A party whose identity holds no
  name says *No name of its own*, and its identifier tells who it is.
- **A role** goes by what it is, with whose role it is beneath
  (`ROLE.performer`). One that grants something goes by what it grants, in
  words: three people who each hold `hold_scopes` make three rows, *Sign-in
  rights* of three holders. It opens the grant's own page, which lists the
  scopes and until when it holds. When you may not read the holder, the row says
  so.
- **Kind:** its class, `PERSON`, `ORGANISATION`, `GROUP`, `ROLE` or `AGENT`.
- **Identifier:** the first `DV_IDENTIFIER` of its details, with who issued it
  beneath. A person's shows only its last four characters; **Reveal** reads the
  person again (`GET /demographic/person/{uid_based_id}`) and masks it again
  after 15 seconds. Another party's identifier is shown whole, and so is the login
  of a professional: the identifier of type `login` of a `PERSON` of the CDR's own
  archetype for staff. A professional of an archetype of your own has a masked
  login.
- **Roles:** the roles it lists (`ACTOR.roles`) that you may read.
- **Relationships:** how many relationships the party has: those it holds itself
  (`PARTY.relationships`) and those the CDR stores on their own with the party at
  either end. Care relationships are not counted, so the list reads no patient for a
  number, and neither are relationships that only another party holds. When the CDR
  refuses the count, the column is empty and the list shows the status.

An archived party is not in the list, since AQL leaves archived content out;
its own address, `/parties/{uid}`, still opens it.

The search box takes a part of a name or a whole identifier. It finds a name
as you typed it, with each word capitalised, in capitals and in small letters.
**Kind** keeps one kind. A search travels in a `POST` body, here and on to the
CDR, so no name or identifier is in an address, a browser history or a proxy
log.

The Demographic API of ITS-REST has no read of a collection, so the page reads
its parties and their count with AQL, as [any application
can](../using-the-api/resources.md#a-list-of-parties). The CDR answers only
what you may read and names every party a page shows in its access log.

## A party

A party's name in the list, or **Open party** in its row's menu, opens the
party at `/parties/{uid}`. Its header says what the list says of it: its
name or that it has none, its type or whose role it is, what identifies it
(a person's number masked with **Reveal**, a login name whole), its kind and the
version you see. A grant links to what it allows. The
party is the latest version of its id
(`GET /demographic/versioned_party/{uid}/version`), so a party of any kind
opens at one address, an archived one included.

**Details**, the first tab, shows the values the party's details hold, its contacts and its
languages; its identifiers with their type and issuer, a person's masked but for a login
name;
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

Archiving a party, restoring it, deleting it for good and changing the id by which a
login is taken for a person are acts of whoever runs the CDR, each a command
([Admin & messaging APIs](../operations-admin-apis.md#archiving)). The **Versions**
card on **Details** names them to an administrator. An archived party's page still
opens, and its relationships stay where they are. AQL no longer finds it, so
pickers no longer offer it. The patient search still finds a patient whose person
is archived.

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
locked and says so. If a newer version was saved
since you opened the form, the CDR answers `412` and the form says to reload.
The kind is shown but cannot change, because the update names it in its path.
A new name for a patient or a healthcare professional is written as the full
name. The given and the family name stay when the new name still holds their
words, and are removed when it does not.

A stored version can hold a code its template does not allow, and the CDR then
refuses every save of the party. When the CDR serves the template the party
names, the form lists each such value with the codes the template allows and,
where the party may go without it, a choice to leave it out. The stored value
stays until you choose. Another code replaces the whole value, a mapping of the
old code included. A save the CDR refuses names each part it refused, by the
names of the nodes that hold it, with what the CDR says is wrong there; an
identifier is named without those words.

![Editing a group: the form holds what the party holds, and saves it as the next version](img/party-edit.png)

[The same page in the dark theme](img/party-edit-dark.png)

The CDR keeps no demographic archetypes, so it checks a party against the
openEHR Reference Model alone. Where the form places each value in the
party (an identity holding the name, a `Type` element and an identifier
cluster in the details, an address in the first contact) is the viewer's own
design.

## Adding a relationship

**Add a relationship** on the Relationships tab opens a dialog. Search the other party
by a part of its name or a whole identifier and choose it, name the
relationship (*Part of*, *Employed by* or your own words), say which way it
points, and give its first and last day; leave the last day empty while it is
open.

The name is plain text and gives nobody access to a record. A membership of a
care team does: the access policy counts it, and only when it is coded
`member_of`. The dialog therefore refuses the name *Member*; add a
[membership](#a-membership-of-a-care-team) instead.

A relationship is part of its source party, so **Add relationship** saves an
outgoing one as the next version of the party you see, and an incoming one as
the next version of the other party, with `PUT /demographic/{kind}/{uid}` and
`If-Match`. Everything else the party holds stays as it was. A draft
stays a draft; a party that is inactive or abandoned has to be given another
state with **Edit** first. If someone saved
that party in the meantime the CDR answers `412`, and the dialog keeps what
you filled in and says to add it again. The search travels in a `POST` body
and the CDR writes it to its access log.

![The dialog that adds a relationship: the other party, the name, the direction and the period](img/party-relationship.png)

[The same dialog in the dark theme](img/party-relationship-dark.png)

## A membership of a care team

**Add a membership** on the Relationships tab of a person, a group or an
organisation makes the person a member of the care team or unit. Choose the
other one of the two, a role in the team if you want to say one, the first day
and, if you know it, the last. Before you save, the dialog says in words whose
patients the person may then open, from which day and until when.

The viewer writes the coded relationship `member_of` the access policy counts
(`POST /demographic/party_relationship` below `extensions/v1`), with the
archetype FerroEHR ships. The CDR decides who may write one: an administrator,
or a caller holding the `write_care_relationship` grant. For anyone else the
dialog says so. A membership you write for yourself opens nothing. See
[Roles, care relationships and representatives](../caller-facts.md).

*Member of* in the list opens the membership's own page,
`/memberships/{uid}`, with its versions. **Change…** saves a new role or period
as the next version, with `If-Match`; what you leave as it is stays as it is.
**End…** first says what the person can no longer open, and then closes the
period today. The CDR keeps every version with the name of who wrote it. If
someone saved the membership in the meantime, the page says so and saves
nothing.

![A membership: the member, the team, the role, the period, who keeps it, and its versions](img/membership.png)

[The same page in the dark theme](img/membership-dark.png)

A change and an end keep the lifecycle state of the version they replace. The
access policy counts a complete and an incomplete membership alone, so one
stored as inactive or abandoned is not changed here, and the page says so.

A membership your identity provider keeps over SCIM shows *Kept by: The identity
provider* and is not changed here, since the provider would write over it.

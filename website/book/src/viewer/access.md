# Access policy

**Access policy** under Console in the sidebar opens **Roles and grants**
and **Registers**. Both read the CDR's demographic store with your own
credential, so the CDR decides what you see and logs every read. A page the
CDR refuses your account shows the no-access page; any other refusal is
drawn with its status where the read would be.

## Roles and grants

**Roles and grants**, at `/access-policy/grants`, lists what the CDR's
policy parties grant. A `ROLE` grants an operation when a `CAPABILITY` of it
holds a code of the access terminology `openehr_access` in its credentials,
and an element named by such a code qualifies the grant, such as
`scope=ward4` or `binding_issuer=…`. The CDR shows policy parties to an
administrator alone, so anyone else gets an empty list.

- **Roles:** each role with who performs it, the operations it grants, its
  qualifiers, the dates it is valid and whether it is in force today. A role
  is in force when its own dates and one of its grants' dates hold today and
  no `not_before` or `not_after` bound excludes now. **In force** keeps the
  roles in force only.
- **System agents:** each `AGENT` bound to an OAuth 2.0 client, with its
  client id, the token issuer and the providers it acts for through an
  `acts_for` relationship.

The filter box narrows either list by any part of a name, an operation or a
qualifier. The lists are the CDR's AQL over `ROLE`, `AGENT` and
`PARTY_RELATIONSHIP`; each performer and provider is named by its own read.

![The roles with their performer, grants, qualifiers, validity and state](img/grants.png)

[The same page in the dark theme](img/grants-dark.png)

![The system agents with their client id, issuer and providers](img/grants-agents.png)

[The same page in the dark theme](img/grants-agents-dark.png)

## One role

A role's page, at `/access-policy/grants/{id}`, shows each operation it
grants with its condition, its dates and whether it is in force, the party
that performs it with the dates it holds the role, and the policy party's
id, how many versions it has, and when and by whom it was created and last
changed. The role is the Demographic API's
`GET /demographic/role/{uid_based_id}` and its versions
`GET /demographic/versioned_party/{uid}/revision_history` (ITS-REST 1.1.0).

The CDR ties a grant to the role's performer alone, so the page lists that
one party. A group that performs a role holds its grants itself; its
members do not.

![A role: its permissions, its performer and the policy party's versions](img/role.png)

[The same page in the dark theme](img/role-dark.png)

## Give a grant

**Give a grant** on Roles and grants, or **Give this role** on one role, opens
a side sheet that gives a role to another party. Search for the party by name or
identifier; the search offers persons, organisations, groups and agents,
since a role is performed by an actor (RM `ROLE.performer`). Choose the role,
its first day and, if it ends, its last day, and write the reason.

The CDR writes a new `ROLE` that the party performs, holding the chosen
role's capabilities and so its grants, through the Demographic API
(`POST /demographic/role`, ITS-REST 1.1.0). The days are its `time_validity`,
and the reason travels as the version's audit description
(`openehr-audit-details`), so the access policy's history says why. The grant
applies to the next request. A refusal shows the CDR's status in the sheet.

![The side sheet that gives a role to a party, with its days and reason](img/give-grant.png)

[The same sheet in the dark theme](img/give-grant-dark.png)

## Registers

**Registers**, at `/access-policy/registers`, lists the registers the access
policy reads who is a professional, a care unit or a device from. Each is
read live from the CDR's parties, so it changes the moment a party is
committed.

- **Professionals:** the persons who perform a `ROLE`.
- **Care units:** the parties of kind `GROUP`.
- **Devices and agents:** the parties of kind `AGENT`.

Each row shows how many entries the register holds and when its newest
version was committed, both by AQL.

![The registers with their source, entries and last change](img/registers.png)

[The same page in the dark theme](img/registers-dark.png)

## Audit categories and access delay

Two [admin registers](../access-policy.md#the-admin-registers) of the CDR have
a page each. Both need the CDR's admin role.

- **Audit categories**, at `/access-policy/audit-categories`, is the EHDS
  category of each template and archetype, which the access log records.
- **Access delay**, at `/access-policy/access-delay`, is how long a new record
  in the categories it names is held from the person, under EHDS Art. 3(3).

Each page shows the fields of the current version, who committed it and when,
and every version back to version 0, the default no one committed. **Show**
draws an older version.

**Edit** opens the whole register as JSON. **Replace the register** writes it
over the version you opened (`PUT
/ferroehr/rest/extensions/v1/admin/registers/{register}` with `If-Match`), and
it applies on the next request. The page shows the CDR's own words when it
refuses the document (`400`) or when someone changed the register first
(`412`); you then start again from the newest version. Your text stays until
you do.

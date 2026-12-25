# Access policy

**Access policy** under Console in the sidebar opens **Policy**, **Roles and
grants**, **Registers**, **Audit categories** and **Access delay**. Each reads
the CDR with your own credential, so the CDR decides what you see and logs every
read. A page the CDR refuses your account shows the no-access page; any other
refusal is drawn with its status where the read would be.

## Policy

**Policy**, at `/access-policy`, shows the access policy the CDR evaluates
on every request: the newest version of its `ACCESS_POLICY`, from the draft
access control package. The viewer reads the policy's versions
(`GET /ferroehr/rest/extensions/v1/admin/access_policy/history`). Without
the CDR's admin role you meet the no-access page.

- The cards give the number of versions the CDR holds with when the newest
  was committed and by whom, whether clinical access needs a live care
  relationship and how long it admits access after it ends, and whether
  every clinical access declares a purpose of use.
- **Grounds for access** lists the care relationship and each justification:
  justified access or an emergency, who may use it and the purposes it
  admits. Below it the page says how long a self-declared care relationship
  may last, or that one is refused.
- **Classifications** lists the rules that label kinds of data, by the
  archetypes, templates and categories they cover, with the labels they
  give, and names the confidentiality levels whose refused records read as
  absent.
- **Rules** and **Catalogue** list the controller's directives and those a
  patient can accept by identifier. Each has its kind, its effect, whether an
  emergency overrides it, and what the rule says: whom it names, the
  operations, the data, the purposes and the period it covers, and its
  exceptions. A part that limits nothing says so, as "Whole record" does. A
  caller or the data have to match everything joined by "and"; of the scopes
  between semicolons one is enough. What a directive holds and the page does
  not draw, such as its legal grounds, is named under **Not shown here**.
- **Access log** lists what the patient's view of their access log
  withholds under national law, and the page ends with how long the log
  keeps each entry and the legal bounds on that period.

A version can hold members the page does not draw, such as rules on a conflict
of interest or the periods of care relationships. The page then ends with
their names, since the CDR evaluates them too.

A duration is written in your language, so `P14D` reads as 14 days.

![The access policy: its version, whether a care relationship and a purpose are required, the grounds for access, the classifications and what the access log withholds](img/access-policy.png)

[The same page in the dark theme](img/access-policy-dark.png)

### Versions

**Versions** lists every version the CDR holds, newest first, with who
committed it, when and which members it changed. The version in force is
marked. **Compare** shows below the list what a version removed and added of
the one before it, and the version's number opens it as it was committed.
The viewer works the changes out from the two versions, because the CDR's
write takes no note on a version.

### Edit

**Edit policy** opens a form over the version in force. You change the care
relationship and purpose rules in place, rename or remove an item of a list,
and add one from a sheet:

- **A ground** outside the care relationship, open to every professional for
  the purposes you tick.
- **A classification** that gives the data of one archetype a
  confidentiality.
- **A rule** of the controller, or a directive of the catalogue that a
  patient accepts by its identifier.
- **A log restriction** with the legal provision it rests on.

A detail of the policy the form has no field for travels unchanged into the
next version.

**Review the change** shows what the next version removes and adds. Nothing
is saved until you choose **Commit version**. The commit names the version
your form was drawn from (`PUT
/ferroehr/rest/extensions/v1/admin/access_policy` with `If-Match`), so when
someone else committed first the page says so and saves nothing. The commit
needs a grant of `write_access_policy`, and the CDR refuses a policy that
breaks one of its rules, such as a log period under three years where the
EHDS Regulation applies.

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
  no `not_before` or `not_after` bound excludes now. A role whose period has
  yet to begin says *Not yet*, and one whose period is over says *Ended*. A
  qualifier that limits one of a role's operations is written after that
  operation. **In force** keeps the roles in force only.
- **System agents:** each `AGENT` bound to an OAuth 2.0 client, with its
  client id, the token issuer and the providers it acts for through an
  `acts_for` relationship.

Each list stops at 500 rows and says so, as does the read of the `acts_for`
relationships. The tab of a list the CDR did not answer says *not read* in
place of a count.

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

![The Audit categories page: the current version with the category of each template and archetype, and its versions](img/audit-categories.png)

[The same page in the dark theme](img/audit-categories-dark.png)

![The Access delay page: the categories a new record is held for, the longest delay, and its versions](img/access-delay.png)

[The same page in the dark theme](img/access-delay-dark.png)

# Integrations

Query execution, the patient identity source and the optional
integrations: `[record.query]`, `[pixm]`, `[pix]`, `[record.change_feed]`,
`[terminology]`, `[record.multimedia]`. Everything except the query knobs and the identity source is
off by default, and a disabled integration contacts nothing and mounts no
routes. Precedence, the environment-name grammar, and file discovery are on the
[Configuration reference](configuration.md) index.

<!-- toc -->

## `[record.query]`

AQL execution bounds.

```toml
[record.query]
plan_cache_capacity = 256
timeout = "30s"
max_result_rows = 10000
```

| Key | Type | Default | Description |
|---|---|---|---|
| `plan_cache_capacity` | int | `256` | Maximum distinct cached query plans; `0` disables the cache and every lookup runs the full parse-and-lower path. A cached plan also keeps the SQL text of up to 32 statement shapes, so a repeated query binds its values without rendering its SQL again. Cache activity is reported by the `aql_plan_cache_events` counter. |
| `timeout` | duration | `"30s"` | Per-query database execution budget; `"0s"` disables it. Overrun is refused `408`. |
| `max_result_rows` | int | `10000` | The largest page one query execution serves: a query nothing else bounds that selects more rows is refused `400`, and an explicit `LIMIT` or `fetch` above it is refused `400`; `0` means unbounded. |

**`timeout` is on by default, and deliberately tighter than
[`database.statement_timeout`](config-server.md#database).** Keeping this budget the
tighter of the two means an overrun surfaces as the engine's own typed `408`
rather than a driver error. When it fires, or when the client disconnects or
the HTTP request timeout gives up first, the query's connection is closed
instead of returned to the pool, so its pool slot frees at once and PostgreSQL
stops the statement within about a second (the session's
`client_connection_check_interval`).

**`max_result_rows` is the largest page one execution serves.** Without it,
`SELECT c FROM COMPOSITION c` with no `fetch` generates SQL with no `LIMIT` and
materialises every matching row: one request, unbounded allocation. A query that
nothing else bounds is served whole when it selects at most the ceiling's rows,
and refused with `400` naming the ceiling when it selects more. FerroEHR reads
one row past the ceiling to tell the two apart, so the check never counts the
whole result. An explicit AQL `LIMIT` or a `fetch` parameter is honoured as
written up to the ceiling; a page larger than the ceiling is refused the same
way. Both refusals are deliberate: a shortened answer looks like the whole
result, the `RESULT_SET` has nothing to say it is not, and a client that pages
with its own `fetch` as the stride would skip the rows between the shortened page
and its next `offset`. ITS-REST leaves both the `fetch` default and its maximum
to the implementation. A bulk consumer pages with `offset` and a `fetch` at or
below the ceiling, or the operator raises the ceiling deliberately.

## `[pixm]`

Who translates a patient identifier into the clinical domain, so the EHR that
records the patient can be found (the EHR index). The EHR itself always says
whose record it is: its `EHR_STATUS.subject.external_ref` names the subject,
and FerroEHR finds a subject's EHR by matching that reference, which it keeps
indexed beside the EHR on every EHR create and `EHR_STATUS` update. No openEHR
specification governs where the patient's other identifiers live: the RM's
`PARTY_SELF` section says the association "may be done elsewhere for security
reasons", and FerroEHR's design puts it in an IHE patient identity source.

**`record.subject_index = "pixm"` asks an IHE patient identity source.** FerroEHR asks a PIX
Manager, as a PIXm Patient Identifier Cross-reference Consumer
([IHE ITI TF-2 §3.83](https://profiles.ihe.net/ITI/PIXm/ITI-83.html),
`$ihe-pix`), which identifier the clinical domain holds for a patient that
another domain's identifier names. That identifier is the pseudonym
`EHR_STATUS.subject` carries. FerroEHR sends only what ITI-83 specifies, so any
conformant PIX Manager serves; FerroPIX is the one the compose quickstart and
the Helm chart run.

**`subject_index = "local"`, with no identity source, is the other supported
posture**, for production as much as for development, tests and the
conformance suites: the subject-id and subject-namespace model. A client names
a patient in `EHR_STATUS.subject.external_ref` by any namespace and identifier
(`benchmark` / `1793131381`), as `OBJECT_REF.namespace` and a local
`GENERIC_ID.scheme` allow, and a subject resolves to itself: the openEHR REST
API's `GET /ehr?subject_id=…&subject_namespace=…` lookup and a cohort that
names its subjects both find the EHR whose `EHR_STATUS` names the subject,
matching namespace and identifier exactly. An EHR created over `POST /ehr` or
`PUT /ehr/{ehr_id}` is found from the moment it is created, and an
`EHR_STATUS` update that changes the subject moves it. The key has no
default: **unset**, the server refuses to start and the refusal names both
choices.

What the local posture means for pseudonymisation: with no
`[privacy] subject_namespaces` declared, the server stores a subject reference
as the client sends it, a real identifier included. Pseudonymisation then
belongs to the client, or to the demographic service the reference points at
(GDPR Art. 4(5)). There is no mixed mode: a deployment that declares pseudonym
namespaces keeps the rule in force under `local` too, so every subject
reference must name a declared namespace and carry a UUID, and no other
namespace is accepted beside them. A `production` deployment runs the
subject-id posture by accepting the `open_subject_namespace` gap by name
([`deployment.profile`](configuration.md#deploymentprofile)), which boot and
`GET /management/status` then state.

**Care relationships and representations reach a pseudonymous EHR through
the patient's `PERSON`.** Under `pixm` an EHR names its subject by the
pseudonym, which is no party of the CDR's party store, so the patient's
`PERSON` declares the subject reference it stands for: an element of its
`details` named by the `record_subject` code of FerroEHR's operation
terminology whose value is a
`DV_IDENTIFIER` with `issuer` set to the `[pixm] assigning_authority` and `id`
to the pseudonym. The registering system writes it in the same demographic
contribution as the `PERSON`, from the pseudonym ITI-83 answered, and FerroEHR
asks the identity source nothing for it. A subject reference under
`[authz.party_binding] namespace` names a `PERSON` by its container, as under
`local`, and any other reference names the `PERSON` that declares it. One
reference stands for one `PERSON`. After a PIX merge, one demographic
contribution moves the merged patient's pseudonym onto the survivor's
`PERSON`, and both EHRs inherit the survivor's care relationships and
representatives from the next request. Writing the element needs the
`write_care_relationship` grant or an administrator, as a care relationship
does ([The pseudonymisation boundary](../pseudonymisation.md#the-subject-link-in-the-party-domain)
names what this changes).

### The patient's EHRs

A lookup through the index reaches every EHR of the patient. ITI-83 turns
the identifier into the pseudonym of FerroEHR's domain. The EHRs are the one
whose `EHR_STATUS` names that pseudonym, and the one of each other
`record_subject` reference of the `PERSON` that declares it. After a PIX
merge FerroPIX answers the survivor's pseudonym for the merged patient's
identifier (PIXm 3.1.0 §2:3.83.4.2.2.5 leaves this to policy). Once the
merge contribution has moved the merged patient's pseudonym onto the
survivor's `PERSON`, the lookup finds both EHRs. Before that contribution, it
finds the survivor's EHR alone. Under [`[pix]`](#pix) FerroEHR commits that
contribution itself from FerroPIX's feed. A subject cohort reads the same set.

A contact point's TRC patient asks the identity source nothing. Its
identifier is matched against the identifiers the patient's `PERSON` carries
at the `[authz.party_binding.patient] identifier` path, by issuer and value,
and its EHRs are the ones that `PERSON`'s references name. FerroEHR projects
those identifiers into the party table `binding_patient_identifier` at the
commit of the `PERSON`, each value as the `PERSON` carries it. A national
identifier is not among them: it belongs in the master patient index, which
answers it with the patient's pseudonym, and the CDR holds the pseudonym
only. So the registering system writes
the patient's identifiers in the same contribution as its record subjects,
and a merge contribution moves both onto the survivor's `PERSON`. No request
of a contact point waits on the PIX Manager, and an unavailable PIX Manager
does not refuse one. **Our own design:** the projection, the match on issuer
and value, and the refusal of an identifier two `PERSON`s carry. eHDSI XCA
Profile 8.0.1 §4.2.1 names the TRC patient and leaves finding its record to
the data holder.

**`subject_index` alone switches the index**, in the file or as
`FERROEHR__RECORD__SUBJECT_INDEX`. A `[pixm]` table kept beside `"local"` is not
used, and boot names its keys, so a configuration written for the IHE
source runs locally with `FERROEHR__RECORD__SUBJECT_INDEX=local` and no
other change; its declared pseudonym namespaces stay in force. The compose
quickstart selects its local configuration with one variable
([The local EHR index](compose.md#the-local-ehr-index)).

| Key | Type | Default | Description |
|---|---|---|---|
| `record.subject_index` | enum{pixm,local} | required | Who translates a subject into the clinical domain. |
| `pixm.assigning_authority` | URI | required for `pixm` | The clinical domain, such as `urn:oid:2.999.7.1`: the `targetSystem` of every ITI-83 query and the namespace the answered pseudonym is stored under. It must be one of `privacy.subject_namespaces`. |
| `pixm.method` | enum{post,get} | `post` | `post` sends a `Parameters` body, so a patient identifier never appears in a URL or an access log; `get` is the form ITI-83 prescribes, for a PIX Manager that accepts no `POST`. |
| `pixm.endpoint` | [endpoint table](#the-endpoint-table) | required for `pixm` | The PIX Manager: `url`, its FHIR base (`[base]` of `[base]/Patient/$ihe-pix`), `timeout` for one ITI-83 exchange with its tries and the waits between them, the `retry` of an exchange that got no answer or a `5xx`, the TLS and the credential. |

```toml
[privacy]
subject_namespaces = ["urn:oid:2.999.7.1"]

[record]
subject_index = "pixm"

[pixm]
assigning_authority = "urn:oid:2.999.7.1"

[pixm.endpoint]
url = "https://pix.example.org/fhir"

[pixm.endpoint.credentials.oauth]
token_endpoint = "https://idp.example.org/realms/pix/protocol/openid-connect/token"
client_id = "ferroehr"
client_secret_file = "/run/secrets/pix-client"
scope = "system/Subscription.cruds system/Patient.rs"
scope = "system/Patient.rs"
```

`[pixm.endpoint.credentials.oauth]` is the client credentials grant every
ITI-83 request carries, with the [grant's keys](#the-endpoint-table); a `401`
is answered once more under a new token. The client id is the one the
identity source mints pseudonyms in the clinical domain for, and the scope is
the one its PIX Manager takes from a Consumer. `[pixm.endpoint.tls]` holds
the client's TLS material for a PIX Manager behind a private PKI or one that
asks for mutual TLS.

How a subject a cohort names is resolved:

| Step | Under `ihe` | Under `local` |
|---|---|---|
| the subject in the clinical domain | its clinical pseudonym, asked of the source, or each of them for a patient merged there; a subject already in the clinical domain names itself | the subject as given |
| the EHR of that subject | the one EHR whose `EHR_STATUS` names it, one for each pseudonym | the one EHR whose `EHR_STATUS` names it |

The source is never asked to resolve a pseudonym back to another domain's
identifier.

**When the source is down.** The server starts and serves every request that
names no patient of another domain: reading and writing records, AQL, and
finding an EHR by its clinical pseudonym. It reads the source's
`CapabilityStatement` at start and every 30 seconds; while there is no answer
the log says so and the [`patient_index`](../operations.md#health-probes)
indicator reads `DEGRADED`, which leaves the instance in rotation. A source
that answers and refuses the client, or whose answer is no FHIR R4
`CapabilityStatement`, is a wrong setting and refuses the start.

**No fallback.** A request the source fails, refuses or times out on answers
with an error that says the source failed, and nothing is answered from the
`EHR_STATUS` subject instead.
An answered pseudonym the `[privacy]` subject rule refuses is refused too.

**FerroEHR does no identity work in either mode.** It matches no patients,
merges none and links no identifier domains; the identity source does. It asks
only for the cross-reference ITI-83 answers. PDQm
([ITI-78](https://profiles.ihe.net/ITI/PDQm/ITI-78.html)) is not used here: its
search answers with the demographic `Patient`, which FerroEHR would only
discard, so asking for it breaks data minimisation
([GDPR Art. 5(1)(c)](https://eur-lex.europa.eu/eli/reg/2016/679/oj)), and its
`$match` is patient matching. The feed of [`[pix]`](#pix) searches by one identifier
in one case, to learn whose it is, and keeps the `Patient.id` alone.

## `[pix]`

Without this table a server with `record.subject_index = "pixm"` does not hear
of merges and splits: after a merge a lookup finds the survivor's EHR alone. That is
the gap [`merges_not_followed`](configuration.md#deploymentprofile): the server names it in a `WARN`
line at every start and on `GET /management/status`, and one under
`production` starts only when `deployment.accepts` names it.

**`[pix]` applies FerroPIX's merges, unmerges and links.** FerroEHR becomes
an IHE PMIR Patient Identity Consumer: it subscribes to the Patient Identity
Registry with [ITI-94](https://profiles.ihe.net/ITI/PMIR/ITI-94.html) for
every `Patient`, and the Registry posts each change as an
[ITI-93](https://profiles.ihe.net/ITI/PMIR/ITI-93.html) message to
`POST {public_base_url}/pmir/feed`. Any instance answers. The route admits
only the client `[pix]` names, by the access token it presents (IUA,
§2:3.93.5); any other caller gets `403`. The table holds the Registry's
endpoint and that trust alone, and it needs `[server] public_base_url`, under
which the subscription names the feed route.

What a message does to the patient `PERSON`s:

| The Registry announces | FerroEHR commits |
|---|---|
| a patient with a pseudonym of FerroEHR's domain that no `PERSON` declares | a new `PERSON`, with the pseudonym as its `record_subject` and the identifiers announced |
| a merge of A into B | A's `record_subject` references move onto B's `PERSON`, and B's identifiers follow B's announcement |
| the revert of that merge (A `active` again, no `replaced-by` link) | the moved references go back to A's `PERSON`, and each `PERSON` carries its own identifiers again |
| a link (an identifier added) | the `PERSON` carries it, moved from the `PERSON` that gave it up, or written in its domain's `DV_IDENTIFIER` type: the one `[[pix.identifier_domain]]` names, else the one the patient `PERSON`s carry that domain with |
| an unlink (an identifier dropped) | the `PERSON` no longer carries it |
| a delete | the `PERSON` carries none of its patient identifiers |

**A patient with a pseudonym here gets a `PERSON`.** The pseudonym is an
identifier whose system is the clinical domain, `[pixm] assigning_authority`:
the reference by which an EHR names its patient. Under
`record.subject_index = "local"` there is no such domain, and the feed makes no `PERSON`. A patient
announced without one gets none, so FerroEHR keeps a `PERSON` only for
somebody registered for it. When a `PERSON` carries an announced
identifier already, it takes the pseudonym and none is made. The new
`PERSON` holds the pseudonym and the identifiers alone; who the patient is, an
application asks the index, unless you set [`pix.demographics`](#pix). A pseudonym that another patient's
`PERSON` declares is never moved, but by a merge and its revert.

**FerroPIX sends no pseudonym until you name FerroEHR's client.** It puts the pseudonyms of a
domain, and the question whose one is, only in the feed of a client in the domain's
`subscriber_client_ids`. Name the client of `[pix.endpoint]` there, and in
`consumer_client_ids` or `reader_client_ids` as well:

```toml
[[pseudonym_domain]]
namespace = "urn:oid:2.999.7.1"
name = "Clinical domain"
consumer_client_ids = ["ferroehr"]
subscriber_client_ids = ["ferroehr"]
```

- **What you miss without it.** FerroEHR makes no `PERSON` for an announced patient, and a
  merge or a link of a patient it has no `PERSON` for reaches no record. It never hears that
  a pseudonym is in question: the record goes on opening, and nobody is told that documents
  in it can be another patient's ([A record in doubt](#a-record-in-doubt)). Nothing is refused
  and `ferroehr pmir list` shows nothing of it.
- **How to see it.** Read `GET /operator/pseudonym-domains` at FerroPIX: the domain has to name
  FerroEHR's client in `subscriber_client_ids`, and the domain's page in its console shows the
  same list. In FerroEHR, a patient who has a pseudonym at FerroPIX and whom no application
  registered here stays without a `PERSON`.
- **A FerroPIX that runs already keeps the lists in its store.** It reads
  `[[pseudonym_domain]]` only for a domain it does not have, so changing its configuration
  file changes nothing. Change the domain in its console, or with
  `PATCH /operator/pseudonym-domains/{id}`, which takes the three lists together and a
  `reason`. FerroPIX then sends the pseudonyms that exist already.

**Names in FerroEHR are your choice.** By default the feed writes no name, date
of birth or sex: the index knows who is behind a pseudonym, and FerroEHR does not.
With `pix.demographics = true` the feed also writes the name, the date of birth and
the administrative sex, for a patient with a pseudonym here, and nothing else of the `Patient`: no address,
no contact point, no relative.

- **What it means for pseudonymisation.** The party store then names the person
  behind each pseudonym, so the additional information of GDPR Art. 4(5) is held
  in FerroEHR as well as in the index. The clinical store still holds the
  pseudonym alone. Set it when the applications on FerroEHR need to find a
  patient by name, and count the party store and its backups among the
  places that identify your patients
  ([The pseudonymisation boundary](../pseudonymisation.md#the-subject-link-in-the-party-domain)).
  The three values stand in the stored message too, until it is applied. A refused
  message keeps them until an operator settles it.
- **Only where nothing is.** A value is written where the `PERSON` holds none.
  What somebody wrote stays, and so does what the feed wrote before: a name that
  changes at the index later is not taken over.
- **What is written.** The official name, else the usual one, else the one that
  states no use. Where two differ in the same use, none is. A date of birth may be
  a year or a month.
- **The sex comes from your template.** A template has its own codes for the sex, and
  its `term_bindings` say which of them mean which code of FHIR's
  `http://hl7.org/fhir/administrative-gender`. The feed writes the code bound to
  the one the Registry states, and none where the template binds none. The shipped
  patient template binds `male` and `female`. It leaves `other` and `unknown` unbound,
  because none of its codes means the same. In a template of your own, bind each code
  to `<http://hl7.org/fhir/administrative-gender/id/male>` and the like.
- **Patients from before the setting** are filled in with their next message, or
  all at once by `ferroehr pmir read-back --operator <name>`.

**A split closes at receipt.** FerroEHR stores each message before it
answers, and in the same transaction the identifiers and record subjects an
unmerge or an unlink splits off a `PERSON` stop resolving on every instance:
a contact point's TRC patient, the index and the care relationships no longer
reach the other patient. One instance then applies the messages in arrival
order, each as one demographic contribution committed as the Registry's
client, and records it in the access log as `pmir-message:<id>`. A
redelivered message changes nothing. The Registry's client needs the
`write_care_relationship` grant, which a record subject takes.

**A person you erased does not come back.** When you physically delete the `PERSON` of
a patient, FerroEHR keeps the Registry's own id
of the patient and nothing else, and makes no `PERSON` for them again from the feed.
Register them yourself and the feed binds that `PERSON`. This holds for a patient the
feed had bound to the `PERSON`. For any other one, erase the patient at the Registry
first: FerroEHR cannot tell that a later message is about them.

**What was decided last holds, not what arrives last.** PMIR orders the messages
of one subscription and nothing beyond it. Where two subscriptions lead to one
address and the second is behind, its copy of a merge arrives after the undoing.
Before a message merges two patients, undoes a merge or moves an identifier,
FerroEHR therefore asks the Registry for each of them (`GET [base]/Patient/{id}`,
[ITI-78](https://profiles.ihe.net/ITI/PDQm/ITI-78.html)):

- What the Registry still states is applied. Where it states something else, its
  present state is applied in place of the message.
- A message may name the patient who gets an identifier and leave out the one whose
  `PERSON` carries it. FerroEHR asks for that one too, and applies both.
- While the Registry does not answer, the message and those after it wait, their
  splits in force, and the log says so at each try.
- An answer that settles nothing refuses the message as `unanswered`. A patient the
  Registry does not know any more is taken for merged only while it answers for the
  survivor. A retry asks again.

The Registry has to answer with each change it has sent, as FerroPIX does.

**A message is refused, never guessed.** A message about a merged identity
that states neither the merge nor its revert, an identity two `PERSON`s
carry, an identifier on a `PERSON` of nobody the feed has tied (`contested`), a linked identifier of a
domain with no `DV_IDENTIFIER` type (the log names the domain), a pseudonym
another patient's `PERSON` declares (`pseudonym-held`) or the `[privacy]` rule
refuses (`not-pseudonymous`), a `PERSON` with no mapped place for one
(`unmapped`), a record
subject or an identifier that finds no live `PERSON` to hold it, or a
contribution the commit checks refuse, is kept unapplied with its split in force and logged as
an error. An identity is bound to its `PERSON` when the feed first announces
it while one `PERSON`, of no other identity, carries one of its identifiers; a
merge of two identities the feed never bound is refused.

**One `PERSON` is of one patient.** The feed ties a patient to a `PERSON` that is
nobody's or their own, never to another patient's:

- An identifier announced for a patient without a `PERSON` leaves the `PERSON` that
  gave it up, and does not make that `PERSON` theirs. While its patient still has the
  identifier at the Registry, it stays there:
  [a number of two patients](#a-number-of-two-patients).
- An identifier announced for a patient who has a `PERSON`, while the `PERSON` of somebody
  the feed has not tied yet carries it, is refused as `contested`. From receipt on it
  no longer opens the record it was on. What else the message says is applied. The list
  then names the patients something was left out of, and the others in the message are done.
  When the Registry states the message otherwise by then, or FerroEHR cannot tell whose the
  rest is, it works in every patient of the message again, each by themselves.
- A `PERSON` the feed has not tied to anybody is taken for the patient whose identifier it
  carries. When it carries another identifier too, which the message does not give this
  patient, FerroEHR asks the Registry whose that one is (`POST [base]/Patient/_search`,
  one request for each such identifier, at most 16 for a `PERSON`):

  | The Registry gives it to | What happens |
  |---|---|
  | nobody, or this patient | it is an old or a local number: the `PERSON` is theirs, and the number leaves it |
  | another patient | the message is refused as `ambiguous`, and the `PERSON` stays closed to every identifier. Commit a version of it with its own patient's identifiers alone, and retry the message |
  | no answer | the message waits, and those after it |

  From receipt until the message is applied the `PERSON` is closed to every identifier,
  which takes moments while the Registry answers and no queue stands before it, and as
  long as an outage of it lasts. Run a bulk load at a quiet hour.
- One case neither side can see: a `PERSON` the feed has not tied yet, on which the
  Registry gives one identifier to somebody else by now and none to its own patient. It is
  taken for the new holder's. If the Registry may not know a patient by an identifier on
  their `PERSON`, put that right before you switch the feed on.
- A pseudonym announced for a patient whose `PERSON` declares another one of the domain,
  which neither the message, the Registry nor a merge explains, is refused as
  `pseudonym-held`.
- A pseudonym the Registry announced for a patient before and leaves out of a later
  message is taken off their `PERSON`, from receipt on: see
  [a record in doubt](#a-record-in-doubt).
- A merge into a patient without a `PERSON` leaves the merged patient's own with them,
  and the undoing gives it back. A pseudonym announced for the survivor meanwhile is
  refused as `pseudonym-held`: have the Registry undo the merge and make it again, and
  the survivor gets a `PERSON`. The undoing is refused as `no-holder` while the `PERSON`
  holds the record of a second patient merged into the same survivor, and so is that of
  a survivor who has no `PERSON` for such a record: undo that merge first.
- Two patients on one `PERSON`, as a candidate up to 6.0.0-rc18 could leave them, are never
  told apart by the server. **Each instance closes such a `PERSON` to every identifier it
  carries, the right one too,** when it starts and every five minutes after. It stores
  a refused message for each, `shared-person-<id>` with the reason `ambiguous`, which
  `ferroehr pmir list` shows with the Registry's `Patient.id`s. The `pmir_refused_messages` indicator then reads `DEGRADED`. A contact
  point and an agreement of `attested_care` find no record by these identifiers until you
  have put the `PERSON` right. The record is still reached by its EHR id and through care
  relationships.

This statement finds them, with the Registry's `Patient.id`s. It only reads:

```sql
WITH RECURSIVE line (person_id, bound, pix_id, merged_into) AS (
  SELECT person_id, pix_id, pix_id, merged_into
    FROM party.pmir_identity WHERE person_id IS NOT NULL
  UNION ALL
  SELECT line.person_id, line.bound, i.pix_id, i.merged_into
    FROM line JOIN party.pmir_identity i ON i.pix_id = line.merged_into)
SELECT person_id, array_agg(bound ORDER BY bound) AS registry_ids
  FROM line WHERE merged_into IS NULL
 GROUP BY person_id HAVING count(DISTINCT pix_id) > 1;
```

To put one right, once the last replica of the earlier release has stopped:

1. Find out whose the `PERSON` is. The first version shows whom it was made for. Its
   `record_subject` is the pseudonym its EHR is filed under, and the Registry knows
   which patient has it. When it is of none of the ids, because the Registry deleted its
   patient, first commit a version without the identifiers, and then untie all of them.
   Otherwise the next message ties one of them again.
2. Make a backup. Untie every other patient, as the owner of the party tables, and check
   that the statement reports one row:

   ```sql
   UPDATE party.pmir_identity SET person_id = NULL, updated_at = now()
    WHERE pix_id = '<the other Patient.id>';
   ```

3. Read the `PERSON` as it stands. A `record_subject`, a name, a date of birth or a sex
   of another patient may have been written into it while they were tied. Commit a
   version without what is not its patient's. Do this before step 4: while the `PERSON`
   declares the other patient's pseudonym, their message is refused as `pseudonym-held`.
4. Retry the refused messages (`ferroehr pmir retry <id> --operator <name>`): for each
   patient the newest one that names them. FerroEHR refuses the retry of an older one with a
   conflict that names the later message and says how to go on: step 5. A retry of the `shared-person-` one reads the patient
   still tied at the Registry. It does not read the untied patient: have the Registry
   announce them. Until each refused message is applied or settled, what it
   closed stays closed.
   Was the other patient merged into a third one meanwhile, the references to the record
   went along: have the Registry undo that merge after step 2, and make it again.
5. A message cannot be retried once a later one names one of its patients. Work its
   patients in as the table under "A retry is refused once" says, and only
   then settle it with
   `ferroehr pmir settle <id> --decision lift-splits --reason <text> --operator <name>`.
   **Do this only when the `PERSON` carries its own patient's identifiers alone.** Lifted
   earlier, the wrong identifier opens the record again. It is closed within five
   minutes only while two patients are still tied to it.
6. Run the first statement again, which now finds no row for the `PERSON`, and look both
   identifiers up.
7. See what was opened meanwhile. The revision history of the `PERSON`
   (`GET /demographic/versioned_party/{id}/revision_history`) names the message behind
   each change, as `PMIR ITI-93 message <id>` or as found by reading back. So it shows
   from when to when the `PERSON` carried the other patient's identifier. For that time,
   read the [access log](../access-log.md#reading-the-access-log-over-its-rest) of the
   EHR of each `record_subject` the `PERSON` declared in any of its versions:

   ```sql
   SELECT l FROM ACCESS_LOG_ENTRY l
   WHERE l/ehr_id/value = $ehr_id
     AND l/time_recorded/value >= $from AND l/time_recorded/value <= $until
   ORDER BY l/time_recorded/value DESC
   ```

   An entry names who opened the record and by which authorisation. It does not name the
   identifier that led there, so a person has to judge which of them meant the other
   patient, and whose a document written in that time is.

**A merge never loses the link from a patient to their record.** When the
survivor's `PERSON` is deleted, or the one a revert gives the references back
to, the message is refused as `no-holder` and every `PERSON` keeps what it
declares. A revert is refused the same way when the survivor no longer declares
a reference the merge moved. Retry the message once the `PERSON` is live again,
or, for a revert, once it declares the reference itself; otherwise settle it and
correct the identity at the Registry.

**A feed that stood still is made up for.** A Registry that can deliver no
longer sets the subscription to `error`. FerroEHR checks the subscription every
minute. From the last check that found it active, the `pmir_feed` health
indicator reads `DEGRADED` and says since when, and the
`pmir_feed_behind_seconds` gauge counts for how long; both stay so until the feed
is whole. Records are served all the while.

- FerroEHR switches a subscription in `error` on again when the Registry states
  that it goes on with the first message it could not deliver: a `Subscription`
  with the extension
  `https://ferropix.eu/fhir/StructureDefinition/subscription-resumes` of `true`,
  as FerroPIX 0.0.71 and later answers. Otherwise you switch it on, at the
  Registry. FerroEHR never switches on a subscription in `off`, which somebody
  switched off.
- With that statement nothing is missing once the subscription is active again:
  the Registry kept every message and sends them in order. An outage of either
  side costs no more than the wait.
- In every other case FerroEHR reads each patient it has tied to a `PERSON` back
  from the Registry, one by one (`GET [base]/Patient/{id}`,
  [ITI-78](https://profiles.ihe.net/ITI/PDQm/ITI-78.html)): after `off`, during
  which a Registry keeps no message; after `error`, or more than five minutes
  without a check, when the Registry states nothing; when it had to make the
  subscription again; and at the first start with this release. A merge, its revert
  or an identifier it missed is then applied as a message of the feed is, and the
  contribution says that it was found by reading back. The indicator says how many
  are read, and a restart goes on where it was.
- Two things no check can see: a message somebody passed over at the Registry, and
  a subscription switched off and on again between two checks. Run `ferroehr pmir
  read-back --operator <name>` after either, and FerroEHR reads everybody back.

Give the credential of `[pix.endpoint]` the right to read patients
(`system/Patient.rs`: retrieve and search) beside the one to subscribe, and serve
ITI-78 at the same base address: without it no merge is applied. Set
`[pdqm] deprecated` to `inactive`, the default, in FerroPIX: with `omit` it answers `404` for a merged
patient. While reading back, no answer proves neither a merge nor a removal, so
FerroEHR changes nothing for such a patient, and one message refused as
`unanswered` names them all. Look them up at the Registry; a retry of that message
has every tied patient read back again, `discard` closes it, and `end-claims` closes it and
ends what those of its patients wait for whom the Registry has not in use, as
[a number of two patients](#a-number-of-two-patients) says.

Reading back also asks about each patient who waits for
[a number of two patients](#a-number-of-two-patients), with or without a `PERSON`. They wait for
it no longer once the Registry has them in use, knows the domain and states the number for them
no more. When it does not settle that, the reading goes on with the next patient, and the same
message names them. A merge the Registry states of one of them is worked in.

**An upgrade of FerroPIX from before 0.0.72 needs one step for the feed.** Since
0.0.73 a subscription belongs to the client that made it, and one from before
0.0.72 has no client on record. FerroPIX answers `404` for it, so FerroEHR makes a
new one, and every change then arrives twice until you act. The second copy changes
nothing, whenever it comes.

1. Stop FerroEHR, upgrade FerroPIX and read its `GET /operator/subscriptions`.
2. Give FerroEHR's subscription, the one with your feed address, to the client of
   `[pix.endpoint]`: `POST /operator/subscriptions/{id}/client`. Then start
   FerroEHR.
3. If FerroEHR ran in between and there are two, end the one without a client
   (`POST /operator/subscriptions/{id}/end`), but only once
   `GET /operator/deliveries` no longer lists it: ending it drops the messages that
   still wait for it.

**Documents written while a merge stood are looked at by a person.** While two
patients are merged, a lookup of either one arrives at the survivor's record, so
what is written about the other goes there. When the merge is undone, FerroEHR
gives the references and identifiers back and moves no document: it cannot know
whose one is. It opens a review instead, and the `pmir_undone_merges_open` gauge
counts the ones that wait. An operator works it off with `ferroehr pmir`, on the host or in the
container the server runs in; each command takes `--operator NAME`, whom the
access log names:

| Step | Command |
|---|---|
| List the undone merges, those with something to decide first | `ferroehr pmir undone-merges` |
| Read one: every document of either record with a version from that time, by whom and through which system it was written, and the query of the access log that says who read the record then | `ferroehr pmir undone-merge MERGE_ID` |
| Leave documents where they stand, with a reason | `ferroehr pmir decide MERGE_ID`, with `--input FILE` or standard input holding `{"decision": "leave", "objects": […], "reason": …}` |
| Move documents into the other patient's record, with a reason | the same with `"decision": "move"`, and `"to": "<ehr_id>"` where that patient has more than one record |

- The time runs from the receipt of the merge until its undoing was applied here.
  A merge found by reading back counts from the last check that found the feed
  whole.
- FerroEHR does not know under which number somebody looked the record up. Where
  the document itself names whom its data was received for
  (`FEEDER_AUDIT_DETAILS.subject`), the review shows it, masked.
- Reading a review is recorded in the access log of both records.
- `nothing-written` and `cannot-tell` are two answers. The second says why: a
  patient who had no `PERSON` here, or a record that cannot be read here. Close
  such a review with a decision that names no `objects`.
- openEHR has no operation that moves a document. A move writes the latest version
  into the other patient's record as a new composition, with content, composer,
  times and `FEEDER_AUDIT` as they were, and then deletes the one here. Logical
  deletion is meant for this: "information about a different patient has been
  incorrectly committed to a record, and has to be removed" (RM Common IM, Logical
  Deletion). Both histories stay, and each audit names the other version, who
  ordered the move and why. A move that stops half way leaves the document in both
  records; the review calls it `unfinished`, and the same decision finishes it.
- A document a connected system wrote is not moved by default
  (`written-by-a-connected-system`): the system may still correct it and keeps its
  own link to it, so the move belongs there. The review names the system. With
  `"even_if_from_a_system": true` you move it all the same. A later correction from
  that system will then meet a deleted document.
- Where that system moves the document itself, it deletes the one here with an audit
  that begins `Moved after an undone merge to <version>. `, the version being the
  document in the other patient's record. The review then shows it as moved and asks
  nobody about it; an open review is looked into again every ten minutes.
- A `mixed` document also has a version from before or after that time, so a part of
  it is right where it stands. Do it by hand: commit a version here that holds what
  belongs to this patient, write what belongs to the other patient into their
  record, and leave the document with that reason.
- A document whose content only another release of the Reference Model defines is not
  moved (`of-another-release`): a `GENERIC_ENTRY` written under
  `spec_profile = "stable"`, once the server runs with `development`, or a document of
  RM 1.2.0 once it runs with `stable`. A move that stopped after its copy is finished under either.
  Write what it says into the other patient's record, leave the document with that
  reason and delete it.
- `what_to_do` says in words what a person can do about a document that cannot be
  moved, or about a move that stopped half way.

**An operator settles a refused message.** A refused message keeps what it
split unresolved until an operator acts on it with `ferroehr pmir`, on the host or
in the container the server runs in:

| Step | Command |
|---|---|
| List the refused messages, and since when the feed is not whole. A message that names several patients is refused only for the ones FerroEHR cannot work in, with those a merge, a question, a number or a pseudonym ties to them; everybody else in it is applied. A further refused part has the id of its message with a number behind it, such as `<id>:2`. Each is listed with its refusal code, receipt and refusal time, apply attempts, `stopped` (how many commits of it the database refused since it was received or retried), the Registry's `Patient.id`s it names and the `PERSON`s it keeps split, as counts; no identifier value | `ferroehr pmir list --operator <name>` |
| Retry a message once its cause is fixed, such as a `[[pix.identifier_domain]]` entry or a grant added: it goes back to its arrival position and a running instance applies it next | `ferroehr pmir retry <id> --operator <name>` |
| Settle it without applying it: `discard` keeps its splits, `lift-splits` removes them so its identifiers and record subjects resolve as before the message; the reason is recorded | `ferroehr pmir settle <id> --decision <decision> --reason <text> --operator <name>` |
| Open the numbers of a `PERSON` that [stay closed after a refill](#numbers-closed-after-a-refill), once you checked them at the Registry | `ferroehr pmir open-numbers <person> --reason <text> --operator <name>` |
| Approve a merge or a pseudonym that waits (see below). Without `--yes` it prints what the approval does and approves nothing | `ferroehr pmir approve <id> --yes <digest> --operator <name>` |
| Confirm a merge that stands although nobody was asked, or every one applied until a moment ([when it is asked for](#a-merge-nobody-confirmed)). Without `--yes` it prints what the confirmation is of and confirms nothing | `ferroehr pmir approve <id> --yes <digest> --reason <text> --operator <name>`, or `--applied-until <time>` in place of the id |

A retry is refused once a message received after it that names one of the same patients
was applied, refused or settled: the older announcement could put back what changed
since. The conflict names each patient a later message names, that message and its state, and for
everybody else in the older one whether the reading back reaches them or the Registry has to
announce them. The state says what to do:

| The later message | What to do |
|---|---|
| applied | Its patients stand as it says. When the older message names somebody else too, their news is not applied: `ferroehr pmir read-back --operator <name>` reads who is tied here, and the Registry has to announce the others again. The conflict says which is which. Then settle the older one |
| refused | Retry the later one first. Applied: the row above. Refused again: the row below |
| settled, or refused again | Have the patients worked in anew: `ferroehr pmir read-back --operator <name>` reads every patient who is tied here, and finds a merge too. It does not read one who is not tied: have the Registry announce them again. Look for the sign that they were: a message `read-back-…`, or the new announcement, that names the patient and is `applied` (the statement below). Settle the older message only after that, because it is the last copy of what was said |

A message refused as `commit` has an `sqlstate` when the database refused it five times in a
row: `23505`, `40001` or `40P01` for another commit at the same moment, which a retry may get
past, and otherwise class 22 or 23 for a value it does not take. Without an `sqlstate` the commit checks refused it, a
missing grant of the feed's client for example, and the server's log says which.

FerroEHR asks the Registry about each patient of a message it takes apart. A Registry that is
down at that moment, or that leaves out a patient merged since, can therefore leave up to one
part per patient refused as `unanswered`. `ferroehr pmir retry` takes one id. Once the Registry
answers again, this retries every message refused as `unanswered`, the one that names the
patients a reading back had no answer for included:

```shell
ferroehr pmir list --operator <name> \
  | jq -r '.messages[] | select(.reason == "unanswered") | .message_id' \
  | while read -r id; do ferroehr pmir retry "$id" --operator <name> </dev/null; done
```

`ferroehr pmir list` shows refused messages alone. This statement shows every message about
the patients of the older one, in the order they came in:

```sql
SELECT message_id, state, received_at, identities FROM party.pmir_message
 WHERE identities && (SELECT identities FROM party.pmir_message WHERE message_id = '<older id>')
 ORDER BY sequence;
```

A discarded message can still have its splits lifted. No step applies a message by the operator's choice of
`PERSON`, identifier or survivor; an identity conflict is corrected at the
Registry, whose next message applies. Every list (one record per message),
retry and settlement is an access record naming the operator and
`pmir-message:<id>`. The CLI records the `--operator` name as the
principal and the operating-system account that ran it, its effective user as
`os:<name>/<uid>`, as the record's client.

While refused messages wait, the `pmir_messages_refused` gauge counts them,
and the `pmir_refused_messages` health indicator reads `DEGRADED` from
`pix.refused_degraded_at` of them on. It never withdraws readiness.

A patient whose `PERSON` was physically deleted here gets none from the feed again,
under their identity or one the Registry merges it into. The `pmir_persons_not_made`
counter counts the announcements this holds for, and the log names no patient. A
`PERSON` somebody registers is bound as any other.

| Key | Type | Default | Description |
|---|---|---|---|
| `pix.endpoint` | [endpoint table](#the-endpoint-table) | required | The Registry: `url`, its FHIR base (`[base]` of `[base]/Subscription`), `timeout` for one ITI-94 exchange, `retry`, the TLS and the credential the Registry authorizes a subscriber by. |
| `pix.feed_issuer` | URL | required | The issuer of the access token the Registry presents with each ITI-93 message, one of the `[auth]` issuers. |
| `pix.feed_client_id` | string | required | The `client_id` of that token. |
| `pix.identifier_domain` | array of tables | none | Per identifier domain, its `system` and the `identifier_type` a linked identifier of it is written with, such as `MR`; a protected scheme's code keeps the identifier sealed. |
| `pix.refused_degraded_at` | integer | `1` | How many refused messages still to retry or settle turn the `pmir_refused_messages` indicator `DEGRADED`; at least 1. |
| `pix.demographics` | boolean | `false` | Whether the feed also writes the name, the date of birth and the administrative sex the Registry states, where the `PERSON` holds none. FerroEHR then names the person behind the pseudonym. |

```toml
[server]
public_base_url = "https://cdr.example.org"

[pix]
feed_issuer = "https://idp.example.org/realms/hospital"
feed_client_id = "ferropix"

[[pix.identifier_domain]]
system = "urn:oid:2.999.1.1"
identifier_type = "MR"

[pix.endpoint]
url = "https://pix.example.org/fhir"

[pix.endpoint.credentials.oauth]
token_endpoint = "https://idp.example.org/realms/hospital/protocol/openid-connect/token"
client_id = "ferroehr"
client_secret_file = "/run/secrets/pix-client"
```

**Our own design:** the subscription criteria, acknowledging once a message
is stored, the binding of an identity to its `PERSON`, the split at receipt,
the refusals and their retry and settlement. PMIR 1.6.0 §2:3.93.4.1.3 leaves a Consumer's handling of a
message to its capabilities.

### A record in doubt

A pseudonym can be of either of two patients who were held for one person while it was
made. The record under it is in doubt until a steward answers at the index. FerroPIX says
so in its messages, and says whether the pseudonym stays with its patient meanwhile. From
another index a pseudonym counts as in doubt once it is left out of its patient's list.
What one patient's message says is about that patient: the pseudonym leaves another one
only when theirs says so, or when the index names who has it or says that nobody can tell.

**Nothing here is urgent enough to guess.** The notice stands: leave the record until
somebody who knows the patients is there.

#### What waits for a person

`ferroehr pmir list --operator <name>` shows under `records_in_doubt` what waits for a
person. The `pmir_records_in_doubt` gauge counts it, with the label
`other_patient_restricted`, and the alerts `RecordInDoubt` and
`RecordInDoubtOfRestrictedPatient` in `docker/observability/alerts.yml` read it:

| `to_do` | What to do |
|---|---|
| `open` | look with a clinician whose results they are, and have a steward answer it at the index; with `"stated": false` nobody will there, so [answer here](#a-registry-that-does-not-say-what-is-in-question) |
| `nobody-can-tell` | nobody can tell whose it is: [move its documents](#documents-of-another-patient) |
| `answer-not-applied` | the index has said whose it is, and the message is not applied: retry the refused message, or have the index send that patient again. After an `answer` given here there is no message to retry: FerroEHR reads that patient back from the Registry, and asks again until the Registry answers |
| `waits-for-approval` | its patient is known and has a sign-in or a representative, so an administrator decides first: find it under `waiting` and [approve it](#a-patient-with-a-sign-in-or-a-representative) |
| `still-to-erase` | the record is of a patient who was erased meanwhile: erase it (`DELETE /admin/ehr/{ehr_id}`) |
| `stands-again` | a document that was moved out of it is back with a restore, by its id in `documents`: [decide on each](#a-document-that-stands-again-after-a-restore) |

#### Until the answer

| Until the answer | The pseudonym stays with its patient | It is at neither patient |
|---|---|---|
| The record in doubt | opens by that patient's number and takes new documents | opens by neither number, from the receipt of the message on, and takes no new document (`409`) |
| A document that stands in it | can be changed and deleted | can be changed and deleted |
| A restriction of processing on the whole record of the other patient | does not close it: [read what that means](#a-restriction-and-a-record-in-doubt) | holds for it too, as a row of its own in the register, and ends with the one it follows |
| An erasure of one of the two | the other patient's leaves it; their own erases it with every document in it, also one that is the other patient's, so ask the steward first | leaves it, since it can be the other one's |

Both patients' own records, and the record in doubt where it opens, say `record-in-doubt`
with the day
([what holds of the whole record](../using-the-api/resources.md#what-holds-of-the-whole-record)):
documents there can be another patient's, and documents of the patient can be missing.

The answer comes from the index. When it is one patient's, the record opens by that
patient's number. When the index says `neither`, nobody can tell any more whose it is, and
documents of both can stand in it. It opens for nobody and takes no new document, the
notice stays at both patients, and so does a restriction it follows, until
[somebody has moved its documents](#documents-of-another-patient) and says so.

When the index deletes the patient who has the record, the question ends and the record
stays as it is. **Documents of the other patient can still stand in it, and nobody is told
any more.** When it deletes the other one, or either one while the record is at neither,
the question stays until somebody answers.

#### Documents of another patient

A document can stand in a record that is not of the patient it is about: before the answer,
after it, since a pseudonym goes to one patient as a whole, or for good when nobody can
tell. Moving it works while the record is open and its patient still has it, so a steward
who sees that only a few documents are the other patient's can have these moved first and
then give the record to its patient at the index.

A clinician who knows the patients, or a data steward, says whose each document is. An
operator carries it out and names them:

1. `ferroehr pmir list --operator NAME` names the record (`ehr_id`). After the answer it is
   not in the list any more; take the `ehr_id` from the record itself.
2. `ferroehr pmir record-in-doubt EHR_ID --operator NAME` prints its documents, the name
   and the template of each version, who wrote each, what a move leaves behind (`left_behind`), until when one is held
   from the patient's own access (`held_from_patient_until`), and under `move_to` the other records of
   the patients it can be of. A patient without one gets their EHR first, under the
   pseudonym the index gives them. `patients` and `move_to` name each patient by the index's
   `Patient.id` alone: **look that id up at the index and compare who it is with what the
   document says, before you fill in `to` or `patient`.**
3. `--document OBJECT_ID` prints the latest version of one document for who decides. Read its
   earlier versions too, by the `version_uid` of each: see
   [a document of both](#a-document-of-both-patients).
4. `ferroehr pmir sort-record EHR_ID --operator NAME` with `--input FILE` or standard input
   holding the decision moves them:

   ```json
   {
     "decision": "move",
     "versions": ["0d6c7f1e-3b7a-4c2e-9f61-2a8e5d4c3b21::cdr.example::1"],
     "to": "7d44b88c-4199-4bad-97dc-d78268e01398",
     "decided_by": "J. de Vries, internist",
     "reason": "the findings are of the other patient"
   }
   ```

   `versions` holds the `version_uid` of each document as you read it. One that was changed
   since is refused: read it again. So is one that was restricted or attested
   meanwhile. Each document is moved by itself, so the error says how many were moved
   before the one that is refused. Those stay moved: print the record again and name the rest in a
   new decision. `back` does the same.
   Always name `to`: there is no default that could be the wrong patient.
5. Went one to the wrong patient? `{"decision": "back", "objects": […], "decided_by": …,
   "reason": …}` on the same record takes it back, with the object id it had here. Only a
   document this command moved comes back, and only while nobody has changed, attested
   or restricted it there.
6. For a record nobody can place, once it holds no document: `{"decision": "empty",
   "decided_by": …, "reason": …}`. That ends the notice, the `409` and the restriction it
   follows. The same word of the index later opens nothing again; another word does, and so
   does a document that comes back, with `back` or with a restored store. Does the notice
   stay at a patient all the same? Look under [`numbers_of_two`](#a-number-of-two-patients).

`record-in-doubt` lists the first 500 versions of the documents, those that still stand
first, and says `"truncated": true` when there are more. A document it does not list is moved
by the `uid` that `--document` prints all the same, and `empty` counts every document of the
record.

Under `decisions` it prints each decision on the record, the newest first: what was decided,
by whom (`decided_by`), why, which operator carried it out and when. A later decision takes
none of them away. The erasure of a patient the record can be of takes the reason and their
id out of the answers; the erasure of the EHR a document was moved to does so for that move.
Who decided and when stays.

A move writes the latest version into the patient's record as a new composition and deletes
the one here, both or neither. Content, composer, times, `FEEDER_AUDIT` and the origin the
version was stored with stay as they were. An image kept inline, from before there was an
object store, goes into the store. The commit is the operator's, now. Each audit names the
other version, who decided and why, and the access log of both records names the operator.
The change feed has one creation and one deletion, and none for a record under a restriction.
A subscriber takes the copy for a new document. Under a restriction it hears nothing, so it keeps
the document in the wrong record until the restriction is lifted: tell whoever runs it.

| Goes along | Stays with the deleted document |
|---|---|
| images, a retention hold, a restriction of the whole record of either patient | attestations and a signature, tags, links from other documents, folder entries, earlier versions |

Somebody attested or signed the document? Then the move is refused until you add
`"even_if_signed": true`: the copy is neither, so have it signed again where that matters.

**The earlier versions stay readable here** for who may read the versions of a deleted
document of this record, and they are still the other patient's data. Where that is not
acceptable, restrict the document in this record
([restriction of processing](../compliance/retention.md#restriction-of-processing), with its
`vo_id`): nobody reads it then until somebody lifts it. FerroEHR has no erasure of one
document. The [erasure of the EHR](../operations-admin-apis.md#physical-deletion) a document
was moved to takes its content out of this record too.

**A restriction of processing of either patient stays in force and does not stop the
move, or the way back.** The document is stored where it belongs (GDPR Art. 18(2)). One that
goes to a restricted patient is restricted there, and its earlier versions are restricted
for as long as theirs is, in every record it passed. The same holds when the patient asks for
the restriction after the move. Lift nothing for it. A restriction on the document alone
does stop it: lift that one first, and set it again on the copy.

**A hold of a professional on the patient's own access goes along with the move, and with the way
back** (EHDS Art. 3(3)): the copy is held from its patient from its first moment, until the same
time and never past the copy's own limit, the `max_delay` of the register. `held_from_patient_until`
says before the move when the hold ends, and not why it was placed. A hold that has ended or is
released by the time of the move is not placed on the copy. A hold by category is placed on the copy anew, as on any
new document, since nobody explained it to this patient yet. The register and the access log of the
record the document goes to name the hold that came along, and nothing of the other patient.

**On the way back the document as it stood here decides.** While it is held here, what comes back
is held until the same end, also when it was explained to the other patient. Once that hold has ended
or is released, its patient reads what comes back, with no new hold by category. Only a hold that a
professional placed themself on the copy at the other patient counts as well, and the later end
applies.

**A restriction or a retention hold set after the move does not reach the copy.** It stays on
the document here, for its earlier versions. A hold on the patient's own access is placed on the
copy as well, until the same time and never past the copy's own limit, since a patient who has
read a result cannot unread it; the register there says that it came with the move. A copy that a
professional has released since is not held again. A release here leaves the copy held, since
explaining the document to one patient explains nothing to the other: whoever explains it there
releases it with `POST {ext}/admin/access-delay/release` and the `ehr_id` and `vo_id` of the copy
([the admin APIs](../operations-admin-apis.md)). Whoever sets a restriction, a retention hold or a
hold on the patient's own access on a document that was moved is told `document-moved` in the
header `ferroehr-notices` of the `204`, also when they had to wait for the move. With
`document-moved=<version_uid>` it names the copy, for a caller whose role, scopes and access
directives let them read it there without an emergency or another stated reason. To anybody else
it says nothing of that record. A restriction of the whole record here says nothing of the
documents that left it.

`record-in-doubt` lists for the operator, under `not_on_copy`, each such document with its
`marks` (`restriction`, `retention-hold`) and the copy; `copy_held_until` says until when the
copy is held from its patient, where nothing is to do. `pmir list` names the record with
`not_on_copies`, how many documents have a mark still to set, also once nothing else is in doubt
about it. Set the same on the copy and the entry goes; lift it on the document here and it goes
too. Does the copy need none? Then say so, with the `object_id` and the `marks` of the entry:

```json
{
  "decision": "dismiss",
  "objects": ["0d6c7f1e-3b7a-4c2e-9f61-2a8e5d4c3b21"],
  "marks": ["restriction"],
  "decided_by": "J. de Vries, internist",
  "reason": "the restriction is about the earlier versions"
}
```

It is refused when somebody has set another mark since. What was dismissed stays listed, with
who decided it, when and why.

`undone-merges` and `undone-merge` say the same of the documents moved there, and the decision
`dismiss` takes `objects`, `marks` and `reason`. Such a move takes a retention hold and a
professional's hold on the patient's own access along, as above.

Tell the restricted patient which document was moved and that their restriction stands
(GDPR Art. 18(2)), and tell whoever had received the document from the wrong record
(Art. 19).

**Tell those who treat either patient.** An allergy or a result leaves one record and
appears in the other, and no notice tells them. The commit is of the day of
the move and the clinical times are the old ones, so sort results by their clinical time.

A document a connected system wrote is moved in that system
(`written-by-a-connected-system`), or here with `"even_if_from_a_system": true`.

##### A document that stands again after a restore

A backup of the clinical store from before a move has the document where it was. The replay of the
journal of withdrawals names it, and the record is in doubt until you decide on each document in
`documents`. The record stays with its patient meanwhile and takes new documents.

Each has `went_to`, the EHR it had gone to, and `became`, the version it was there, until that EHR
is erased. Both are as of before the restore.

- It is the other patient's, and the merge of the two was undone: decide on it again with
  `ferroehr pmir decide MERGE_ID`, which `ferroehr pmir undone-merges` names.
- It is the other patient's otherwise: move it again with `"decision": "move"`. Where `move_to` of
  `record-in-doubt` is empty, write it into their record first, read it back, then delete it here.
- It belongs here: `{"decision": "keep", "objects": […], "decided_by": …, "reason": …}`. The
  record keeps who said so and why, among its `decisions`.

##### A document of both patients

A problem list, an allergy list or a medication list can hold entries of both patients, or
be one patient's in version 1 and the other's in version 2. A move takes the latest version
whole and takes the document from the first patient. `earlier_versions` under `left_behind`
says how many versions stay. Where both patients are in a document, do not move it: write
what each one needs into their own record by hand.

##### By hand

**With the REST API alone** a client does the same by hand, for each document:

1. Read it: `GET {base}/ehr/{ehr_id}/composition/{object_id}`.
2. Create it in the other EHR: `POST {base}/ehr/{other_ehr_id}/composition`, without its
   `uid`, and with an audit `description` that names the version it came from, who decided
   and why.
3. Read the new one and compare. Only then delete the first:
   `DELETE {base}/ehr/{ehr_id}/composition/{version_uid}`, with a `description` that names
   the new version.

These are two commits, so a failure between them leaves the document in both. A restriction
refuses each step, nothing goes along but the content, and the committer is the client's
user. openEHR has no operation that moves a document between two EHRs: the commands are our
own design, on its logical deletion (RM Common IM, Logical Deletion).

#### A restriction and a record in doubt

A record its patient still has stays open for their care when the *other* patient has a
restriction of processing. **Documents of the restricted patient can stand in it until the
steward answers.** `ferroehr pmir list` marks it with `other_patient_restricted`, so ask
the steward first about these. When the answer is that the record is the restricted
patient's, the restriction is in force on it before it opens by their number, and ends
when theirs is lifted. After the answer you can lift it on this record alone. Tell the
patient first (GDPR Art. 18(3)).

While the record is at neither patient, or nobody can tell whose it is, a lift on it does
not last: it answers `204`, and the restriction is back at once. It ends with the patient's
own.

The ground is GDPR Art. 18(2): restricted data may be processed "for the protection of the
rights of another natural or legal person", here the care of the patient who has the
record. The controller tells the restricted patient so.

A restriction that stood on the record before the two were taken apart stays on that
record alone. The patient who gets a new record has none there, although it may be theirs:
have an operator look, and restrict that record too.

#### A Registry that does not say what is in question

Without the extension in its messages a question ends when a later message states the
pseudonym for a patient. A Registry that never does leaves it to you. When
`ferroehr pmir list` shows the record with `"stated": false`, somebody who knows the patients
answers here, with `ferroehr pmir sort-record`:

- `{"decision": "answer", "patient": "<one of patients>", "decided_by": …, "reason": …}`:
  the record is this patient's. FerroEHR reads this patient back from the Registry before
  anybody else and works it in; until then the record is listed as `answer-not-applied`.
- `{"decision": "nobody", "decided_by": …, "reason": …}`: nobody can tell. The record stays
  closed until [its documents are moved](#documents-of-another-patient).

FerroEHR knows only the `patients` of the message that left the pseudonym out. When that
message named one of the two alone, the other one's record says nothing of the doubt and is
not under `move_to`: write their documents there by hand, as the [REST steps](#by-hand) say.
**Only the patient named can be given in an `answer`. When the record is the other one's, do
not answer with the only name offered:** take `nobody`, and write by hand.

The answer stands until the Registry states the pseudonym for somebody else or says a word
of the question itself. A question the Registry asked is answered there alone.

Was the answer wrong? `{"decision": "withdraw", "decided_by": …, "reason": …}` takes it back,
an `answer` and a `nobody` alike. The record is in doubt again and takes no new document from
then on, and each of its `patients` has the notice again. **From that moment on it opens by
nobody's number, also while the Registry does not answer**: a look-up of the patient the
answer named gives their own record alone. Whoever kept its `ehr_id` and may read it is told
`record-in-doubt`, a caller in an emergency too. The right answer can follow at once.
What of the answer waited for an administrator is listed no more.
Then look for documents written meanwhile: they went to the record of the wrong patient.

FerroEHR does not check `decided_by`: it is what the operator typed. Keep the decision in
writing, and name that ticket or letter in `reason`, without an identifier of the patient.

#### An erasure and a record in doubt

The erasure of the EHR of one of the two patients answers `record-in-doubt` with the day in
`ferroehr-notices`, and the erasure of their `PERSON` prints a line: documents of theirs can
stand in the other record, which stays. Look at it with `ferroehr pmir record-in-doubt`.
While a merge of the two waits for an administrator, the erasure of the `PERSON` names the EHRs of
the other patient, which stay. Write them down: nothing here names the two together afterwards.

That answer comes when the erasure is done, so **look, and move first**. The erasure of the
record in doubt erases the documents of the other patient in it too. After an answer the
erasure says nothing, and documents of the erased patient can still stand in the record that
went to the other one.

#### A number of two patients

A Registry can state one number for two patients: FerroPIX does when a steward takes a
record out of a person and both carry the number of an authoritative domain, and so does a
typing error at one source. FerroEHR then applies the message without that number:

- The number stays with the patient who has it here, and opens their record as before.
- The other patient gets everything else the message says, their new pseudonym and their
  own numbers among it. The number does not open their record.
- An application that opens the record of either one is told `record-in-doubt`
  ([what holds of the whole record](../using-the-api/resources.md#what-holds-of-the-whole-record)):
  whoever looks the other patient up by the number gets the first one's record, so new
  documents there can be the other one's and be missing in their own. A query tells it
  only when its request names the EHR as `ehr_id`, and a read of one document does not.
- **A caller who has the number and nothing else gets no record by it**: a MyHealth@EU
  [contact point](../identity-providers.md#the-myhealtheu-contact-point-route) and a
  credential that attests care under an agreement of `attested_care`. They cannot check
  whose record it is. The refusal says why, and it holds for the partner of the first
  patient too. A carer with a stored relation, an access with a justification such as an
  emergency, and the patients themselves reach the record as before.
- **A query of such a caller that finds nothing is refused with the same reason**, because
  an empty answer reads as "nothing is recorded". That holds for no rows, for an aggregate
  that read no record, such as a `COUNT` of 0, and for rows of constants alone. It is refused
  wherever the access policy could have left something out, so a carer with a stored
  relation who also attests this number can be refused where the record is truly empty.
- A number neither patient had here opens nobody's record while both have a `PERSON`. When
  one of them has none, it opens the other one's record, with the notice.
- FerroEHR keeps no number of a patient without a `PERSON` while nobody else has it, so
  each time a `PERSON` gets a number it asks the Registry who else has it (ITI-78). Until
  the answer the number opens that record without the notice, which follows at the end of the
  asking and within about a minute of the answer. No message waits for the asking. After three
  patients in a row without an answer the Registry is left alone for a minute. One patient it has no answer for is asked about again in the next round. The
  `pmir_numbers_to_ask` gauge counts the patients still to ask about, one whose number the
  index left out while a merge waits among them, and
  `pmir_numbers_to_ask_age_seconds` says for how long the first one waits. Both are written
  every minute while the asking goes on. The count falls as the Registry answers, and one that
  stays the same means that it does not. The age says less after an upgrade, since everybody
  waits from the same moment and it grows until the last one is answered. The upgrade has
  every patient with a `PERSON` asked about once, and a first load does the same. One is asked
  about after the other, and whoever the feed brings meanwhile before those of the upgrade.
  Calculated from a short run against a stub that answers at once, 100,000
  patients with one number each take about 5 minutes, and the time the Registry needs for
  100,000 searches comes on top.
- FerroEHR does not ask about a number that reaches a `PERSON` over the API or SCIM.
- When the patient who has it is merged into another one, the survivor keeps it, with the
  notice.

`ferroehr pmir list --operator <name>` shows under `numbers_of_two` the domain, the
patient whose record the number opens (`opens_for`, `ehr_ids`) and who else it is stated
for (`also_stated_for`), and never the number. `by_number_alone` is `refused`: a partner who
has the number and nothing else gets no record by it. The `pmir_numbers_of_two` gauge counts
them, and the alert `NumberOfTwoPatients` reads it. **Have a steward correct it at the
Registry.** Before the steward corrects it, look at what was written since that day in the
record the number opens, and move what is the other one's [by hand](#by-hand): the notice
ends with the correction, and `sort-record` does not take such a record. Once the Registry
states the number for one of the two, that one has it after the next look of the feed,
within some ten seconds.

FerroEHR asks the Registry what it states of that patient before it gives them the number. When
that does not settle it, they keep their place and wait, and `numbers_to_give` in the same list
names the domain, the patient, since when they wait, how often the Registry was asked
(`asked`), when it is asked again at the earliest (`asked_again_at`) and the reason:

| `reason` | What it means | What to do |
|---|---|---|
| `registry-silent` | The Registry did not answer, or its answer to the search by the number does not read or is not whole. | Nothing once it answers again. |
| `patient-unknown` | The Registry has the patient not in use. | Look the patient up at the Registry. |
| `answer-unreadable` | What the Registry answers about the patient does not read. | Have their record corrected at the Registry. |
| `related-unanswered` | The Registry has the patient, and states nothing that reads of somebody they lead to: their survivor, or who has one of their numbers here. | Look under `messages` whom it names beside them, and look those up at the Registry. |
| `read-back-refused` | FerroEHR refused what the Registry states of the patient. | Look under `messages` for the reason, then retry or settle it. |
| `domain-unknown` | The Registry does not know the domain of the number. | Have the domain added there, or look up why it is gone. |

While somebody else has the number, a patient who waits for it can have such a reason too. Then
`not_settled` under `numbers_of_two` names them, with the same fields. A message about them is
lost, as a rule, and the Registry does not say that they have the number no more. For
`patient-unknown` a correction of the number there is not enough:

- When the patient is in use again at the Registry, or merged into the right one, FerroEHR finds
  it by itself at the next question.
- When the Registry has them no more, find the message with the reason `unanswered` that names
  them under `messages`, and run `ferroehr pmir settle <message> --decision end-claims` with
  `--reason` and `--operator`. It asks the Registry about each patient the message names and
  prints under `claims` what `ends` and why (`because`), with a `digest`; it writes nothing. Run
  it again with `--yes <digest>`: it asks once more, closes the message and ends what was printed,
  and with it the notice on the other one's record. When the Registry answers otherwise by then,
  nothing is ended and the new state is printed. Without such a message, run `ferroehr pmir
  read-back` first.

`because` is `not-in-use` for what ends. What stays has `in-use`, `merged`, `answer-unreadable`,
`registry-silent`, or `stated-since` when a message about the patient came in since. A patient who
stays waits on, and the Registry is asked about them again.

The first question after an unsettled one comes after a minute, each next one after twice as
long, up to an hour. The other patients are asked about meanwhile.

After an erasure of the patient who has the number, the other one gets it, although the
Registry can still state it for both. No notice and no row is left of it, since nothing is
kept of an erased patient. Have the erased patient's number taken away at the Registry.

#### Numbers closed after a refill

A release up to v6.0.0-rc22 could lose the table in which patients are looked up by number
([Upgrades](../upgrades.md)). What the Registry took away from a patient meanwhile was not taken
out of their `PERSON`. So [`ferroehr party-binding refill`](config-cli.md#ferroehr-party-binding-refill)
closes the numbers of every `PERSON` when it writes back one that was lost, in a store the feed
has written to. A refill of a store that had them all closes none. After a change of
`[authz.party_binding.patient]` it closes only a patient the feed ties to a `PERSON` that had no
number stored before, which a healthy store does not have for the patients it already had.

- A look-up by a closed number is refused with an error, never with "no such patient". An EHR
  id, a pseudonym and a care relationship open the record as before.
- The Registry is asked who has each number (ITI-78), of eight patients at the same time. They
  open when it gives them to this patient and to nobody else. Where the feed ties the `PERSON` to
  no patient, they open when it gives them to nobody, or when it gives them all to one patient
  whom no message has named yet.
- The refill also has every tied patient read back, which takes a number out of the `PERSON` that
  the Registry no longer gives them. A patient who stays closed is asked about again after ten
  minutes, and after each further answer twice as long, up to a day. When the Registry does not
  answer at all, it is asked again every minute.
- The health page reads `DEGRADED` under `patient_numbers`, with how many are closed.

`ferroehr pmir list --operator <name>` shows under `closed_numbers` how many are still to ask
about (`to_ask`), and each `PERSON` that stays closed with the `answer`: `no-answer`,
`another-patient` or `not-the-patient`. To open one by hand, compare each number in the `PERSON`
with the Registry first. It must give the number to this patient and to nobody else. Take each
other number out of the `PERSON`. Then run
`ferroehr pmir open-numbers <person> --reason <text> --operator <name>`. The store keeps who did
it, why and what the Registry had said.

You do not have to wait until a patient was asked about. The command asks the Registry about that
`PERSON` at once, each time you run it. It opens the numbers when they are theirs. It also opens
them, on your reason, when the Registry does not answer or `[pix]` is no longer configured, and
prints what you have to check. When the Registry gives a number to somebody else, the command
says so and opens nothing. Run it again once you have checked.

A delete at the Registry while the numbers were lost leaves no trace of whose `PERSON` it was. If
the feed also missed a message, and one patient it never named now has every number of that
`PERSON`, the record opens for them.

#### A patient with a sign-in or a representative

A patient whose `PERSON` has a sign-in (`[authz.party_binding]`) follows the Registry as every
other one: their numbers are added and taken off, and with `demographics = true` a missing name,
date of birth or sex is filled in. The feed never writes or removes the identifier they sign in
with, their `userName` or their `externalId`, whatever issuer it has. It writes nothing on a
policy party.

**A merge waits for an administrator** when one of the two patients has a sign-in, is represented
by somebody or represents somebody, now or from a later day. So does a pseudonym the Registry
states for such a patient and their `PERSON` does not declare yet. What else the Registry says of
them is applied. The message itself is applied, so a retry approves nothing.

A merge into a patient FerroEHR has no `PERSON` of, and whom the Registry states without a
pseudonym, does not wait. There is no second record then: the
survivor takes over the `PERSON` and the record of the merged patient.

**While a merge waits, care can miss documents.** The Registry says the two are one person, and
FerroEHR still keeps them apart: each number finds only the documents of its own patient. There is
no time limit: it lasts until an administrator approves the merge or the Registry undoes it. While
a pseudonym waits, no number of that patient finds the record under it. What tells you is the list
of `ferroehr pmir list`, the `pmir_waiting` gauge and the alert `PatientMergeWaits`, so decide on
what waits soon.

Whoever opens the record of either patient, or the one under a pseudonym that waits, is told
`record-in-doubt` with the day it began to wait
([what holds of the whole record](../using-the-api/resources.md#what-holds-of-the-whole-record)).
It does not say why, and names nobody. Both records take new documents, and a restriction of one
of them does not close the other.

- **Who is told:** everybody who may read the record, a caller in an emergency too.
- **Which answers do not tell it:** a query whose request does not name the EHR as `ehr_id`, a
  read of one document, and the write of a `COMPOSITION` or a `CONTRIBUTION`. A query that
  [names it](../using-the-api/resources.md#what-holds-of-the-whole-record), an import and the
  erasure of the EHR do tell it.
- **When:** the notice comes and goes right after the message is worked in. When a store does not
  answer at that moment, it follows within some ten seconds of its answering again.

**Merges an earlier candidate of v6.0.0 applied stay as they are.** Most waited for
nobody, and the upgrade undoes none of them. Where the survivor of such a merge has a representative, that
representative reads the records of both patients. `ferroehr pmir list` shows them under
`standing_merges`: every merge that stands where one of the two has a sign-in or a representation by
now, with the records it moved (`ehr_ids`), who reaches them (`since_the_merge`) and who confirmed it
(`approved_by`, absent while nobody did). One that somebody waits for stands first, with
`refused_at`. `unconfirmed_merges` counts every merge nobody confirmed, the ones not listed too. `several_pseudonyms` lists every `PERSON` with a
sign-in or a representation that declares more than one pseudonym of a domain, also one no merge
tells of, with the records (`ehr_ids`) and who reaches them (`reached_by`). Read both lists after
the upgrade. What you can do:

- **It is right:** [confirm it](#a-merge-nobody-confirmed). It stays listed.
- **It is wrong:** have the Registry undo the merge. Each record then goes back to its patient, and
  the merge leaves the list.
- **It is wrong and the Registry cannot undo it**, because it deleted the survivor (the entry then
  has no `identity` for them) or because there was no merge here: take the pseudonym off the
  survivor's `PERSON` over the Demographic API, and write it on the `PERSON` it belongs to. When the
  Registry states it for the survivor again, it waits for an administrator.

`ferroehr pmir list --operator <name>` shows each one under `waiting`: both `Patient.id`s and
`PERSON`s, who signs in, who represents whom and in whose care each is (`cared_for_by`), the
records that move (`ehr_ids`), what an approval opens and closes, for whom, care teams among them
(`after_approval`), what holds until then (`until_then`) and a `digest` of the records, the numbers
and whoever reaches the records. `ferroehr pmir approve <id> --operator <name>` prints the same for
one of them. `ferroehr pmir approve <id> --yes <digest> --operator <name>` approves what was
printed with that digest. When something came or went since, nothing is approved and the new state
is printed. A record made later for a pseudonym that moves is under it as well. A care team whose
care has ended counts for as long as the `relationship_grace` of the access policy lets it read.

A running instance then asks the Registry once more, compares the digest again as it works the
merge in, and works in what the Registry states by then. When the digest differs by then, nothing
moves: the approval is refused as `approval-outdated`, and the merge or the pseudonym waits on.
Look at it again and approve it with its new digest, which closes the refused approval. An approval
of an answer that was taken back meanwhile is refused so too, and nothing waits any more: close it
with `ferroehr pmir settle <message> --decision discard`. The
approval keeps who gave it and when. A sign-in or a representative written at the same moment
as the merge comes before it, and then the merge waits, or after it, and then it is refused until
somebody confirms the merge. A care relationship written in that very moment is not compared: it
counts as one written just after it.

When the Registry undoes a merge that waits, it leaves the list. When it undoes an approved one,
each record goes back to its patient without an administrator.

**A number the Registry states the survivor without.** PMIR does not say whether the survivor of a
merge is stated with the numbers of the merged patient. A Registry may leave them out at the
merge, and it may withdraw one later: the message reads the same. So
while the merge waits, FerroEHR closes each such number and asks the Registry who has it (ITI-78):

| The Registry names | The number of the patient who waits |
|---|---|
| the patient or the survivor | finds their record again |
| nobody, or a third patient | comes off their `PERSON`, without an administrator. From a [policy party](#a-policy-party-in-the-way-of-a-merge) it does not come off: it stays closed |
| nobody, while it still states the number for the patient or the survivor, or does not know its domain | stays closed, and FerroEHR asks again |
| no answer | stays closed; FerroEHR asks again after a minute, then each time twice as long, up to an hour, and at once when the Registry answers the check of the subscription or a question about another number |

When the Registry states a number that came off again before the merge is decided, for either of the
two, it goes back to the patient who waits. It never goes to the survivor, whose record it would open.

When the search of the Registry never names a merged patient, and the Registry states the number for that
patient alone, the number can stay closed until the merge is decided. Only the look-up by that number is
closed: the record opens by everything else, and the health page and the list tell of it.

A closed number answers that the store cannot say now whose it is, never that it is nobody's.
`number_unsure_since` in the list says since when, and the health page reads `DEGRADED` under
`patient_numbers` until the answer. When that is long ago, check that the Registry answers a search
by identifier. Nothing else changes: the record stays the
patient's and opens by its pseudonym, for their sign-in and for their care, the merge goes on
waiting and both records go on saying `record-in-doubt`. The `digest` is another one once a
number went, so an approval of the list as it was moves nothing.

When the patient somebody waits for is merged into a third one meanwhile, the numbers of the one
who waits stay where they were, and `approve` refuses and names the third one. Have the Registry
state the merge into that one, which then waits in its place, or have it undo the other merge.

#### A policy party in the way of a merge

The feed never writes a policy party. When one of the two `PERSON`s becomes one while their merge
waits, the merge stays on the list, and so do the numbers kept back for it. `otherwise` in the
list names that `PERSON`, or both when both are one, and `ferroehr pmir approve` refuses. A `PERSON` that was a policy party
once stays one, so the merge waits until you do one of these:

- **Have the Registry undo the merge.** It leaves the list.
- **Have the Registry state the merge into another patient**, when only the survivor's `PERSON` is
  a policy party and that other patient's is none. The merge into that patient is then made, or it
  waits in its place when one of the two has a sign-in or a representation.
- **Erase the `PERSON`** that is the policy party, when nobody needs it. The merge leaves the list.

A number the Registry takes back while the merged patient's `PERSON` is the policy party cannot come
off it. It stays closed, FerroEHR asks about it again only when the Registry states it again, and
each message about the survivor is listed with `policy-party` while the rest of it is applied. Compare
the number at the Registry first. When it is no longer theirs, take it off that `PERSON` over the
Demographic API as an administrator.

An approval given just before the `PERSON` became a policy party moves nothing: its message is
refused with `policy-party`, and the merge waits on. Close that message with
`ferroehr pmir settle <message> --decision discard`.

**Up to v6.0.0-rc23 such a merge left the list undecided** when the Registry stated it again, and
the survivor could get the number of the merged patient. This statement finds those merges, with
the Registry's `Patient.id`s. It only reads:

```sql
SELECT m.message_id, e ->> 'id' AS merged, e ->> 'replaced_by' AS survivor
  FROM party.pmir_message m, jsonb_array_elements(m.events::jsonb) e
 WHERE m.state = 'refused' AND 'policy-party' = ANY (m.left_out) AND e ->> 'kind' = 'merge'
   AND NOT EXISTS (SELECT FROM party.pmir_waiting w
                    WHERE w.pix_id = e ->> 'id' AND w.survivor_pix IS NOT NULL)
   AND NOT EXISTS (SELECT FROM party.pmir_identity i
                    WHERE i.pix_id = e ->> 'id' AND i.merged_into IS NOT NULL);
```

It does not find all of them: a message that was settled keeps nothing of what it said. It also
names merges that never waited: neither patient had a sign-in or a representation, or the `PERSON`
was a policy party already when the Registry first stated the merge. A retry
puts none of them back on the list. For each one, look which numbers the survivor's `PERSON`
carries and whose they are at the Registry, and have a wrong merge undone there.

The `pmir_waiting` gauge counts them, the alert `PatientMergeWaits` reads it, and
`pmir_refused_messages` does not count them.

A refused message with the reason `protected-person` is applied but for what `left_out` names:

| `left_out` | What was left out, and what to do |
|---|---|
| `sign-in` | A number of a domain whose `[[pix.identifier_domain]]` type is that of a sign-in. The server warns of such a domain when it starts. Give one of the two another type, then retry |
| `policy-party` | What the message says of a policy party, which the feed never writes. A `PERSON` that was a policy party once stays one, so a retry leaves the same out again. Write what is missing on the `PERSON` over the Demographic API as an administrator, or take off what the Registry took back, then close the message with `ferroehr pmir settle <message> --decision discard`. For a merge, see [a policy party in the way of a merge](#a-policy-party-in-the-way-of-a-merge) |
| `pseudonym` | A pseudonym the Registry says is another patient's, on the `PERSON` of a patient with a sign-in or a representation. It stays closed there. Take it off over the Demographic API, then retry |

#### A merge nobody confirmed

A merge of two patients without a sign-in or a representative is made at once, and no administrator
looks at it. So the survivor's `PERSON`, which holds the records of both by then, is given nobody
new: **a sign-in or a representative newly given to it is refused with `409` until an administrator
confirms the merge.** Nothing is written then, and care goes on as before. The same holds for a
`PERSON` that took over the record of a merged patient, and for each merge of a chain. An approval of a
merge that waited confirms it, and no other merge that the Registry states with it: that one stays
unconfirmed, and `unconfirmed_merges` counts it.

What is refused:

- a sign-in the `PERSON` did not have, also by a re-key or when a deleted `PERSON` is brought back;
- a representation by somebody who has none in force, one that lapsed and is renewed among them;
- a pseudonym the merge moved, written on a `PERSON` that has a sign-in or a representative.
  Written back on the merged patient's own `PERSON` it is accepted.

What goes on: a sign-in and a representation that were there, with a later end too, every other
change of the `PERSON`, and what the feed brings.

An administrator reads the id of each merge in the answer. Everybody else, the desk and the patient
among them, reads that the record waits for an administrator and that nothing was written. **At the
desk:** pass that on to the administrator of patient data, who finds the merge first on the list of
`ferroehr pmir list`, with `refused_at`. The gauge `pmir_waiting` counts it from then on, so the alert
`PatientMergeWaits` fires.

**Confirm one merge.** `ferroehr pmir approve <id> --operator <name>`, with the `id` under
`standing_merges`, prints the two patients, the records and who reaches them, and a `digest`. Look at
it, then run it again with `--yes <digest> --reason <text>`. The reason is kept with who confirmed it
and when, so name no patient in it. Nothing is moved and the Registry is not asked. When something changed since,
nothing is confirmed and the new state is printed. A merge somebody else confirmed is refused and
names them. A merge that takes in another pseudonym later has to be confirmed again, and so has one the
Registry undid and made again.

**Confirm many at once**, when you checked the merges in your own patient index, for example before
you switch a portal on:

1. `ferroehr pmir approve --applied-until <time> --operator <name>` prints how many merges applied
   until that moment nobody confirmed, and one `digest` over them. The moment is a timestamp with
   its zone, such as `2027-01-31T00:00:00Z`.
2. Compare the number with your index.
3. Run it again with `--yes <digest> --reason <text>`. It confirms all of them or, when one came or
   changed since, none. Each keeps who confirmed it, when and why, and has an access record of its
   own.

**A new issuer waits as well.** When you add the `[auth.issuer.<name>.party]` table of a portal whose
sign-ins are stored already, or refill the party binding, the sign-ins that were not in use yet are
looked at first. When one would open a record joined by a merge nobody confirmed, the sign-ins of that
issuer stay `pending` and the log names the merges. The server looks again after five minutes. A
refill stops and names them, and changes nothing. Sign-ins that were in use go on.

What this rule does not cover:

- **Care relationships.** A care team put on the survivor after the merge reads the records of both.
- **Pseudonyms without a merge.** A `PERSON` can declare two because the Registry stated both, with no
  merge here. `several_pseudonyms` lists it once it has a sign-in or a representative.
- **A dump and a load.** The dump holds the joined `PERSON` and not the merge, so nothing is asked
  after the load. Confirm the merges, or have them undone, before the dump. A restore of the database
  keeps them; one from before a confirmation asks for it again. What the journal replays after a
  restore is not asked about: a sign-in or a representation can come back as the journal says it
  stood, and `standing_merges` lists its merge without `approved_by`.

## `[record.change_feed]`

The commit-event outbox and its cursor feed. Off until a reader is granted:
a reader is the `reader` element of a `read_change_feed` grant in the CDR, not
a key ([Operational policy](../operational-policy.md#what-the-grants-decide)).
The envelopes are PHI-free by design. The feed, its routes and its scope are on
[Change events (outbox feed)](../beyond-core/outbox-feed.md).

| Key | Type | Default | Description |
|---|---|---|---|
| `retention` | duration | `"7d"` | How long an acknowledged row is kept after its commit; at least a second. |
| `prune_interval` | duration | `"1h"` | How often the retention prune runs; never `"0s"`. |

## `[terminology]`

The one FHIR terminology server the CDR asks; the table's presence turns it
on.

| Key | Type | Default | Description |
|---|---|---|---|
| `endpoint` | [endpoint table](#the-endpoint-table) | required | The server: `url`, its FHIR R4B base URL (for FerroTERM `http://ferroterm:8080/r4b`; a `[terminology]` table without it is a boot error), `timeout` for one call, the `retry` of a call that got no answer or a `5xx`, the TLS and the credential. |
| `on_error` | enum{accept,refuse} | `accept` | What an unresolvable binding does to a commit: `accept` accepts it (fail-open), `refuse` rejects it. |

Every key is a scalar, so the whole section is reachable through the
environment: `FERROEHR__TERMINOLOGY__ENDPOINT__URL`,
`FERROEHR__TERMINOLOGY__ON_ERROR`,
`FERROEHR__TERMINOLOGY__ENDPOINT__TIMEOUT`.

```toml
[terminology]
on_error = "accept"

[terminology.endpoint]
url = "http://ferroterm:8080/r4b"
```

The server answers every terminology the bundled openEHR terminology does not
carry: AQL `TERMINOLOGY(…)` resolution, the ADL 2 binding check and the
composition-commit binding checks below. A response
that is not a valid FHIR R4B `Parameters` or `ValueSet` resource (for example an
`$expand` result missing the required `ValueSet.status` or
`expansion.timestamp`) is treated as an upstream fault rather than partially
read, so it takes the same path as an unreachable server and `on_error`
decides what the commit does.

> [!NOTE]
> The terminology server needs the `fhir` build feature, which is on in the
> published binary and container images. A binary built with
> `--no-default-features` refuses at startup if `[terminology]` is configured;
> the in-process openEHR terminology bundle remains available.

### The endpoint table

Every outbound HTTP integration, `[terminology.endpoint]`, `[pixm.endpoint]` and
`[audit.fhir_feed.endpoint]`, is the
FerroHEALTH family's one endpoint
table, so an operator writes the same keys for each integration of each
product. Each integration's client is built from it by `ferrohealth-smart`'s
outbound client, the one every product of the family uses.

| Key | Type | Default | Description |
|---|---|---|---|
| `url` | URL | required | The service's base URL. Credentials embedded in it are masked in every rendering, and a credential here beside one in `credentials` is a boot error: the service would receive two authorizations. |
| `timeout` | duration | `"10s"` | How long one whole call may take; never zero. |
| `connect_timeout` | duration | unset | How long opening the connection may take; unset, only `timeout` bounds it. |
| `retry` | table | three attempts, a fifth of a second doubling to five seconds | How a call that got no answer, or a `5xx`, is tried again: `max_attempts` (`3`) counts the first try, so `1` never retries; the wait starts at `initial_backoff` and doubles up to `max_backoff` (`"5s"`). A refusal the service answered on purpose is never retried. |
| `tls` | table | platform roots | The family's outbound TLS table: `trust_roots_file`, a PEM bundle trusted beside the platform's roots for a service behind a private PKI whose chains are checked for revocation; `trust_roots_without_revocation_file`, the same for a private PKI that publishes no revocation service; `client_identity_file` (or `client_identity` inline), one PEM holding the client certificate chain and its key for mutual TLS; and `min_version` (`"1.3"`, or `"1.2"`). [How an outbound TLS table verifies a peer](#how-an-outbound-tls-table-verifies-a-peer) says how each is verified. |
| `credentials` | table | none | What every call carries: HTTP Basic (`user` with `password` or `password_file`) or the OAuth2 client-credentials grant `[...credentials.oauth]`, never both. |

The grant's access token is cached and re-requested shortly before it
expires, and a call the service answers with `401` is sent once more under a
new token. Its keys:

| Key | Type | Default | Description |
|---|---|---|---|
| `token_endpoint` | URL | one of `token_endpoint` and `issuer` | The OAuth2 token endpoint. Credentials embedded in it are masked in every rendering. |
| `issuer` | string | one of `token_endpoint` and `issuer` | The issuer whose metadata names the token endpoint (RFC 8414). |
| `client_id` | string | required | The registered client identifier. Empty is a boot error. |
| `client_secret` / `client_secret_file` | secret / path | one is required | The client secret, inline or read from a mounted file. |
| `client_auth` | enum{client_secret_basic,client_secret_post,private_key_jwt,tls_client_auth,self_signed_tls_client_auth} | `client_secret_basic` | How the client authenticates at the token endpoint. |
| `scope` | string | unset | The `scope` request parameter. |
| `audience` | string | unset | The `audience` request parameter some authorization servers read. |
| `resource` | URL | unset | The RFC 8707 `resource` request parameter. |
| `private_key_file` | path | unset | The PEM private key that signs the client assertion under `private_key_jwt` (RFC 7523). |
| `kid` | string | the RFC 7638 thumbprint | The `kid` the client assertion names. |
| `assertion_alg` | string | by key type | The algorithm the client assertion is signed with. |
| `security_profile` | enum{oauth2,fapi2} | `oauth2` | The security profile the grant is held to. Under `oauth2` a `private_key_jwt` client assertion names the token endpoint as `aud` under `typ` `JWT` (SMART App Launch 2.2.0, Client Authentication: Asymmetric); under `fapi2` it names the issuer under `typ` `client-authentication+jwt` (FAPI 2.0 Security Profile §5.3.3.1), which needs `issuer` set. |
| `tls` | table | platform roots | The token endpoint's own TLS table, with the keys above and the same [verification by root](#how-an-outbound-tls-table-verifies-a-peer). |
| `refresh_margin` | duration | `"30s"` | How long before the token expires a new one is fetched. |
| `timeout` | duration | `"10s"` | How long one call to the authorization server may take. |

```toml
[terminology.endpoint.credentials.oauth]
token_endpoint = "https://idp.example.org/realms/ts/protocol/openid-connect/token"
client_id = "ferroehr-cdr"
client_secret_file = "/run/secrets/ts-client"
scope = "system/*.read system/Patient.rs"
```

### How an outbound TLS table verifies a peer

Every outbound `tls` table verifies the peer's certificate chain by the root
the chain ends at. The tables are `[auth.tls]`, `[telemetry.otlp.tls]`,
`[audit.syslog.tls]`, each `[<integration>.endpoint.tls]` with its token
endpoint's `[<integration>.endpoint.credentials.oauth.tls]`, and the viewer's
`[cdr.tls]`, `[oidc.tls]` and `[launch.tls]`.

| The chain ends at | Verified by | Revocation |
|---|---|---|
| a root of `trust_roots_file` | webpki, on every operating system, ML-DSA certificates (RFC 9881) included | Required. A connection opens only once a check of the chain's CRL or OCSP sources cleared it. The check runs at start and every 4 minutes, and it fails closed when no source answers. |
| a root of `trust_roots_without_revocation_file` | webpki, the same way | None, for a private PKI that publishes no CRL and no OCSP responder. The start names these roots in the banner and in a `WARN` line, and each connection logs them. |
| any other root | the platform's verifier, over the platform's roots | The platform's own policy. |

A CA named in `trust_roots_file` that publishes no revocation service refuses
every connection: name it in `trust_roots_without_revocation_file`. A file
that cannot be read, holds no certificate, or does not parse refuses the
start.

### Archetype value-set bindings at commit

With `[terminology]` enabled, committing a COMPOSITION also resolves
the archetype **constraint bindings** its template declares: where a template
binds an `ac` code to an external terminology query, the coded value in the
composition must be a member of the value set that query returns.

- The code is in the value set → the commit proceeds.
- The code is **not** in the value set → `422` naming the path, the code, and
  the bound query. That is a real constraint violation, not a service failure,
  so `on_error` does not change it.
- The value set could **not be resolved** (server down, error response, unknown
  value set) → `on_error` decides: `accept` (the default) accepts the
  commit and logs a warning; `refuse` rejects it with `422`.

With `[terminology]` disabled (the default) no binding is resolved
and no request is made, so commit behaviour is exactly as if this section did
not exist.

> [!NOTE]
> The composition's `terminology_id` is sent verbatim as the FHIR `system`
> parameter, and no openEHR specification defines a mapping between
> `terminology_id` values (`SNOMED-CT`) and FHIR system URIs
> (`http://snomed.info/sct`). If your archetypes and your terminology server
> disagree, align them in the terminology-server configuration; the CDR does
> not rewrite the value.

## `[record.multimedia]`

`DV_MULTIMEDIA` externalization to a blob store. Off by default: blobs stay
inline, byte-identical, and no blob store is built or contacted. The table
keeps `enabled` where other optional features use the table's presence,
because the backend applies while it is off: the blobs already offloaded are
read back from it.

| Key | Type | Default | Description |
|---|---|---|---|
| `enabled` | bool | `false` | Externalize large multimedia data. |
| `threshold` | size | `"256KiB"` | Decoded size strictly above which data is offloaded; at or below it stays inline. |
| `backend` | `"s3"`, `"azblob"` or `"gcs"` | `"s3"` | The storage service: an S3-compatible store, Azure Blob Storage or Google Cloud Storage. Its settings are the table of the same name below. |
| `max_concurrent_requests` | integer | `64` | The most requests to the blob store in flight at once, across every request the server serves. |
| `request_timeout` | duration | `"30s"` | How long one request to the blob store, or one chunk of its body, may take. A request that fails with a temporary error is retried twice. |
| `part_size` | size | `"8MiB"` | A blob larger than this is uploaded as a multipart upload in parts of this size, and read in ranged chunks of it. |
| `part_concurrency` | integer | `2` | How many parts of one blob move at once. Each part in flight is held in memory, so a commit of a large blob holds up to this many times `part_size` beside the blob: raise it for upload throughput, lower it for memory. |
| `orphan_grace` | duration | `"1h"` | How old a blob no version references must be before `ferroehr db sweep-blobs` deletes it. Keep it well above your longest commit. With offload enabled, `"0s"` is refused at start. |

### `[record.multimedia.s3]`

| Key | Type | Default | Description |
|---|---|---|---|
| `url` | secret URL | unset ⇒ the AWS endpoint of `region` | S3-compatible endpoint (MinIO, SeaweedFS, AWS). Must be an absolute `http`/`https` URL when set; an `http://` URL is plain HTTP, development only, which `production` names as the `plaintext_object_store` gap. Credentials embedded in it are redacted from every rendering and never sent. |
| `bucket` | string | `openehr-multimedia` | Target bucket for content-addressed blobs. |
| `region` | string | `us-east-1` | AWS region; S3 requires one even for non-AWS endpoints. |
| `access_key_id` | string | unset | S3 access key id. Unset, with no secret key either, sends the requests unsigned. |
| `secret_access_key` / `secret_access_key_file` | secret / path | unset | S3 secret access key. At most one of the pair. |

The server takes S3 credentials from this table only. It reads no `AWS_*`
environment variable, no profile file and no instance metadata.

### `[record.multimedia.azblob]`

| Key | Type | Default | Description |
|---|---|---|---|
| `url` | secret URL | unset ⇒ `https://<account_name>.blob.core.windows.net` | The blob service endpoint. Azurite takes its path-style form, `http://azurite:10000/<account_name>`. The same URL rules as the S3 `url` apply. |
| `container` | string | `openehr-multimedia` | Target container for content-addressed blobs. |
| `account_name` | string | unset | The storage account. Required with `account_key`, and names the endpoint when `url` is unset. |
| `account_key` / `account_key_file` | secret / path | unset | The storage account key, base64 as the Azure portal shows it. Requests are signed with it (Shared Key). At most one of the pair. |
| `sas_token` / `sas_token_file` | secret / path | unset | A shared access signature for the container, with read, write, delete and list permissions. At most one of the pair. |

Set at most one of `account_key` and `sas_token`; with neither, the requests
go unsigned, which only a container open to anonymous access answers. The
server reads no `AZURE_*` environment variable, no managed identity and no
workload identity.

### `[record.multimedia.gcs]`

| Key | Type | Default | Description |
|---|---|---|---|
| `url` | secret URL | unset ⇒ `https://storage.googleapis.com` | The JSON API endpoint, for an emulator such as fake-gcs-server. The same URL rules as the S3 `url` apply. |
| `bucket` | string | `openehr-multimedia` | Target bucket for content-addressed blobs. |
| `credential` / `credential_file` | secret / path | unset | The service account key: the JSON key file Google Cloud issues, given whole. `credential_file` takes the path of the downloaded file. At most one of the pair. A value that is not a credential file (a JSON object naming its `type`) is a boot error. |

With no `credential`, the requests go unsigned, the mode an emulator accepts.
The server reads no `GOOGLE_APPLICATION_CREDENTIALS` variable, no well-known
credentials file and no metadata server.

Every backend writes the same record form, `s3://<bucket>/<sha256>` with the
bucket or container name, so a record names its blob the same way whichever
service holds it.

An enabled integration whose `url` is set but blank, not an absolute URL,
or carries a scheme other than `http`/`https` is a **boot error**. That case is
easy to reach by accident (an unset Compose variable expanding to nothing, or
an empty Helm value), so it is refused at boot, where an operator can still
act on it.

> [!WARNING]
> Offloaded blobs are PHI. The bucket must be private and encrypted, and reached
> over HTTPS. Multimedia externalization also needs the `multimedia` build
> feature (on in the published binary and container images); a slim build
> refuses at startup rather than silently keeping blobs inline.

# Change events (outbox feed)

When something is committed to the CDR, downstream systems often need to know:
an analytics pipeline, a care-coordination service, a cache invalidator.
FerroEHR records a small event for every commit in a transactional outbox and
serves those events to the readers you name over a cursor feed. The events
carry identifiers and metadata, never the record content.

FerroEHR publishes to no message broker. FerroBRIDGE, the family's export and
import server, delivers the events to an AMQP broker such as RabbitMQ: its `[events]` lane reads this feed and publishes each event with its own
exchange, routing keys and queues, and moves its cursor only after the broker
confirmed the event
([FerroBRIDGE issue 1367](https://github.com/FerroHEALTH/FerroBRIDGE/issues/1367)).

<!-- toc -->

## Delivery guarantees

- **No commit without its event.** Every commit writes its event row into the
  outbox in the *same database transaction* as the change itself. A rolled-back
  commit writes none.
- **Ordered, and never a silent gap.** Each row gets a sequence number, `seq`. The feed
  serves the rows after a reader's cursor in `seq` order. A commit that drew a
  lower `seq` and has not ended yet holds a read back until it ends, so a reader
  never acknowledges past a row that becomes visible later. A reader the
  prune took events from is answered `410`.
- **At least once.** The cursor moves only when the reader acknowledges. A
  reader that reads, delivers and stops before acknowledging reads the same
  rows again, and a [lifted mark](#when-a-mark-is-lifted) brings back commits
  a reader may know. A second event has the same `contribution_id`: take from
  it what you do not hold yet.
- **PHI-free envelopes.** An event carries ids, version numbers and metadata.
  To read the clinical content, a consumer calls the authenticated REST API.
- **Commits never wait on a reader.** A reader that is down loses nothing inside
  the retention window. The prune deletes a row only once it is older than the
  window *and* at or below every active reader's cursor.

```mermaid
flowchart LR
    commit["commit<br/>(composition / status / folder / party)"]
    tx[("same DB transaction")]
    node["clinical data"]
    outbox["event_outbox row"]
    feed["GET /admin/outbox/{reader}"]
    bridge["FerroBRIDGE<br/>(reader)"]
    broker["AMQP broker"]

    commit --> tx
    tx --> node
    tx --> outbox
    outbox -.->|"rows after the cursor, in seq order"| feed
    feed --> bridge
    bridge -->|"publish, await confirm"| broker
    bridge -.->|"POST …/ack"| feed
```

## Naming the readers

The feed is off until a reader is granted. A reader is policy, held in the
CDR: the `reader` element of a `read_change_feed` grant in force on the
`AGENT` of the client that reads it, a name matching
`^[a-z][a-z0-9-]{0,62}$`. An administrator writes the grant through the
Demographic API, and it takes effect on the next request with no restart
([Operational policy](../operational-policy.md#what-the-grants-decide)).
`[authz.grants] allowed` must admit `read_change_feed`.

While a reader is granted, every commit writes its outbox row. With none ever
granted, no commit does. After the last grant ends, commits go on writing rows
until the prune has removed one the reader had not read, so a reader granted
again misses nothing without being told
([Granting a reader again](#granting-a-reader-again)). The server registers each granted reader and marks every reader
no grant names any more inactive at boot and before every prune, and on a feed
call when the granted readers changed since that replica last did so, or when
the call finds its reader inactive. An inactive reader keeps its cursor and holds the prune back no longer. A
reader registered for the first time starts with the oldest event the outbox
holds.

The retention is configuration, under `[record.change_feed]`:

| Key | Environment variable | Default | Meaning |
|---|---|---|---|
| `retention` | `FERROEHR__RECORD__CHANGE_FEED__RETENTION` | `"42d"` | how long an acknowledged row is kept after its commit |
| `prune_interval` | `FERROEHR__RECORD__CHANGE_FEED__PRUNE_INTERVAL` | `"1h"` | how often the prune runs |

Set `retention` to at least the backup horizon of every reader that keeps its
own feed position, so a reader restored from its oldest backup can still read
again what it acknowledged since. The default covers a 35-day horizon with a
week to spare for the reader's lag and for the restore itself.

On Kubernetes the chart renders its `config` tree into the server's
configuration file, so the same keys are `config.record.change_feed.*`.

## Reading the feed

```text
GET  {rest_root}/extensions/v1/admin/outbox/{reader}?limit=100&domain=clinical
GET  {rest_root}/extensions/v1/admin/outbox/{reader}?after=40&limit=100&domain=clinical
POST {rest_root}/extensions/v1/admin/outbox/{reader}/ack?domain=clinical
```

Both routes need the scope `__ferroehr.outbox`, and the product scope does not
reach them. With `[authz.rbac]` on, the caller also needs the admin role, as on
every `/admin` route. Every read that serves at least one event is one access
record. A read that serves no event writes none: it discloses no personal
electronic health data, and Regulation (EU) 2025/327 Annex II 3.2 asks for a
record of each access to such data. The server still checks the caller's scope
and grant on that read, and its request log still holds the request.

A read answers `200` with the events after the reader's cursor, at most
`limit` (1 to 1000, default 100), and an empty list when there are none. A read
moves no cursor:

```json
{
  "reader": "ferrobridge",
  "events": [
    {
      "seq": 42,
      "contribution_id": "0196f1f4-8c3a-7d2e-9b1a-3c5d7e9f1a2b",
      "ehr_id": "7d44b88c-4199-4bad-97dc-d78268e01398",
      "committed_at": "2026-11-02T09:15:00.123456Z",
      "versions": [
        {
          "vo_id": "0196f1f4-8c3b-7a10-8f2e-4d6c8b0a2e4f",
          "kind": "COMPOSITION",
          "sys_version": 3,
          "version_tree_id": "3",
          "change_type": "251",
          "template_id": "vital_signs.v1"
        }
      ]
    }
  ]
}
```

The acknowledgement takes `{"last_seq": 42}` and answers `204` once the cursor
is there. Acknowledging the current cursor again is a `204` too. A `last_seq`
below the cursor, or above the highest row, answers `409` and moves nothing. A
reader no grant in force names answers `404` on both routes, and a caller
whose own `read_change_feed` grant does not name the reader `403`.

### Reading again from a position

A reader that keeps its own position, and restores it from a backup taken
before its last acknowledgements, reads again with `after=<seq>`: the events
after that `seq`, judged and paged as any read, whether the position lies
below the cursor or not. The read moves no cursor, and acknowledging stays the
only way to move it, so after a replay the reader acknowledges no lower than
the cursor.

A position that is not a non-negative integer answers `400`.

### When events are gone

When the prune has removed a row after the position a read starts from, the
read answers `410` and serves no event. That holds for `after` and for the
cursor. The detail names the highest pruned `seq` and the oldest `seq` the
outbox still holds; a `Prefer: return=representation` request gets them as the
members `pruned_through` and `oldest_seq` (`null` when the outbox is empty).

The reader may then have missed any commit between its position and now. It
goes on in this order:

1. Read from the record itself what was committed since the last event it
   handled, up to now, with an AQL query over that window. An EHR under a
   restriction or a research objection is not in the answer, and neither is a
   document under a restriction of its own. The feed no longer
   says which EHRs or parties were erased in it, so check the ones you hold.
2. Go on from `pruned_through`. Acknowledge it when your cursor lies below it:
   until then every read from the cursor answers `410`. A reader restored from a
   backup can have its cursor above it already. It has nothing to acknowledge, and
   reads with `after=<pruned_through>` until it is past its cursor.
3. Read the feed as before. It serves some commits the first step already
   found, by the same `contribution_id`.

What a restriction or an objection kept out of the first step comes
[when it is lifted](#when-a-mark-is-lifted).

A new reader does the same: it reads the record once, then the feed from the
oldest event the outbox holds. Acknowledge only a `seq` you have read up to. An
event acknowledged unread is not served again.

A directive or an access policy can also keep data out of that query. When it
ends, the feed serves the new `EHR_ACCESS` version of the EHR, and the reader reads
that EHR again. After a change of the access policy, or of its own roles and
grants, it does the first step again over the whole record.

### When a mark is lifted

While a restriction or a research objection stands, a read of the record shows
nothing it hides, and the feed says nothing of it. The server does not know which
readers read the record in that time. So when the last mark is lifted, the feed
serves what it hid again, to every reader:

- **The mark of an EHR:** every commit of that EHR, those from before the mark
  included. A document that is still under a restriction of its own is left out.
- **The restriction of one document:** every commit that wrote or attested the
  document, once the EHR carries no mark either.

A reader that had these commits already gets them a second time, with a new `seq`,
the same `contribution_id` and the same `committed_at`. Do not skip an event because you
know its `contribution_id`: look at its `versions`, and take each version you do not
hold. You may have been refused one while the mark stood.

Nothing is told before the lift stands. The events of a whole EHR are written
before the mark goes, 500 commits at a time, so commits and other readers do not
wait for a large record. The lift answers when they are all written. If it fails or
is cut off before that, as a `503` of the request timeout says, the mark stands and
the feed still says nothing. Lift it again: it goes on with the commits that are not
in the feed yet. The events of one document are written with its lift, so both
stand or neither does.

### Granting a reader again

A reader granted again resumes at its cursor. Commits wrote their rows while it
was not granted, so within the `retention` it missed nothing. Once the prune has
removed a row it had not read, its first read answers `410`, and commits may
have written no event since; both are covered by the steps above.

### The two outboxes

The clinical and the party domain each keep their own outbox, with their own
`seq` and their own cursor per reader. `domain=clinical` (the default) reads
EHR, composition, folder and contribution commits; `domain=party` reads the
demographic commits, whose `ehr_id` is `null`. A reader that never reads one of
the two holds that outbox's prune back, so read both.

## The event envelope

| Field | Meaning |
|---|---|
| `seq` | the row's place in its outbox |
| `contribution_id` | the contribution the commit made |
| `ehr_id` | the EHR; `null` for a demographic contribution |
| `committed_at` | the commit instant |
| `versions[]` | one entry per changed versioned object |

Each `versions[]` entry carries:

| Field | Meaning |
|---|---|
| `vo_id` | the versioned object's identifier |
| `kind` | the full RM type name: `COMPOSITION`, `EHR_STATUS`, `EHR_ACCESS`, `FOLDER`, or one of the demographic kinds (`PERSON`, `ORGANISATION`, `GROUP`, `AGENT`, `ROLE`, `PARTY_RELATIONSHIP`) |
| `sys_version` | the version ordinal |
| `version_tree_id` | the version-tree id, so a branch version is distinguishable from a trunk one |
| `change_type` | the numeric openEHR audit change-type code: `249` creation, `250` amendment, `251` modification, `523` deleted, `666` attestation, and the other members of that code group |
| `template_id` | the composition's operational template, or `null` |

An **erasure tombstone** tells each reader that an EHR or a party was
physically deleted, so it deletes what it derived (GDPR Art. 19). It carries
`"event": "erase"`, the erased `ehr_id` (or, for a party, `"ehr_id": null` and
the party's `vo_id`), and a `versions` list of entries whose `change_type` is
`erase`, with no `contribution_id` and no `committed_at`. One in the clinical feed with
`"ehr_id": null` and a `vo_id` is of that one document: its EHR stands. Read the document again
after you deleted what you derived, since a later version of it can stand there.

### What the feed leaves out

A read leaves out the events of an EHR that carries a restriction (GDPR
Art. 18) or an unoverridden research objection (Art. 21(6)) at the moment it is
read. The rows are stored, and no reader is told of them.

The feed then serves only the events its reader may read, judged as any
read of that EHR's data is judged: the reader's kind, its party binding, roles,
capabilities and acts-for groups, and the purpose of use it declares in the
`[audit] purpose_header`. A directive that binds the reader and denies the
data withholds the event, with its data scope, validity and exceptions; so
does an access policy the reader does not meet, such as `purpose_required`
with no permitted purpose declared, and `[authz.rbac] ehr_access_default =
"restricted"` for an EHR with no settings. When the decision depends on the
data, an event is served only if every object its contribution wrote is
admitted. An erasure tombstone is served to every reader whatever the erased
EHR's settings were, since the controller tells each recipient of an erasure
(GDPR Art. 19).

**An event left out arrives later.** When a mark is lifted, the feed serves
[what it hid](#when-a-mark-is-lifted) to every reader. The server also remembers for
each reader what it was not served. Once the directive or the policy no longer
denies the data, the event is in the feed for that reader, also when its cursor
has passed the first row. The feed says nothing of it before. A consumer handles
it as any other event, with three things to know:

- It has a new, higher `seq`, and `committed_at` is still the time of the commit.
- It can arrive after the event of a later version of the same object. Compare
  `sys_version` with what you hold, and do not take the last event for the newest
  version.
- A read judges up to 100 withheld events again, so a reader with more of them
  receives them over several reads.

What is withheld from a reader is kept until it is served or its EHR is erased,
beyond the `retention` of the outbox.

A page is never
cut short by what it leaves out: the read goes on past those rows until it
holds the page or reaches the tail.

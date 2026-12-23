# Tags

The **Tags** tab at `/patients/{ehr_id}/tags` lists every item tag of the
record: its key, its value and the object it is on, a composition by its name
or the EHR status, with the version number when the tag is on one version
rather than on the versioned object. The tag's path inside the object is an
optional column under **View**. Filter the list by key or value and by
**Tagged object**; the filtering runs in your browser. A tag names its object
by uid alone (RM 1.2.0, `ITEM_TAG.target`), so the page reads the EHR's
references and the names of the record's compositions with one AQL query, and
when either read fails the list shows that failure instead of a guess.

**Set a tag** opens a dialog: choose the composition or the EHR status, then
a key of letters, digits, dot and hyphen and an optional value. The tag goes
on the versioned object, so it stays across versions, and it commits no
version. Setting a key the object already carries without a path replaces
that tag. When someone else tags the same object at the same moment, both tags
stay. Each row's **Remove tag** removes every tag under its key from its
object after you confirm. The reads and writes are ITS-REST 1.1.0's item tag
resources: `GET /ehr/{ehr_id}/tags`, and `GET`, `PUT` and `DELETE` on
`/ehr/{ehr_id}/composition/{uid_based_id}/tags` and
`/ehr/{ehr_id}/ehr_status/{uid_based_id}/tags`. A refusal shows the CDR's
status.

![A record's Tags tab: each tag's key and value, what it is on and the object, with the filter by key or value and by tagged object](../img/record-tags.png)

[The same page in the dark theme](../img/record-tags-dark.png)

![The confirmation before a tag is removed](../img/record-tags-remove.png)

[The same dialog in the dark theme](../img/record-tags-remove-dark.png)

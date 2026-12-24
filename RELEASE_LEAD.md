# 6.0.0-rc15

6.0.0-rc15 replaces 6.0.0-rc14. New since then:

- **Templates and archetypes in the viewer.** You see them all with what uses them, open one as a tree with its paths and constraints, and download its source (#7885, #7889, #7897, #7898).
- **Upload a template or an archetype.** You choose a file, see what is in it, and send it to the CDR. A refusal is shown in the CDR's own words (#7893, #7899).
- **The state of the server.** The Server pages show the open production safeguards, the health of each component, the interfaces, the metrics and what the repository holds, and check the storage (#7900, #7906, #7910, #7911, #7912, #7913, #7915).
- **The access log of all records.** Every access in a range of days, with who, the patient, the ground and the outcome, and the emergency and refused ones counted (#7868).
- **Several changes in one go.** You stage new compositions, new versions and a change of the status, and commit them together (#7845).
- **Care relationships can be changed and ended.** An end takes effect at once (#8028).
- **A refused record opens on a reason.** Where you have no care relationship with a patient, you state a purpose and a reason, in an emergency too. In 6.0.0-rc14 the form for it never appeared (#8082).

What you have to change:

- Coming from 5.7.0: the viewer no longer ends TLS itself; put a proxy in front of it. Remove `server.tls` and `[telemetry]` from its configuration file, or it does not start (#8108).

Fixed since then:

- A refusal no longer tells a record its person restricted from an ordinary one (#8052).
- A directory names only what its reader may read, and an update never removes a reference the writer may not see (#8087).
- The party form finds an organisation or a person by a search, where it offered the 100 newest only (#8035).
- The stacks run FerroTERM 0.7.10, so the viewer writes a unit as a person reads it, "mm Hg" for "mm[Hg]" (#8098).
- The cohort page takes a decimal comma (#8061), and a date or time typed wrongly is refused at its field (#8056).
- The Helm chart of a release candidate is published again (#8094).

Known gaps:

- The stacks run the same FerroPIX and FerroSMART as with 6.0.0-rc14; their newer releases follow.
- On a stack whose terminology server does not hold HL7's value sets, the viewer has no care role to choose, so nobody can add a care relationship there. The public sandbox is one (#8110).
- When a read of the CDR fails, the viewer's log names the path of the page, which can hold a record's EHR id (#8109).
- An AQL path below `commit_audit/committer`, such as `commit_audit/committer/name`, answers with the whole committer instead of the part it names (#7879).
- If your database checks passwords against LDAP over TLS, leave the LDAP option `TLS_REQCERT` at its default, `demand`. With `allow`, a certificate made for it can keep a login busy for up to a minute (CVE-2026-120664). The images and the chart do not use LDAP.

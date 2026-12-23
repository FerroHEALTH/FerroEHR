# 6.0.0-rc16

6.0.0-rc16 replaces 6.0.0-rc15. First of all it repairs pages of the viewer that worked against no CDR:

- **The archetypes, a record's legal marks and a record's access log work.** The viewer asked for them at an address the CDR does not serve and showed a refusal. That held for the list of archetypes, the upload and download of one, the restriction, objection, delay and retention marks of a record, and who accessed it. Deleting a template, deleting a version of a stored query and downloading an ADL 1.4 template as ADL 2 failed in the same way and work too (#8140).

New since 6.0.0-rc15:

- **The access policy in the viewer.** You see the policy in force and its versions, and change it with every change shown before you save (#7922, #7923, #7924). [#8121]
- **One audit record.** You open a record of the audit trail: the event, who took part, the patient and what it names, with identifiers masked (#7877). [#8131]
- **A value set's codes.** You see the codes of a value set and check whether it holds one (#7904). [#8132]
- **How audit delivery is doing.** For each feed the CDR answers its destination, the last delivery, what waits and why the last attempt failed, and offers every parked record again in one act (#7882). [#8130]
- **More terminology reads.** The terminology extension searches concepts, answers one with its parents and children, and lists the value sets (#7901). [#8122]
- **AQL reads the committer of a version** by name and by the party it refers to (#7879). [#8127]

What you have to change:

- If you run the FerroSMART overlays: run `bash docker/ferrosmart/secrets.sh` again before you start them. FerroSMART 0.22.0 draws its pages in a console of its own and does not start without the `[ferrosmart.interaction]` table, which a configuration file of your own needs too. It changes its database at the first start, so make a backup first (#8099).
- If you copied the ZITADEL overlay: move the ZITADEL server and its login to v4.23.2 together. The release closes two account takeovers in the login (#8099).
- If people sign in to the viewer through OpenID: an administrator can upload and delete templates and archetypes only when the viewer's client and `oidc.scopes` ask for `user/template-*.cruds` and the CDR's product scope, `[auth] product_scope` (#8143).
- Coming from 5.7.0: the viewer no longer ends TLS itself; put a proxy in front of it. Remove `server.tls` and `[telemetry]` from its configuration file, or it does not start (#8108).

Fixed since then:

- Every read of a record under a restriction of processing (GDPR Art. 18) is refused; some reads, such as the EHR itself, its contributions and its tags, still answered (#8046).
- An AQL path the CDR does not answer below a version's committer, id, system or contribution is refused, where it answered the part above it (#7879). [#8127]
- In the composition form a field's name and kind wrap as one text, and an interval asks its lower bound first (#8062). [#8113]

Known gaps:

- On a stack whose terminology server does not hold HL7's value sets, the viewer has no care role to choose, so nobody can add a care relationship there. The public sandbox is one (#8110). [GAP 8115]
- When a read of the CDR fails, the viewer's log names the path of the page, which can hold a record's EHR id (#8109). [GAP 8109]
- If your database checks passwords against LDAP over TLS, leave the LDAP option `TLS_REQCERT` at its default, `demand`. With `allow`, a certificate made for it can keep a login busy for up to a minute (CVE-2026-120664). The images and the chart do not use LDAP.

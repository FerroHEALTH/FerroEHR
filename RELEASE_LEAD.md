# 6.0.0-rc14

6.0.0-rc14 replaces 6.0.0-rc12. 6.0.0-rc13 was tagged and never published. New since 6.0.0-rc12:

- **Tables hold real data.** A long name wraps, the first column and the header row stay in view, and a wide table scrolls on its own, so no page runs past its screen or over the sidebar (#7996).
- **The demo login is on the sign-in page.** A public demo can show its user name and password there, each with a copy button (`[sign_in.demo_account]`, #7993).
- **A name is shown once.** The Parties list no longer repeats a person's name, and a masked id shows its namespace beneath it (#8001, #8000).

Fixed since then:

- The viewer drew a record it could not read, and a list it had cut off, as if nothing more were recorded; it now says that a record was refused or that a list holds more (#8041).
- "Edit as a new version" in the viewer deleted durations, ordinals and scales and dropped details such as the "<" of "<5" when it saved a composition; it now keeps them (#8022).
- A FLAT or STRUCTURED commit stored each link, term mapping and other reference range twice; it now stores each once (#8024).
- A FLAT or STRUCTURED read named some entries twice and left out the null flavour of an interval; it now names each node once (#8042).
- The tag list and the contribution list of a record, and a cohort query, follow the access decision, as every other read does (#8068).
- Two people who tagged one object at the same time could lose a tag; both are now kept (#8027).
- The composition form takes and shows a decimal comma where the language writes one (#8054).

Known gaps:

- If your database checks passwords against LDAP over TLS, leave the LDAP option `TLS_REQCERT` at its default, `demand`. With `allow`, a certificate made for it can keep a login busy for up to a minute (CVE-2026-120664). The images and the chart do not use LDAP.
- The viewer does not yet offer to open a refused record on a purpose and a reason, also not in an emergency. The form is in this candidate, but the viewer does not ask the CDR why it refused, so the form never appears (#8082). The CDR itself takes the purpose and the reason, and its access log keeps both. The next candidate corrects this.

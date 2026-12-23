# 6.0.0-rc13

6.0.0-rc13 replaces 6.0.0-rc12. New since then:

- **Tables hold real data.** A long name wraps, the first column and the header row stay in view, and a wide table scrolls on its own, so no page runs past its screen or over the sidebar (#7996).
- **The demo login is on the sign-in page.** A public demo can show its user name and password there, each with a copy button (`[sign_in.demo_account]`, #7993).
- **A name is shown once.** The Parties list no longer repeats a person's name, and a masked id shows its namespace beneath it (#8001, #8000).

Fixed since then:

- The viewer drew a record it could not read, and a list it had cut off, as if nothing more were recorded; it now says that a record was refused or that a list holds more (#8041).
- "Edit as a new version" in the viewer deleted durations, ordinals and scales and dropped details such as the "<" of "<5" when it saved a composition; it now keeps them (#8022).
- A FLAT or STRUCTURED commit stored each link, term mapping and other reference range twice; it now stores each once (#8024).
- A FLAT or STRUCTURED read named some entries twice and left out the null flavour of an interval; it now names each node once (#8042).

Known gaps:

- The viewer cannot yet open a record the CDR refuses on a stated purpose and reason, also not in an emergency (#8025). The CDR itself is unchanged.
- The composition form does not take a decimal comma yet; write 37.5 with a point (#8054).
- A list with more than 200 entries of which none is active says "Only the newest 0 are shown" (#8025).

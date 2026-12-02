- `openehr-query`: the `federation` feature reads the Federation Tier with AQL
  1.1.0 directive, whose node list is optional (§8.1): `FROM ENDPOINT p
  CONTAINS …` parses with `Directive::ids` set to `None` and prints back
  without brackets, a list-less `ORGANISATION o` parses for the gateway to
  refuse, and an empty list `[ ]` stays a syntax error. `Directive::ids` is
  now `Option<Vec<String>>`.

- `openehr-query` 0.6.1 changed `federation::Directive::ids` from
  `Vec<String>` to `Option<Vec<String>>` (#6990), a break published as a
  patch release. A dependant that enables the `federation` feature and
  requires `^0.6` receives it on `cargo update`: read the absent list of a
  list-less `FROM ENDPOINT p` directive as `None`, and a present list as
  `Some`.

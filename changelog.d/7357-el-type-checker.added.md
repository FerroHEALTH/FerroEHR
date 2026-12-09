- `openehr-lang` type-checks Expression Language expressions:
  `v1_1::el::ast::parse_expression` builds the crate's own expression tree,
  and `v1_1::el::check::check` returns its `ElType` or a located
  `ElTypeError` over a `TypeEnv` the caller implements for its data context
  and model, with no BMM3 dependency. The operator rules are the EL operator
  tables with the BASE Foundation Types signatures, and each rule the EL
  text leaves open is documented as the crate's own.

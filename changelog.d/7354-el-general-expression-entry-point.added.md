- `openehr-lang` reads a general Expression Language expression through
  `v1_1::el::parse_expression_with`, beside the boolean
  `parse_boolean_expression_with`: arithmetic, relational, boolean, terminal,
  function-call and tuple forms, so a Task Planning `DECISION_GROUP.value` of
  any type parses. Both entry points refuse nesting past the language stack's
  bound with the typed `ElError::NestingTooDeep`, and a new `el_expression`
  fuzz target covers them.

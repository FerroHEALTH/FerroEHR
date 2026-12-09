- `openehr-lang` evaluates Expression Language expressions:
  `v1_1::el::eval::evaluate` returns a value, unknown, or a located
  `ElEvalError` over a `ValueEnv` the caller implements for its data
  context, with no BMM3 dependency. Operators are the BASE Foundation Types
  functions they alias, the temporal ones through `openehr-base`; an absent
  operand follows Kleene three-valued logic; `^` uses the pure-Rust `libm`,
  so a result has the same bit pattern on every target; and each rule the
  EL text leaves open is documented as the crate's own.

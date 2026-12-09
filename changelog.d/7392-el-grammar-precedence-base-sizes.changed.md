- `openehr-lang` parses Expression Language precedence as `ElParser.g4` at
  openEHR-antlr4 `767ce213` stratifies it: `or` and `xor` on one
  left-associative level, equality below comparison, and one `not` over the
  terminal after it, binding tighter than every binary operator. So
  `a xor b or c` is `(a xor b) or c`, `not a = b` is `(not a) = b`, and
  `not not a` is refused; write `not (not a)`. The EL operator tables that
  ordered them otherwise are patched to the grammar (FerroTASK #114).
- EL numbers have the sizes BASE `foundation_types` defines: `ElValue` holds
  `Integer(i32)`, `Integer64(i64)`, `Real(f32)` and `Double(f64)`. `Integer`
  arithmetic overflows past 32 bits as a typed error, a real literal past the
  binary32 range is a `Double`, `/` and `^` give a `Double`, and the
  evaluator's result type is always the one the type checker gives.
- The `not` and `%` operators carry BASE's function names, `negation` and
  `modulo`, in `ElOperator::function`.

- `openehr-lang` reads the Expression Language at openEHR-antlr4 `767ce213`,
  vendored with the grammar's complete import closure. The parser follows
  the stratified grammar: the ternary `cond ? a : b` (through the new
  `ElBuilder::conditional`), `∃ x` as the non-null test, generic and
  value-constrained type scopers such as `List<Real>.a.b` and
  `String«org.example.codes».a.b`, `when` and `->`, `#code` terminology
  codes, `22.5%`, `5 x 10^3` and `"""…"""` literals, and `||` comments.
  Forms the grammar dropped are refused: `!` and `exists`, `⇔`, `{Type}`
  scopers, `Self.` scoping, an upper-case name called with arguments, a
  unary minus on anything but a number or duration, and `--`, which is no
  longer a comment. Decision tables and structured literals are refused as
  `ElError::Unsupported`. Precedence still follows the EL operator tables:
  `xor` below `or`, one relational level, and `not` over a whole comparison.
  `parse_boolean_expression_with` is removed, because the grammar has no
  boolean-only production; `parse_expression_with` reads every expression.

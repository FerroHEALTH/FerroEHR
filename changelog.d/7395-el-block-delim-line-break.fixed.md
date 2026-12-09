- `openehr-lang` closes an EL decision table only with a `====` row followed
  by a line break, as `ElLexer.g4` defines `BLOCK_DELIM : '====' '='* EOL`.
  A closing `====` at the end of the input, which was accepted before, is
  now refused; end such an expression with a line break.

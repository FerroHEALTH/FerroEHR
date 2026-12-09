- `openehr-lang` realises the rest of the Expression Language grammar: the
  condition chain (`when` … `->`) and the case table (`case x in` …) through
  the new `ElBuilder::condition_table` and `ElBuilder::case_table`, the
  structured literals (lists, arrays, sets, intervals and maps, as
  `ElPrimitive`) through `ElBuilder::structure`, and the `matches` value
  range parsed into an `ElMatcher` (values, intervals, a regular expression
  or a date, time or duration pattern) through `ElBuilder::matches`, which
  replaces the verbatim `ElBuilder::constraint`. A bracketed list of
  primitive values of one type reads as an array literal, any other as a
  tuple.

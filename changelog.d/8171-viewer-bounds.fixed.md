- **The viewer shows the bound of a value and every kind of result.** A result
  stored as "< 5" read as "5", a result that is a text or an ordinal was an
  empty cell, and the comparison of two versions kept only the last of values
  with one name. A small value was rounded away: 0.0004 read as 0. A magnitude
  now has every digit it holds and the decimals it was stated with
  (`DV_QUANTITY.precision`). The chart of a result joins measured values of one
  unit only, and a cohort counts a bounded result only when its bound puts it
  above the value asked for (#8171).

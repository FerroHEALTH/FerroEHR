- AQL compares two paths, or a path and a function such as `NOW()`, by the type of the values they hold: numbers as numbers, dates and times as instants, texts as texts. Before, the value of an `ELEMENT` compared as text or never matched, so `10 > 9` was false and `a < b` and `b > a` could differ. Two whole data values compare only where openEHR calls them strictly comparable: the same type, for a `DV_QUANTITY` the same units and units system (UCUM where none is set), for a `DV_PROPORTION` the same `type`. 10 mg and 9 g are unknown to each other; compare their `magnitude` to look at the numbers alone. These queries give other rows than before, `V` being the `value` of an `ELEMENT` and `S` being `c/context/start_time`:
  | query | before | now | to ask it another way |
  |---|---|---|---|
  | `S >= V`, `V` a `DV_DATE` ("diagnosed before this encounter") | the rows, by the instant | no row: a date and a date-time are two types | `S/value >= V/value` |
  | `S/value >= V/value`, a date kept in a `DV_TEXT` | the rows, the text read as a date | no row: a text is no date | none; store it as a `DV_DATE` |
  | `V/value <= S/value`, `V` the day of the encounter itself | the row, by the text | by the instant: the day starts at midnight in the server's time zone, and an encounter early that day with an offset ahead of the server is before it | compare with a day: `V/value < '2026-06-02'` |
  | `V/value = S/value`, a `DV_DATE` and midnight of that day | no row | the row | `V/value LIKE '2026-06-01'` finds the date alone |
  | `V < NOW()`, a whole `DV_DATE` or `DV_DATE_TIME` | no row | the row | |
  | `V/value < NOW()`, a `DV_TIME` | the row, by the text | no row: a time has no date | compare with `CURRENT_TIME()` |
  | `V/value > W/value`, a number and a text | by the text | no row | |

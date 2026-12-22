- The viewer's composition form writes a duration, an ordinal, a scale and a
  proportion. Before, the CDR refused every composition in which one of these
  was filled in, because the form sent keys it does not read and left out the
  kind of the proportion. The form also writes a quantity's unit under
  `|units`, so a commit no longer makes the CDR log the warning about the
  deprecated `|unit`.

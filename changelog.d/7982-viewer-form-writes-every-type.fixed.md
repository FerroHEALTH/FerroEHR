- The viewer's composition form writes a duration, an ordinal, a scale and a
  proportion. Before, the CDR refused every composition in which one of these
  was filled in, because the form sent keys it does not read and left out the
  kind of the proportion. Two kinds of value filled in for one element are
  refused at the field, where one of them was dropped without a word. The form
  also writes a quantity's unit under `|units`, so a commit no longer makes the
  CDR log the warning about the deprecated `|unit`.

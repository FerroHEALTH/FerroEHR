- A population AQL statement reads the facts of the versions it served for
  the access record off its own rows, where it read each served version and
  its root node again by key, and returns only its own columns, so no row
  carries more to the server than before. Every answer is unchanged.

- An AQL query over the population that streams toward its row limit enters
  through the content it asks for. A top-level `EXISTS` of a path reads the
  versions that hold a row of the path's type, and a contained source reads
  its own rows, which the planner takes first for a rare type and probes from
  the versions it walks for a common one. The aggregates of one path read its
  items once per row: `MIN`, `MAX` and `AVG` of the systolic pressure walk it
  once in place of four times. On the cdr-benchmark store,
  `WHERE EXISTS c/feeder_audit` reads 1,342 shared buffers in place of 494,130,
  and every answer is unchanged.

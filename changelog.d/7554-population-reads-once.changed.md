- A population AQL statement reads each version it serves once: the facts of
  the served versions for the access record come off the statement's own rows,
  a whole composition and a template id come off the version row with no root
  node read, a root archetype enters through `idx_node_hot_ehr_entry` alone,
  and an `OR` of contained classes no path reads streams as one `EXISTS`. On
  the cdr-benchmark store the composition-by-template query reads 2,760 shared
  buffers in place of 7,674 and the `OR` of an OBSERVATION and an INSTRUCTION
  4,990 in place of 13,162, and every answer is unchanged.

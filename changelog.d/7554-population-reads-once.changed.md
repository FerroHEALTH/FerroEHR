- A population AQL statement reads each version it serves once: the facts of
  the served versions for the access record come off the statement's own rows,
  a whole composition and a template id come off the version row with no root
  node read, a root archetype enters through `idx_node_hot_ehr_entry` alone,
  and an `OR` of contained classes no path reads streams as one `EXISTS`. On
  the cdr-benchmark store the template, archetype, `OR` and `ACTION` queries
  read at most EHRbase's buffers.

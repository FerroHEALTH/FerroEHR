- The read of a COMPOSITION reads the object's head row once and its version
  row by key. The head row now keeps its trunk head's originating systems
  (`vo_head.origins`, migrations `clinical/0017` and `party/0024`, which fill
  it for every stored object). A version that is the trunk head takes its root
  archetype from the head row, the version's content digest comes from the
  version row, and the policy and definition revisions are read once. The
  current read drops from 27 to 13 shared buffers (15 with the party store's
  revisions), and every answer is unchanged.

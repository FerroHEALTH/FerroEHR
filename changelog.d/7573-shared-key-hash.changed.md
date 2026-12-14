- The cache of access-log shared parts hashes every fact of its key, where it
  hashed a few: one caller's keys no longer share a hash and compare whole
  against each other on every lookup. That lookup took 12.7% of the server's
  sampled CPU under cdr-benchmark load. The shared part, the stored entries and
  their seal are unchanged.

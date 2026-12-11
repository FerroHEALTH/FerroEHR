- A change-feed read or acknowledgement no longer reconciles the reader
  registry when the granted readers are the set that replica last reconciled
  it with, which saves one write transaction per call; a call that finds its
  reader inactive reconciles and tries once more. Boot and every prune still
  reconcile.

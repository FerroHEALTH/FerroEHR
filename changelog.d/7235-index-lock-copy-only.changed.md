- An access-log index round reads and renders its batch of entries, and
  derives their search tokens, before it takes the indexing lock, and holds
  the lock only to copy the batch and move the cursor. An erasure that
  replaces an indexed entry by its tombstone, another replica's round and an
  ITI-81 search that catches the index up no longer wait for a whole batch's
  rendering: on a batch of 2,000 entries the longest wait for the lock fell
  from 388 ms to about 20 ms of a 390 ms round. A round that finds another
  one copied its batch first copies nothing, so each entry is indexed once.

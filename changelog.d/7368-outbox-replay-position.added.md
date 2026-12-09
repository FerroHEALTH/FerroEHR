- The outbox feed read takes `after=<seq>`, a position that may lie below
  the reader's cursor, and serves the retained events after it, so a reader
  that restored its own state from a backup reads again what it acknowledged
  since. The read moves no cursor. A position below a row the retention prune
  removed answers `410`, naming the highest pruned `seq` and the oldest `seq`
  the outbox holds (`oldest_seq`).

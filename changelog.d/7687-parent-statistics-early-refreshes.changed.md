- The server refreshes the planner statistics of the partitioned tables at
  boot, again 1, 5 and 15 minutes later, and then every hour, where it
  waited an hour after the boot refresh. A server that starts on an empty
  or young store plans its queries over `node` and `version` on real
  statistics within minutes of its first writes, so a population query no
  longer runs on a plan costed from default estimates for its first hour.

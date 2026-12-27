- A new store plans its first queries on what it holds: the server refreshes
  the planner statistics a second after its 64th, 256th, 1024th, 4096th and
  16384th committed version. Until now such queries planned without statistics
  for up to a minute.

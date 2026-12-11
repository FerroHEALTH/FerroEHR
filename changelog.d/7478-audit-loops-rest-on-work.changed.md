- An idle server's audit runtime no longer polls once a second. The chainer,
  which moves the frontier of both logs, runs every tenth of a second while
  this replica's writes or the reconciler's releases wake it and every 30
  seconds at rest. The reservation reconciler looks once at start, every 10
  seconds while this replica's writes held records in the last two minutes,
  and every 30 seconds at rest. The grace before a held record is resolved
  stays two minutes, and a stopped replica's held records are resolved within
  two and a half minutes of their write.

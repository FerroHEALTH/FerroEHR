- An idle replica no longer reads the party store's access fences once a
  second. Where the party domain has a database of its own, a raised fence
  notifies every replica's copier, which also copies whenever its listener
  connects and at least once a minute. The once-a-second reads cost each
  idle server about 2 transactions a second. A change still answers only
  once its own fences are raised and every clinical transaction in flight
  has ended. Migration `party/0012` adds the notification.

- Responses are compressed at level 3 by default, where gzip coded at level 6
  and Brotli at 4, and `[server] compression_level` (1 to 9) sets the level
  (`ferrohealth-server` 0.17.0). Level 3 spends less encoder CPU for slightly
  more bytes on the wire; a level outside 1 to 9 is refused at startup.

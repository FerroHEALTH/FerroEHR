### Steps

Latencies are milliseconds: the generator's (client) and the server's own request log (server), each the median over the runs, with the spread of the p99 over the runs. The coverage is the share of answered requests the request log holds in the window (the lowest run); below 1 the server's figures are a sample.

| arm | what | instances | rate | runs | answered rps | verdict | failed | worst group | client p50 / p95 / p99 | p99 spread | server p50 / p95 / p99 | server log coverage | server cores | server CPU ms/req | PostgreSQL cores | PG CPU ms/req | xact/req |
|---|---|---:|---:|---:|---:|---|---:|---|---|---|---|---:|---:|---:|---:|---:|---:|
| host | mix | 1 | 3000 | 2 | 2364.9 | FAIL | 79729 | aql_population | 205.7 / 373.5 / 449.66 | 441.09 to 458.24 | 117.18 / 291.4 / 370.51 | 1 | 1.49 | 0.63 | 4.82 | 2.04 | 1.97 |
| host | mix | 1 | 4000 | 2 | 2118.4 | FAIL | 277506 | aql_population | 226.62 / 401.92 / 478.72 | 461.31 to 496.13 | 133.6 / 310.98 / 380.87 | 1 | 1.52 | 0.72 | 4.04 | 1.91 | 1.92 |
| host | mix | 1 | 5000 | 2 | 1883.4 | FAIL | 461833 | aql_population | 252.42 / 437.63 / 497.28 | 495.62 to 498.94 | 152.95 / 341.97 / 404.8 | 1 | 1.55 | 0.83 | 3.88 | 2.06 | 1.93 |
| network | mix | 1 | 3000 | 2 | 2700.1 | FAIL | 39508 | aql_population | 182.08 / 317.18 / 366.21 | 362.75 to 369.66 | 104.64 / 241.6 / 281.67 | 1 | 1.46 | 0.54 | 4.32 | 1.6 | 1.91 |
| network | mix | 1 | 4000 | 2 | 2694 | FAIL | 192554 | aql_population | 190.27 / 316.16 / 374.53 | 374.27 to 374.78 | 107.32 / 239.28 / 296.84 | 1 | 1.47 | 0.55 | 4.23 | 1.57 | 1.89 |
| network | mix | 1 | 5000 | 2 | 2672.3 | FAIL | 345312 | aql_population | 192.51 / 316.67 / 376.58 | 356.61 to 396.54 | 109.11 / 238.08 / 281.71 | 1 | 1.53 | 0.57 | 4.1 | 1.53 | 1.9 |

### The forwarder floor

No `health` step ran, so this run names no forwarder floor: `capacity.sh sweep health 500 1000` measures it.

### The host

A step whose host load exceeded its cores, or whose other containers used a core or more, ran on a shared host: read its latency as an upper bound.

| arm | what | rate | host load (1 min, worst run) / cores | containers' kernel load / cores | clock source | other containers, cores (worst run) | busiest other containers |
|---|---|---:|---|---|---|---:|---|
| host | mix | 3000 | 11.03 / 18 | 24.57 / 8 | arch_sys_counter | 0 |  |
| host | mix | 4000 | 17.73 / 18 | 31.15 / 8 | arch_sys_counter | 0 |  |
| host | mix | 5000 | 11.74 / 18 | 29.55 / 8 | arch_sys_counter | 0 |  |
| network | mix | 3000 | 9.76 / 18 | 28.33 / 8 | arch_sys_counter | 0 |  |
| network | mix | 4000 | 9.16 / 18 | 26.85 / 8 | arch_sys_counter | 0 |  |
| network | mix | 5000 | 8.63 / 18 | 27.54 / 8 | arch_sys_counter | 0 |  |

### Memory and storage

Memory is in MiB: the peak since each process started of the server's resident set (VmHWM) and cgroup and of PostgreSQL's cgroup (page cache included), and the resident set and in-memory copies the server reports of itself at the end of the step. Storage is the store at the end of the step, and what the step itself added.

| arm | what | rate | server peak RSS | server RSS at the end (its own report) | in-memory copies: entries, KiB | server cgroup peak | PostgreSQL cgroup peak | database MiB | bytes per composition version | bytes per access-log entry | step: versions, bytes each | step: entries, bytes each |
|---|---|---:|---:|---:|---|---:|---:|---:|---:|---:|---|---|
| host | mix | 3000 | 454 | 430 | 3620, 18550 | - | - | 2306 | 24901 | 1674 | 29551, 11553 | 404138, 1679 |
| host | mix | 4000 | 472 | 450 | 3620, 18550 | - | - | 2156 | 26429 | 1686 | 24869, 11522 | 341174, 1696 |
| host | mix | 5000 | 455 | 442 | 3620, 18550 | - | - | 2076 | 27396 | 1688 | 22414, 11528 | 308328, 1698 |
| network | mix | 3000 | 470 | 418 | 3620, 18550 | - | - | 2380 | 24296 | 1684 | 31596, 11515 | 432896, 1691 |
| network | mix | 4000 | 469 | 449 | 3620, 18550 | - | - | 2408 | 24119 | 1687 | 32322, 11541 | 443577, 1695 |
| network | mix | 5000 | 490 | 457 | 3620, 18550 | - | - | 2369 | 24409 | 1685 | 31246, 11541 | 427941, 1692 |

PostgreSQL runs with `track_io_timing = on` and `pg_stat_statements.track_planning = on`: on a clock source that traps to the hypervisor (`arch_sys_counter` in a VM) each of their clock reads costs PostgreSQL CPU, so a figure from such a host overstates PostgreSQL's CPU per request.

### Steps

Latencies are milliseconds: the generator's (client) and the server's own request log (server), each the median over the runs, with the spread of the p99 over the runs. The coverage is the share of answered requests the request log holds in the window (the lowest run); below 1 the server's figures are a sample.

| arm | what | instances | rate | runs | answered rps | verdict | failed | worst group | client p50 / p95 / p99 | p99 spread | server p50 / p95 / p99 | server log coverage | server cores | server CPU ms/req | PostgreSQL cores | PG CPU ms/req | xact/req |
|---|---|---:|---:|---:|---:|---|---:|---|---|---|---|---:|---:|---:|---:|---:|---:|
| base | mix | 1 | 1000 | 2 | 1000 | pass | 0 | access_log_read | 6.63 / 8.81 / 11.08 | 10.25 to 11.92 | 6.03 / 8.01 / 9.84 | 1 | 0.74 | 0.74 | 1.44 | 1.44 | 2.64 |
| base | mix | 1 | 2000 | 2 | 2000 | pass | 0 | access_log_read | 13.32 / 25.38 / 50.03 | 38.3 to 61.76 | 12.26 / 23.76 / 45.56 | 1 | 1.32 | 0.66 | 2.96 | 1.48 | 2.29 |
| base | mix | 1 | 3000 | 2 | 2289.4 | FAIL | 94488 | access_log_read | 227.9 / 367.1 / 430.72 | 425.47 to 435.97 | 144.15 / 284.55 / 339.31 | 1 | 1.5 | 0.66 | 4.63 | 2.02 | 1.95 |
| base | mix | 1 | 4000 | 2 | 2170.3 | FAIL | 263947 | aql_population | 225.09 / 388.1 / 461.82 | 453.89 to 469.76 | 134.36 / 302.94 / 371.72 | 1 | 1.5 | 0.69 | 4.29 | 1.98 | 1.95 |
| base | mix | 1 | 5000 | 2 | 1866.2 | FAIL | 463697 | aql_population | 256.26 / 430.46 / 500.48 | 487.94 to 513.02 | 159.22 / 336.95 / 406.69 | 1 | 1.59 | 0.85 | 3.88 | 2.08 | 1.94 |

### The forwarder floor

No `health` step ran, so this run names no forwarder floor: `capacity.sh sweep health 500 1000` measures it.

### The host

A step whose host load exceeded its cores, or whose other containers used a core or more, ran on a shared host: read its latency as an upper bound.

| arm | what | rate | host load (1 min, worst run) / cores | containers' kernel load / cores | clock source | other containers, cores (worst run) | busiest other containers |
|---|---|---:|---|---|---|---:|---|
| base | mix | 1000 | 8.44 / 18 | 3.78 / 8 | arch_sys_counter | 0 |  |
| base | mix | 2000 | 9.25 / 18 | 10.56 / 8 | arch_sys_counter | 0 |  |
| base | mix | 3000 | 10.88 / 18 | 26.7 / 8 | arch_sys_counter | 0 |  |
| base | mix | 4000 | 11.34 / 18 | 35.42 / 8 | arch_sys_counter | 0 |  |
| base | mix | 5000 | 13.61 / 18 | 31.07 / 8 | arch_sys_counter | 0 |  |

### Memory and storage

Memory is in MiB: the peak since each process started of the server's resident set (VmHWM) and cgroup and of PostgreSQL's cgroup (page cache included), and the resident set and in-memory copies the server reports of itself at the end of the step. Storage is the store at the end of the step, and what the step itself added.

| arm | what | rate | server peak RSS | server RSS at the end (its own report) | in-memory copies: entries, KiB | server cgroup peak | PostgreSQL cgroup peak | database MiB | bytes per composition version | bytes per access-log entry | step: versions, bytes each | step: entries, bytes each |
|---|---|---:|---:|---:|---|---:|---:|---:|---:|---:|---|---|
| base | mix | 1000 | 396 | 380 | 3620, 18550 | - | - | 1713 | 33470 | 1669 | 11841, 11451 | 161834, 1682 |
| base | mix | 2000 | 442 | 402 | 3620, 18550 | - | - | 2103 | 26850 | 1659 | 23685, 11501 | 323671, 1663 |
| base | mix | 3000 | 442 | 432 | 3620, 18550 | - | - | 2263 | 25302 | 1684 | 28119, 11518 | 384929, 1693 |
| base | mix | 4000 | 443 | 421 | 3620, 18550 | - | - | 2225 | 25636 | 1684 | 27128, 11540 | 368405, 1693 |
| base | mix | 5000 | 470 | 443 | 3620, 18550 | - | - | 2087 | 27206 | 1687 | 22851, 11538 | 312277, 1698 |

PostgreSQL runs with `track_io_timing = on` and `pg_stat_statements.track_planning = on`: on a clock source that traps to the hypervisor (`arch_sys_counter` in a VM) each of their clock reads costs PostgreSQL CPU, so a figure from such a host overstates PostgreSQL's CPU per request.

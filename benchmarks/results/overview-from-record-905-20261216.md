# Overview from a loaded record, without the graph JSON (#905)

Machine: Apple M3, macOS, machine loaded (load average about 9 during the runs, so times are indicative).
Build: `--profile fast`, runtime test binary, one process per measurement, peak RSS from `/usr/bin/time -l`.
Revision: branch `overview-record-905` on `origin/main` 64e82a5f plus the change of this issue.
Data: generated, 100,000 leaf nodes in 1,000 containers, 200,000 edges (one ring-like long edge and one in-container edge per node);
graph JSON 19.6 MB, binary record 9.6 MB. Request `{op: "overview", options: {communities: 0}}`. Measured twice; the two runs agreed.

| path | total ms | peak RSS | engine `memory` total |
| --- | ---: | ---: | ---: |
| import-free: read graph JSON, parse, overview with graph (fresh session) | 7,551 to 7,557 | 464 MB | 98 MB |
| load record, then overview with the graph JSON sent again (before this change) | 7,710 | 512 MB | 138 MB |
| load record (28 ms), then overview without a graph (this change) | 7,521 to 7,537 | 265 MB | 158 MB |

Reading: against sending the graph again after a load, the host saves reading and parsing 19.6 MB of JSON (about 0.15 to 0.2 s of 7.7 s
here, the overview itself dominates) and about 245 MB of peak process memory (the parsed graph and its copy). The engine's own memory estimate is
higher than the JSON path's (the session also holds the loaded snapshot and layout), which is the price of the warm start and is not new.
The time saved is small at this size; the saving is the graph transfer and the peak memory. No claim beyond this machine and graph.

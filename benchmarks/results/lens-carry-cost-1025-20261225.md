# Lens switch with carry: cost (#1025, provisional)

Machine: Apple M3 (arm64), macOS (Darwin 27.2); a shared machine at load average 20 to 50 on 8 cores: wall times are not used.
Build: `cargo build --release -p arqlet-runtime --example lens_switch`, seed 1, the generated views of the #726 step-2
measurement, requests through `dispatch` (or a session). Revision: branch `lens-switch-carry-1025`; "before" is `77868d27`
(origin/main), "after" the commit that adds this file.
Instructions: `REQ=... ONLY=<case> /usr/bin/time -l lens_switch <persons> <institutions> 1`, "instructions retired", per request =
(five requests minus the first layout alone) / 5, in millions. One run per cell; cases that no change touches repeat within 2 %
(the 100-person add-the-awards row moved by 6 % between two runs of the same "before" binary).

## Stateless (`dispatch` with the graph, and for plain and carry the earlier snapshot)

"fresh": the bare request of the target lens. "plain": the same request with the snapshot beside it and without `start`.

| persons | switch | fresh | plain | carry before | carry after | after / fresh | after / plain |
|---|---|---|---|---|---|---|---|
| 100 | add the awards | 169 | 195 | 111 | 121 | 0.71 | 0.62 |
| 100 | add the awards, drop `knows` | 44 | 70 | 81 | 82 | 1.86 | 1.18 |
| 100 | drop `knows` | 34 | 60 | 53 | 52 | 1.55 | 0.88 |
| 100 | drop the awards | 149 | 177 | 92 | 92 | 0.62 | 0.52 |
| 100 | drop the awards and `knows` | 33 | 62 | 55 | 55 | 1.66 | 0.89 |
| 100 | grouping: workplace, then award | 164 | 189 | 184 | 185 | 1.13 | 0.98 |
| 100 | regroup kind to workplace | 160 | 216 | 248 | 225 | 1.41 | 1.04 |
| 100 | regroup workplace to kind | 484 | 513 | 504 | 522 | 1.08 | 1.02 |
| 100 | lanes: add the awards | 653 | 715 | 1225 | 1226 | 1.88 | 1.72 |
| 100 | lanes: workplace to kind | 1543 | 1601 | 2944 | 2951 | 1.91 | 1.84 |
| 300 | add the awards | 877 | 966 | 1041 | 1026 | 1.17 | 1.06 |
| 300 | add the awards, drop `knows` | 122 | 214 | 250 | 254 | 2.09 | 1.19 |
| 300 | drop `knows` | 98 | 191 | 173 | 173 | 1.76 | 0.91 |
| 300 | drop the awards | 736 | 833 | 325 | 324 | 0.44 | 0.39 |
| 300 | drop the awards and `knows` | 96 | 196 | 180 | 180 | 1.87 | 0.92 |
| 300 | grouping: workplace, then award | 809 | 899 | 877 | 881 | 1.09 | 0.98 |
| 300 | regroup kind to workplace | 846 | 1044 | 1611 | 1078 | 1.27 | 1.03 |
| 300 | regroup workplace to kind | 2305 | 2406 | 2328 | 2437 | 1.06 | 1.01 |
| 300 | lanes: add the awards | 3945 | 4159 | 7499 | 7493 | 1.90 | 1.80 |
| 300 | lanes: workplace to kind | 13875 | 14076 | 26371 | 26418 | 1.90 | 1.88 |

## In a session (`REQ=session-fresh`, `session-carry`: no snapshot is parsed)

| persons | switch | fresh | carry before | carry after | before / fresh | after / fresh |
|---|---|---|---|---|---|---|
| 100 | add the awards | 139 | 70 | 70 | 0.50 | 0.50 |
| 100 | add the awards, drop `knows` | 38 | 50 | 51 | 1.30 | 1.32 |
| 100 | drop `knows` | 29 | 23 | 23 | 0.76 | 0.77 |
| 100 | drop the awards | 127 | 45 | 44 | 0.35 | 0.34 |
| 100 | drop the awards and `knows` | 30 | 23 | 23 | 0.79 | 0.79 |
| 100 | grouping: workplace, then award | 142 | 136 | 137 | 0.96 | 0.97 |
| 100 | regroup kind to workplace | 146 | 177 | 155 | 1.22 | 1.06 |
| 100 | regroup workplace to kind | 437 | 428 | 446 | 0.98 | 1.02 |
| 100 | lanes: add the awards | 608 | 1121 | 1121 | 1.84 | 1.84 |
| 100 | lanes: workplace to kind | 1466 | 2818 | 2822 | 1.92 | 1.93 |
| 300 | add the awards | 795 | 869 | 856 | 1.09 | 1.08 |
| 300 | add the awards, drop `knows` | 109 | 144 | 149 | 1.34 | 1.37 |
| 300 | drop `knows` | 89 | 71 | 72 | 0.79 | 0.81 |
| 300 | drop the awards | 661 | 159 | 157 | 0.24 | 0.24 |
| 300 | drop the awards and `knows` | 90 | 73 | 75 | 0.82 | 0.83 |
| 300 | grouping: workplace, then award | 728 | 709 | 712 | 0.97 | 0.98 |
| 300 | regroup kind to workplace | 796 | 1362 | 829 | 1.71 | 1.04 |
| 300 | regroup workplace to kind | 2146 | 2070 | 2178 | 0.96 | 1.02 |
| 300 | lanes: add the awards | 3794 | 7126 | 7130 | 1.88 | 1.88 |
| 300 | lanes: workplace to kind | 13624 | 25952 | 26031 | 1.91 | 1.91 |

## Where the instructions went (300 persons, instrumented build, not committed)

- Add the awards: the append that declines prepared the new lens (17 M) and laid the new groups out alone (3 M), then the order
  path prepared the lens again. Now the count of new routes times old routes is read first, and the preparation is made once.
- Regroup kind to workplace: the order path laid out 1 313 M where a fresh layout takes 762 M: no box is in the group it was
  in, so there was nothing to keep, and the old places gave a drawing with 3 delegated routes and 8 unresolved track pairs.
- The rest of a carried switch beyond a fresh one: parsing the snapshot (stateless only, 70 to 95 M), the warm layout (about
  3 % over a fresh one when adding the awards) and the report, which builds the scene of the old and of the new drawing
  (16 to 27 M) before the answer builds the new one again.

## Drawings

Hits, shared lines, crossings and bends are unchanged in every row but the two regroupings, which are now the fresh drawing:

| persons | switch | carried before | carried after (= fresh) |
|---|---|---|---|
| 100 | regroup kind to workplace | 0 / 0 / 93 / 178 | 0 / 0 / 93 / 158 |
| 100 | regroup workplace to kind | 0 / 0 / 1194 / 442 | 0 / 0 / 1196 / 440 |
| 300 | regroup kind to workplace | 0 / 1 / 1925 / 656 | 0 / 0 / 1783 / 648 |
| 300 | regroup workplace to kind | 0 / 0 / 10733 / 1372 | 0 / 0 / 10737 / 1374 |

## Findings

- Target (a carried switch costs no more than a fresh request of the target lens): **not met in general**.
  - Met: a removal of members and adding the awards at 100 persons, in both forms; in a session also the removals of an edge
    kind and the grouping change (workplace, then award).
  - Against the bare fresh request, stateless, it is not met where the snapshot parse outweighs what the carry saves.
  - In a session, the order path is still 1.08 (add the awards, 300) and 1.3 to 1.4 times (awards in, `knows` out).
  - **Lanes: not met, 1.8 to 1.9 times.** A lanes switch goes the pins way (the arrangement with pins costs about twice a fresh
    layout), keeps 0 to 6 boxes in place, and draws more crossings than a fresh layout (in three of the four cases with fewer
    bends). Laying lanes out fresh
    would change which of the two it draws better, so it is left as it is.
- The regrouping rule trades: from kind to workplace it saves a third and draws better; from workplace to kind the order path
  was 3 to 4 % cheaper than a fresh layout, so there the switch now costs that much more. At 300 persons it has 4 more crossings in 10 733 and 2 more bends in 1 372,
  at 100 persons 2 more crossings and 2 fewer bends.

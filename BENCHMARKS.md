# Woodbin benchmarks

## 0.2 preview

The reference test times a new CLI process for each sample. It rotates the command order and checks inventory counts and Woodbin decisions before timing. Git lists registrations in one known repo. Woodbin discovers the repo, checks linked paths and lists branches. The full scan also checks Git state and estimates logical file sizes.

The full scan checks for ignored files. These timings exclude listing every ignored filename with [the separate Git command](README.md#which-files-did-git-ignore).

### Final local measurements

On Apple Silicon with Git 2.54.0, all targets passed across 30 samples per command. We ran this test after other QA workloads finished. Each timing cell gives the median and p95 in milliseconds. The first preview at 100 registrations took 33 ms at the median.

| Entries | Git list | Quick | Full with sizes | Full peak RSS | Full Git calls |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 100 | 19 / 20 | 24 / 26 | 199 / 204 | 11.73 MiB | 106 |
| 500 | 86 / 99 | 67 / 75 | 951 / 1,023 | 11.75 MiB | 506 |
| 1,000 | 184 / 224 | 127 / 150 | 1,956 / 2,187 | 16.00 MiB | 1,006 |

At 1,000 entries quick mode used 0.66 CPU seconds at the median, compared with 0.18 for Git's list. Parallel work reduced elapsed time at the cost of more CPU. Locked, missing or unusual registrations can require a second pass through Git. Large indexes can require an extra Git process per worktree.

### Reference targets

| Registrations | Quick median | Full median with sizes |
| ---: | ---: | ---: |
| 100 | 40 ms | 400 ms |
| 500 | No limit | 1,500 ms |
| 1,000 | 180 ms | 3,000 ms |

The first terminal preview at 100 registrations should take under 100 ms. Each Woodbin run should stay below 64 MiB peak RSS as reported by `wait4`. This measure does not sum all concurrent child processes. The preview shows paths while checks run. It cannot authorize a cleanup.

### Comparison under load

On an Apple Silicon Mac with Git 2.54.0 we rotated six commands on each fixture for 30 rounds. The table shows median milliseconds. The 0.2 development builds in this comparison predate the small-index optimization. QA builds and concurrent scans shared the machine. Compare columns within this table only.

| Entries | Git list | 0.1 quick | 0.2 quick | 0.1 full | 0.2 full | wtgc dry run |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 100 | 19 | 53 | 26 | 575 | 306 | 842 |
| 500 | 121 | 275 | 146 | 3,519 | 2,176 | 5,709 |
| 1,000 | 246 | 475 | 281 | 6,112 | 4,035 | 9,787 |

The earlier build missed both 1,000-entry timing targets and the 500-entry full scan target. Even Git's raw list took longer than the quick target at 1,000 entries.

### Reproduce

```sh
cargo build --locked --release
cargo bench --locked --bench inventory
python3 -B scripts/bench.py --full --runs 30 --gate --output target/qa/reference
```

The reference repo has a local bare remote, a tracked file and a tracked ignore rule. All linked worktrees point at the same detached commit. The JSON output includes every timing. The Markdown table gives medians, p95, CPU time and throughput. We report p99 from 100 samples onward. Git call counts come from a separate instrumented run. The harness leaves filesystem caches warm.

To include an older executable, add `--baseline /path/to/old-wb`. To compare [wtgc](https://github.com/ben-ranford/wtgc), install it with the command below and add `--wtgc target/bench-tools/wtgc`. The two tools use different cleanup rules. A faster scan alone says nothing about recovery.

```sh
GOBIN="$PWD/target/bench-tools" go install github.com/ben-ranford/wtgc/cmd/wtgc@726c22ec6d12
```

### Mixed workloads

Each repo includes integrated and unmerged branches. Linked checkouts cover tracked edits, untracked files, staged changes, locks, ignored dependencies, divergent histories and missing paths. The harness checks each expected decision and the purge warning for ignored files.

| Profile | Registrations | Repos | Files per dependency folder |
| --- | ---: | ---: | ---: |
| smoke | 10 | 1 | 1 |
| normal | 100 | 10 | 1 |
| heavy | 500 | 10 | 1,000 |
| stress | 1,000 | 50 | 50 |
| extreme | 5,000 | 50 | 50 |

```sh
python3 -B scripts/bench.py --profile normal --runs 30 --full --output target/qa/normal
python3 -B scripts/soak.py --seconds 1800
```

Use a dedicated runner for `extreme`. The soak copies the binary once and alternates quick and full scans across four workers. It checks that the test creates no recovery directory. Run it separately from reference timings to limit CPU contention.

A full scan can catch another worker running `git status` inside a checkout. If that changes an expected Move to Keep with the reason `active working directory`, we log the affected paths. Once all workers finish that round, we scan the whole fixture again with one process. Every decision must match the original expectations on that scan. The final report counts these extra scans under `rechecks`.

## Historical 0.1 sample

On an Apple Silicon Mac with Git 2.54.0, Woodbin took 241 ms to inventory 1,000 registrations. A full scan with sizes took 3.91 seconds. We tested one synthetic workload.

### Results

Each cell in the timing columns gives the median and p95 in milliseconds across five runs. With five runs, p95 is the slowest sample. The memory column shows peak process RSS from wait4. We counted Git calls in a separate run.

| Registrations | Git list | wb quick | wb full | wtgc dry run | Full RSS in MiB, wb / wtgc | Git calls, wb full / wtgc |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 100 | 19 / 25 | 56 / 70 | 589 / 612 | 831 / 854 | 11.5 / 20.1 | 305 / 204 |
| 500 | 66 / 68 | 138 / 154 | 2,037 / 2,640 | 4,409 / 4,446 | 11.5 / 22.3 | 1,505 / 1,004 |
| 1,000 | 119 / 120 | 241 / 252 | 3,912 / 3,999 | 8,139 / 8,235 | 15.9 / 24.5 | 3,005 / 2,004 |

Git lists registrations directly. Woodbin quick also discovers repositories and lists branches with five Git calls. Full scans include logical size estimates and local checks. The two cleaners make different decisions about detached checkouts and remote reachability. We measured elapsed time on the same input. We did not compare safety guarantees.

The fixture has one primary checkout, one local bare remote, a single tracked file, and detached siblings at the same commit. We excluded network requests, large dependency folders, dirty indexes, and divergent histories. All timings include CLI startup. We did not flush filesystem caches.

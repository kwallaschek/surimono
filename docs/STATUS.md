# Status

Updated after every task. Times are JST.

> **Scheduled sessions:** if `scripts/fleet/owner-check.sh` prints STOP, or the heartbeat
> is under 3 hours old and names another session: change nothing more, end the session.

> **Kay, 5 Nov 09:07: no releases until phase 3 is done.** Drop the v0.1.0 re-cut
> (release/v0.1.0-fix and its review); don't touch tags; nothing goes to RubyGems. The engine
> time-limit fixes (#125, #126) merge into main as normal work. Kay copied the docs/ci workflows
> (9c4124bd); macOS now runs on macos-15. See DECISIONS 2026-11-05.

## Now (Thu 3 Dec 2026, 15:24)

**The fleet stood still from Tue 17 Nov about 06:10 to Tue 1 Dec 18:07.** The usage limit
stopped both running agents (the #214 reviewer and the Q-PKG-07 engineer) minutes after the
#213 merge, the session ended there, and nothing resumed it: the scheduled resume task has been
paused since 11 Nov (its last run failed on the usage limit). Main did not move (dedb0b0b).
**Checkpoint 3 (Sun 22 Nov) and the digests of 22 and 29 Nov were not sent;** the checkpoint-3
message went to Kay on 1 Dec. Kay said "continue" on 1 Dec 18:07.

- **Main is red in one workflow since the #213 merge:** `reference` (check run `chrome`) holds
  75 of 78 neutrality cases on GitHub's runner. Three references made on the fleet machine
  differ there: `enc-ja-meta-after-template`, `enc-ja-meta-in-body`, `enc-ja-rails-no-meta`.
  #215 fixes it (below). full.yml on the #214 merge was green on every job but `linux`, which
  failed on the `url` advisory alone (fixed by #216).
- **The machine restarted on 1 Dec about 17:06:** `/dev/null` is a device again, so the
  compiler-probe fault is gone (the guard in `wcargo.sh` and `wci.sh` switches itself off).
- **Merged 1 Dec 18:30:** #214 P2-DOM-20 part one, approved at the first review at fb8683fd:
  `matchMedia`, `requestIdleCallback`, `CSS.escape`/`supports`, `crypto.getRandomValues` and
  `randomUUID`. Nothing crashed, hung or panicked on hostile input; a page that uses none of
  them is byte-identical to main (six real-world pages, eleven island fixtures); 129
  `matchMedia` serializations equal Chromium 153's. Five DECISIONS lines of 1 Dec; leftovers
  P2-DOM-24 and COMPAT rows in Q-CF-07.
- **Merged 1 Dec 20:40:** #216 P2-ORC-06, `url` 2.5.9 for the public advisory RUSTSEC-2026-0592,
  which failed cargo-deny (the `linux` check) on main and on every pull request from 1 Dec.
  Approved at the first review at e5981f38. The reviewer measured that main was exposed since
  6 Nov: a page's script could abort the process through `new URL(s).origin` on a `blob:` URL
  nested about 36,000 deep. Tests in `crates/dom/tests/` hold it at 400,000. The new version
  also follows the URL Standard where Chromium doesn't (DECISIONS); WPT's `url` slice gains
  23 subtests. Follow-ups in P2-DOM-24 and Q-CF-07.
- **Merged 1 Dec 21:12:** #215 Q-CF-07's first item, the red reference job. The three pages
  ended in a `<pre>` that fell back to the machine's monospace fonts; it gets the fixture fonts,
  and a reference print that embeds a machine font now fails the case and `--update`. Approved
  at the first review at 311f1d7f: the reviewer reproduced the runner's failure with the
  runner's font set and got 78 of 78 with the fix under both font sets. The `reference` run on
  the merge confirmed it: "78 of 78 neutrality cases hold" on GitHub's runner; main was green in
  every workflow at e1eccd82.
- **Merged 2 Dec 02:17:** #218 P2-DOM-23, the window gets a size (642 by 971 by default, the
  page's content area). Approved at the third review at e9ff2639, after two blocks: five wrong
  values against Chromium and the spec (documents with no browsing context, removed frames,
  frame attribute parsing, the quirks root, the recorded Chromium print areas), then a removal
  path that scaled with the number of frames (1 s on main, 32 s on the branch). The six
  real-world pages are byte-identical to main; 33 frame probes equal Chromium 153. Merged with
  one known cost (12 ns more per inserted node when the page has a frame; first item of
  P2-DOM-24). Four DECISIONS lines; follow-ups in P2-DOM-24, P2-DOM-22, Q-CF-07, P2-PKG-16.
- **Main is green on every job of the full run at 9b2f0171** (the #218 merge): macOS, arm64,
  the four native gems, Ruby 3.2 to 4.0, ASan, the soak, the Grover benchmark.
- **Merged 2 Dec 04:23:** #217 Q-PKG-07 with Q-PKG-11, printer-safe output follows `@import`
  through the caller's loader. Approved at the fourth review at bf2137c5. Two blocks before it:
  six defects (a stray `}` closing the wrapper, `\</`, a URL rebase that could change the
  host, inherited encodings, planning that failed the page, `data:` links outside the cap), then
  imports loading past the deadline (6.2 s at a 1 s limit). The orchestrator held the third
  round's approval for one more fix: rebasing a link's URLs made a 14 MB sheet fail the time
  limit where main renders it in 0.6 s. Now no page that renders on main stops rendering (eight
  shapes measured by the reviewer at 300 ms and 2 s). Two new public reasons in the report:
  `PageTimeLimit` and `UrlsNotRebased`. Against Chromium 153 the same 9 of 234 pages differ as
  on main (8 are Q-PKG-12). Known costs, accepted until Q-PKG-13: up to 414 MB at the 8 MiB CSS
  cap, and 0.2 to 0.4 s more on multi-megabyte linked sheets. Four DECISIONS lines of 2 Dec.
- **`/dev/null` is a device again since the container restarted on 2 Dec about 09:50** (not
  by the fleet). It had been a regular file since 1 Dec 21:51 because the CLI's `-o /dev/null`
  renamed a file over the node; since #220 the CLI can't do that. The rule stays: nothing is
  copied, moved or written onto a node under `/dev`. The restart killed a packaging engineer
  and a reviewer in mid-task; both were resumed from their transcripts and lost nothing (repo,
  worktrees, target dir and scratchpad survived). **It restarted again at about 10:45,** with
  two engineers' uncommitted work in their worktrees; that survived too, and agents now push
  early. Neither restart was the fleet's doing. **GitHub's check runs are the gate.**
- **Disk:** it filled twice on 1 Dec; 1.4 GB free at the lowest on 2 Dec 16:20, about 4 GB at 18:15 after pruning (the script covers `debug/deps` only; `release/deps` was pruned by hand under the lock with the same rule, and agents delete their release builds when done). It was at 1.5 GB again on 2 Dec 23:08 with nothing old enough for the script; two build caches of 12 Nov under `/home/claude/scratch/q-cf-03/` and engine copies older than a day were deleted (4.6 GB), about 5.7 GB free on 3 Dec 00:30. Teaching the script both is P2-ORC-07. `scripts/fleet/prune-target.sh` under the
  lock frees the workspace crates' old copies; dependency builds made against `url` 2.5.8 were
  deleted on 1 Dec.
- **Merged 2 Dec 04:52:** #219 P2-DOM-24, the DOM leftovers. Approved at the first review at
  73e616a7. A frame on the page costs an insertion nothing again (735 ms to 452 ms on the worst
  case; #218's known cost is gone), frame-table work is counted and the count tests fail with
  either old walk put back, `document.hidden`/`visibilityState` exist, generated operations are
  no longer constructors. 73 frame probes agree with main on all but the 4 new visibility pages;
  the WPT slice has no status change; 144 real-world outputs are byte-identical to main. Four
  DECISIONS lines; what is left is P2-DOM-25 (first: two untested paths of the frame table).
- **Main is green on every job of the full run at ab3cb7f5** (2 Dec 05:35), which holds #217
  and #219: `linux`, ASan, the soak, macOS, arm64, the four native gems, Ruby 3.2 to 4.0, the
  Grover benchmark. (The run on the #217 merge alone was cancelled by the #219 push: full.yml
  cancels a run in progress.)
- **Merged 2 Dec 06:02:** #220 P2-PKG-15, the CLI's `-o` writes a device, FIFO or socket in
  place and no longer renames a file over it, the cause of the broken `/dev/null`. Approved at
  the first review at 8e7e9a46: the reviewer's own character device stays a device where main's
  CLI replaced it; ordinary files behave byte-identically to main's CLI in 17 cases. One
  DECISIONS line; small follow-ups in the TASKS line; CHANGELOG wording in P2-DX-10.
- **Main's full run at 1fe58164 (the #220 merge, 2 Dec 07:05): every job green but ASan,**
  which failed once in `links_to_one_big_file_are_charged_and_end_on_time` (1,997 failures
  reported, 1,996 expected). It passed at ab3cb7f5 and 9b2f0171 on the same library code.
  Cause, read from the code by the engineer and confirmed by the #221 reviewer, not reproduced:
  the test's `Limits` literal reset the time limit to an unscaled 2 s, so under ASan the second
  pass ran out of time and added one legitimate `PageTimeLimit` line. The fix (a scaled limit,
  same assertions) is commit 26e7e2da in #221, on main since the #221 merge.
- **Merged 2 Dec 10:34:** #222 P2-DOM-25, first part. Approved at the delta review at 9a8074d9
  after one block. Done: a queued `load` no longer fires at an iframe that was removed (main
  fired it, Chromium doesn't; 25 load shapes agree with Chromium, no page lost a `load`);
  `drop_subtree`'s frame clearing was dead code and is gone, with the hole behind it closed; a
  throwing `requestAnimationFrame` callback runs its microtasks before the report. Not done:
  `visibilitychange`. The engineer first fired it on iframe removal as Chromium does; HTML
  destroys the document without unloading it, so by the fleet rule that came out before
  review. The part that fired on a reload was blocked at review (its hook ran page script
  inside the frames' loading loop: a panic, or a new element inheriting the old frame's
  document and `load`) and the orchestrator took it out whole; it is a known gap on the task
  line. Three DECISIONS lines.
- **Main's full run at 9b6e268e (the #222 merge, 2 Dec 11:16): every job green, ASan too, but
  `linux`,** which failed in `crates/dom/tests/layout_time.rs`
  `hostile_pages_again_and_again_hold_a_bounded_number_of_layouts`: an ordinary page got the
  time limit (150 ms for every page in that test) where it should lay out. #222 doesn't touch
  layout and its PR check was green on the same code; read as a timing fault of the test, not
  reproduced. P2-DOM-27 takes the assumption out. **Until it lands, a red `linux` on main may
  be this test: read the log before believing either way.**
- **Merged 2 Dec 11:51:** #221 Q-PKG-12, the `<link>` holes in the print promise. Approved at
  the third review at cea76ec0 after two blocks. A link is written into the page only where a
  guard over every sheet (imports included) finds nothing that could tell a `<style>` from a
  `<link>`; otherwise every link stays as written and the report says why. Measured in
  Chromium 153 by the reviewer: the 234 pages 9 to 2 differing (both outside link inlining:
  P2-DOM-26 and the `text/plain` loader contract), 0 of 198 new attack pages differ where
  main differs on 41 of the first 134, all 18 library pages (Bootstrap, Tailwind, Pico, Bulma,
  KaTeX and more) written in and alike, the six real-world pages alike; no page main renders
  fails. The blocks: imported sheets the guard didn't read, a quadratic step outside the
  deadline, Bootstrap's and Tailwind's links kept out of caution; then the guard's name sets
  failing a 1,000,000-class page, and licence files for the nine library sheets now in the
  tests. Costs accepted (third DECISIONS line, Kay can overturn): a link's attributes are
  kept, so huge ones cost their size in the output; one unreadable link or import keeps every
  link; more than about 8 MiB of page CSS keeps the links. Five DECISIONS lines.
- **Merged 2 Dec 12:07:** #223 P2-RT-13. Approved at the first review at 491edaa1; merged
  after main with #221 was merged into the branch and `linux` and `publish` were green at that
  head (eb3ea618). `timers_left` no longer counts the loop's own rejection tasks (no caller
  can see the change); `surimono_core::page_thread_stack` replaces three copies of the page
  thread's stack size. Two DECISIONS lines.
- **Main's full run at 7d3fe5e5 (the #221 and #223 merges, 2 Dec 12:48): every job green,**
  `linux`, ASan, the soak, macOS, arm64, the four native gems, Ruby 3.2 to 4.0 and Grover. The
  ASan fault of the morning is closed by #221's fix; the layout test passed this time and its
  fix is P2-DOM-27.
- **Merged 2 Dec 18:15:** #225 Q-PKG-13, the CSS memory and time of the finish pass.
  Approved at the first review at f315773c; I held the merge for three of its findings, and
  the same reviewer approved the fix at d44c724d. The finish pass holds 1.4 to 3.1 bytes per
  byte of CSS beyond the output (9 to 21 before); 8 MB of imports peaks at 66 MB (main
  180 MB, Chromium's print 207 MB); CSS written in is charged to `Limits::memory_bytes` at
  4 bytes per byte, and a sheet that doesn't fit stays as written with `TooLarge`. Main and
  the branch write byte-identical output and stderr on 930 pages; ordinary pages' peak memory
  is level with main. Five DECISIONS lines (the charge is Kay's to overturn); leftovers in
  Q-PKG-16, P2-PKG-17 and P2-RT-14. Evidence: `/home/claude/evidence/review-225/`.
- **Main's full run at 3871627f (the #225 merge): 17 of 18 jobs green; `test (macos-15)` was
  cancelled by GitHub** after 15 minutes without a runner ("The job was not acquired by Runner
  of type hosted even after multiple attempts"), as on 16 Nov. Not re-run: **the #226 merge's
  full run (a41695b5, 3 Dec 01:19) is green on 18 of 18 jobs**, macOS, arm64, the four native
  gems, Ruby 3.2 to 4.0, ASan, the soak and the Grover benchmark among them, so #225 and #226
  have both run on macOS.
- **Merged 3 Dec 00:35:** #226 Q-PKG-14, a stylesheet's URL is asked of the loader with the
  page's `<base href>` applied. Approved at the third review at 32ca422d after two blocks:
  a `<base>` the parser moved out of a table was applied to links Chromium had loaded before
  it, and 20,000 links under a long base ended in a time-limit error where main renders in
  0.2 s (11 Nov rule); then the fix's plain-base path read `//host` as a directory. In
  Chromium 153, 11 of 237 pages differ, all of them on main too (main: 64 of the reviewer's
  first 150); pages without `<base` are identical to main; the reviewer's fuzz against the
  URL parser (6,000,000 cases, seeds on record) finds no mismatch. Three DECISIONS lines of
  3 Dec (the script-plus-base rule is Kay's to overturn); leftovers in Q-PKG-17, P2-DOM-30
  and Q-CF-07. Evidence: `/home/claude/evidence/review-226/`.
- **Merged 3 Dec 03:28:** #224 P2-DOM-27, the layout test that turned main red on 2 Dec.
  The cause was in the product: main ran five Raikiri layout threads at once where the cap is
  four. A layout slot now goes back only once its thread is joined (by the caller on an
  answer, by a `surimono-reaper` thread for threads given up on), per process, so a forked
  child starts clean. Approved at the delta review at a7b00241 after one block (a forked child
  lost the reaper; two recovery checks had moved to another runtime). The tests' wall-clock
  bounds on hostile pages are measured net of the calling thread's wait for a CPU; no time
  scale, no product change for that. Seven mutations each fail a test; under a load of 8 to
  18, `layout_time` passed 99 of 100 runs (the one failure is a 150 ms recovery check main has
  too, P2-DOM-28), `handles` 100 of 100, `natives` 50 of 50. Not checked: a release build and
  soak with the feature on, a real Puma or Unicorn fork through the gem (P2-DOM-31). Two
  DECISIONS lines of 3 Dec. Evidence: `/home/claude/evidence/review-224/`.
- **Main's full run on the #224 merge (01298c2a): 17 of 18 jobs green; `test (macos-15)` was
  cancelled by GitHub again** for lack of a runner (the second time in three merges). #224's
  test helper has a macOS fallback that had only been read, not run, until the #227 merge's
  full run (below).
- **Merged 3 Dec 07:56:** #227 Q-PKG-17 (a), the memory test that failed under load.
  The fault was the test's 1 ms sampling, never the product. The test now counts its peak
  exactly in its own allocator. Approved at the delta review at 19c02eb2 after one block: the
  first version no longer saw work moved to another thread, and its bounds had become looser
  than main's. Now a case fails when other threads allocate as much as its CSS, and the bounds
  are 4 held and 30 allocated a byte (exact figures 0.5 to 3.2 and 17.2 to 20.3). The
  reviewer's mutations fail at one extra copy; 370 runs under load passed with byte-identical
  figures. GitHub started no run for one push of this branch (3 Dec 02:16); an empty
  commit started one. One DECISIONS line of 3 Dec. Evidence: `/home/claude/evidence/review-227/`.
- **`test (macos-15)` was red from the #228 merge (f17d2878); fixed by #231, merged 3 Dec
  13:25.** #228's test `a_slow_loader_holds_to_the_load_time` counted how many of 30 sheets
  at 400 ms each a loader was asked for before the 10 s of loading ran out, and GitHub's macOS
  runner sleeps longer than asked (21 where 25 to 29 were expected). The product held its
  load time. The test now checks the loader's own recorded times, which hold on any runner,
  and catches caps of 10.1 s and more that the count missed. Approved at the third review at
  9ff725bf after two blocks (a new assertion that failed on its own at the macOS pace; then a
  wait that hid a real fault in #224's layout-slot unit test, which had failed `linux` on this
  pull request and is fixed here too). **Read `test (macos-15)` on this merge's full run.**
- **`linux-extra (asan)` stayed red on one test of #228's; fixed by #233, merged 3 Dec 14:16.**
  `script_sheets_memory` bounded the process's resident peak at 500 MiB, and under ASan the
  peak grew 934 MB (the sanitizer keeps freed memory); the product was not at fault. The test
  now counts the bytes the render holds, with the allocator `finish_memory` already had (moved
  unchanged to `tests/common/counting.rs`), and asserts the typed error on every platform
  (it checked nothing on macOS before). Approved at ce06f44e and at the merged head
  659af1f2, and confirmed by main's full run at bbeac03f: `script_sheets_memory` passes
  under ASan and on macOS (`test (macos-15)` green; 17 of 18 jobs green).
- **Main's `linux-extra (asan)` is red on one more test, since the #231 merge:**
  `script_sheets.rs` `many_links_cost_the_scripts_little` renders 10,000 links under the
  default 2 s limit, unscaled, and ended in the time limit under ASan at bbeac03f (it passed
  there once, at 9da0aa42). #231 had scaled that limit and then took the scale off again on
  a reviewer's note. A test fault; the fix (the time scale back on that limit, and a look at
  today's other tests for an unscaled product time limit) is a small pull request in work.
  Log: `/home/claude/evidence/ci/asan-bbeac03f.log`, line 855. Every other job on main is
  green.
- **`linux-extra (asan)` was red from the #227 merge (35b02af4); fixed by #229, merged 3 Dec
  10:39.** #227's allocator test asks the system for a block near `isize::MAX` and expects a
  refusal; AddressSanitizer aborts instead. The test binary now tells the sanitizer to
  return null (`__asan_default_options`), for that binary only. Approved at 6101697c and at
  the merged head 670d3cfe; confirmed by main's ASan job at 9da0aa42.
  Pull requests run only `linux`; these faults could only show on main.
- **The machine restarted twice on 3 Dec, about 09:34 and 10:02.** Files survived; every agent
  and background job stopped and was started again. Both restarts came minutes into the
  packaging engineer's stall runs (`/home/claude/evidence/q-pkg-17-e/det-load.py --stall`,
  which stops a render with SIGSTOP for a moment); the machine had been up about 23 hours
  before. The cause is not known; no agent uses that technique until it is. `/dev/null` is a
  device.
- **A fault on main, found by Q-PKG-17 (e): a render could succeed without being
  printer-safe.** When the page's deadline passed inside the printer-safe pass, the pass
  swallowed the time-limit error and the page went out as it was before the rewrite, with
  exit status 0 and nothing in the report. Any page the pass rewrites; caught on Bootstrap
  5.3.8 and Bulma 1.0.4. The fix (a deadline inside the pass is the typed time-limit error) is
  PR #230, branch `q-pkg-17-e`, with a deterministic test; it needs a fresh review.
- **Merged 3 Dec 09:41:** #228 P2-DOM-26, a page's scripts see its linked style sheets
  (`link.sheet`, `document.styleSheets`, rules, `rule.style`), loaded before the scripts run
  from the same loads the output uses. Approved at the delta review at a5bc295b and at the
  merged head d6b8fd10, after one block: reading a large sheet's rules took about 56 bytes a
  byte of CSS outside every limit (45 MB: 1.46 GB, a process abort under a 2 GB cap); now
  bounded with a typed error (3 MB: 55 MB peak; 45 MB: `PageMemoryLimit` at 314 MB). Against
  Chromium 153, 49 of 70 and 19 of 35 probe pages match (main: 16 and 0); 617 of 619 pages are
  byte-identical to main and the other 2 now match Chromium; ordinary pages cost +0.3% to
  +1.0% instructions; the release soak is flat. By my decision at the review: sheets the
  loader served are readable whatever their URL (no `SecurityError` until the page has an
  address), and `rule.style` is bound. Six DECISIONS lines of 3 Dec, with the costs Kay can
  overturn. Left: the second half of the task (P2-DOM-34), `rule.style` costing a node a rule
  and a `<style>`'s rules still unbounded (P2-DOM-32), P2-DOM-35, Q-PKG-18, P2-RT-16.
  Evidence: `/home/claude/evidence/review-228/`, `/home/claude/evidence/p2-dom-26/`.
- **Load-sensitive tests on the fleet machine** are listed in P2-DOM-28 and P2-RT-14;
  GitHub's runs are green on them.
- **Merged 3 Dec 15:24:** #232 Q-PKG-17 (f), two hardening changes to the memory test from
  #227's review. Approved at 060527d2 and, after #233 moved the allocator, at the merged
  head 83af2956 (the conflict resolution checked by its reviewer with a run of the test).
- **Open pull requests at 15:24:** #230 (the printer-safe deadline fault, Q-PKG-17 e) is in
  its delta review at e6640581: the first review found the same kind of fault in
  `finish_page`'s second pass and in the base check before the scripts; both are closed
  there, with a test that puts the deadline at every check of the finish pass. #234
  (P2-DOM-32: a `<style>`'s rules read within the limits, `rule.style` without a node) is in
  its first review at 8cc2b3e8. Both need main merged in before they merge.
  Lines to write on merge: `/home/claude/evidence/orc-pending-docs.md` (#230) and
  `/home/claude/evidence/p2-dom-32/orc-decisions-8cc2b3e8.md` (#234).
- **Running:** two reviewers (#230, #234) and an engineer on the ASan test fix.
- **Next engineering, in this order:** the ASan test fix, #230 and #234 to their merges,
  Q-PKG-18, Q-PKG-16 (what #225 left of CSS memory and time), P2-DOM-30 (the base URL in the
  DOM), P2-DOM-34, P2-DOM-28 and P2-RT-14 (the timing sweeps), P2-DOM-29, P2-DOM-31,
  P2-RT-15, P2-RT-16, P2-DOM-35, then the older list below. P2-PKG-16 (`viewport:`) is
  public API and waits for Kay's checkpoint-3 sign-off.
- **Asked Kay on 1 and 2 Dec:** his checkpoint-3 results; turn the scheduled resume task back
  on (it is his to enable); the window size default (642 by 971 or Chromium's 800 by 600; the
  evidence table is in `crates/dom/DESIGN.md`); P2-MOD-01 as before. (The `/dev/null` ask is
  settled by the restart.)

What follows is the state as it was on 17 Nov 06:05.


Session cse_011c8hfpYaknCZDyxDjnJSQG holds the fleet (Kay, 11 Nov: full authority; directive: it
works, prints on par with Chrome-based tools, faster, less memory). Agents run on Opus 5.5 since
15 Nov 19:40 (Fable 5.2 is used up until Wed 18 Nov 04:00).

- **Merged 13 Nov 22:35 to 14 Nov 04:20:** #181 (selector cut that corrupted printed sheets),
  #183 (Raikiri measured as a printer), #179 (layout prototype, hidden), #180 (printer-safe output:
  4 of 6 real-world pages pass on stock fulgur, 2 without), #185 (Raikiri spike), #184 (setters
  that silently did nothing), #186 (docs). The merged trees of #179 and #180 were tested locally
  (clippy and the crate's tests) before pushing.
- **Decided 14 Nov (DECISIONS):** phase 3 layout queries target Raikiri behind the seam, reading
  its paged fragments (E3-R1 to E3-R4); no Blitz-specific layout work; the print path is designed
  around fulgur-raikiri; real layout stays internal until one layout is bounded in time (E3-01e).
- **Merged 14 Nov:** #187 Q-CF-02 (page-path benchmark: faster on 8 of 8 pages, 3.1 to 4.5x less
  memory), #188 P2-CF-07 (checkpoint-3 evidence regenerated with printer-safe output, 06:20).
- **Main is green** at e29e22f0 on every full.yml job (with #187 and #188).
- **Nothing ran from about 07:00 to 20:28 on 14 Nov:** the Opus limit stopped every agent. Kay
  switched the session to Fable 5.2 at 20:28; agents restarted on Fable from the pushed branches.
- **Merged 14 Nov evening:** #189 E3-R1 stage A (21:10: the `raikiri` feature, ICU 2.2 to 2.4,
  cargo-deny reads every feature; full.yml on that merge was green on every job, ASan included) and #190 P2-DOM-13 (21:45, pushed 22:10: the parsed `xmlns` prefix; katex's output now equals
  Chrome's DOM). No PR open in review.
- **Merged 15 Nov:** #191 P2-PKG-09 (01:30: CI lints and tests the `raikiri` feature), #193
  (04:15: checkpoint-3 evidence regenerated on main) and #194 (21:05, squashed: dom/events judged
  without input-driven tests, after Kay's decision; "Out of scope: user input" in COMPAT).
- **Kay, 15 Nov 04:27: no interactive capabilities** (DECISIONS). All four phase-2 WPT targets are
  met on that basis. Open with Kay (digest, 15 Nov): whether the phase-3 cssom-view target is
  judged without scroll tests (the orchestrator's default) or script scrolling gets implemented.
- **Merged 15 Nov 23:35:** #192 E3-R1 stage B, the Raikiri layout engine behind the seam, after
  four review rounds. It answers getBoundingClientRect and the offset numbers, is hidden (the
  `raikiri` feature and `LayoutPolicy::Real`; unreachable from the facade, the CLI and the gem),
  and is compared with Chromium on 52 probe pages. Known gaps are in crates/dom/RAIKIRI.md
  section 9; the largest is 0.5 px a line where a line holds another font size and the line
  height is a length (E3-R5).
- **Main was green at 04972058** (the #192 merge with its docs) on all 18 full.yml jobs, ASan
  included. The red ASan job at 594ef6c1 (one dom cost test hit its time limit; no Rust had
  changed) was a timing flake; P2-DOM-17 stays open to take the time out of that test.
- **Merged 16 Nov 02:35:** #195 P2-CF-18 with part of P2-CF-16, after one block (a sentence that
  stated a cause the evidence didn't hold) and a delta review. Chrome's WPT baseline now counts a
  subtest only if it passes in each of 5 runs; dom/nodes is 14,168 of 15,279 (92.7%, was 92.8%),
  nothing else moved, all four phase-2 targets are met on the judged counts. COMPAT has a short
  paragraph on the hidden layout engine. The run files are in /home/claude/evidence/p2-cf-18/
  (gzipped) until P2-CF-19 commits them.
- **Merged 16 Nov 03:00:** #196 P2-CF-19 (the baseline's five run files in the repo; a gate test
  rebuilds `wpt/baseline/chrome.json` from them byte for byte). Leftovers: P2-CF-20.
- **Merged 16 Nov 07:25:** #198 E3-R1 stage C, after two local review rounds and one on the PR.
  The session's permission check had refused the engineer's push of `e3-r1c`; the orchestrator
  asked Kay once and he answered at 06:30: "You can push whatever you want. No restrictions"
  (DECISIONS). Before the push, wording that described an unreported upstream matter was taken out
  of every commit. What stage C found: a Raikiri layout costs 21 to 48 µs and 10 to 13 KiB a node
  in release, 5 to 9 times Blitz's time; the release soak is flat; a layout call now ends at its
  deadline (the layout runs on its own thread, at most four a process), but a layout given up on
  can't be stopped, so real layout stays unreachable until Raikiri can abort inside its layout
  pass (`docs/upstream/raikiri-abort-check-in-layout-pass.md`, for Kay to file). E3-R1 is done;
  leftovers are E3-R7 and P2-PKG-11 (the soak in CI).
- **Private, for Kay:** a second Raikiri cost finding from stage C, in the Claude project
  (`claude/private-upstream-findings-2026-11-16.md`) and `.private-tmp/e3-r1c.md`. The cost
  estimate's code hints at it and becomes public with the repo at checkpoint 4: the report should
  go out before then.
- **Merged 16 Nov 09:55:** #199 P2-PKG-11 with most of P2-PKG-10: CI's soak job runs the Raikiri
  layout soak, and a CI test step that runs 0 tests now fails (`counted_cargo_test`). The first
  soak run on main builds Raikiri in release from scratch: 45 to 50 min expected, 33 to 36 after.
- **Main was green at 95449816** (the #198 merge) on all 20 full.yml jobs.
- **Main at acc754ab (the #199 merge): 17 of 18 jobs green**, the first layout soak in CI and
  ASan included. `native-gems (x86_64-linux)` failed on a flaky gem test
  (`test_signal_pump_never_outlives_a_render` counts all threads: 7 for 8); #199 changed only CI
  scripts and docs. P2-PKG-12 fixes the test.
- **Merged 16 Nov 11:40:** #197 P2-DOM-16 with the dom part of P2-DOM-17, after two blocks and
  an approval at eb41e6a2: `document.scrollingElement`, the legacy touch handlers no longer
  exposed (`'ontouchstart' in window` is false), `:focus` after a script's `focus()`, `autofocus`
  by the standard's candidate list, and the dom cost tests assert a ratio instead of a time (which
  found and fixed a quadratic `rows[i].cells` loop). Five DECISIONS lines; leftovers: P2-DOM-18.
- **The container restarted about 10:25;** the disk, worktrees and scratchpad survived, and both
  agents were resumed.
- **Merged 16 Nov 12:50:** #201 P2-CF-20, approved at the first review: the WPT and probe
  results regenerated on main after #197 (no judged count moved: timers 31/34, dom/nodes
  14,168/15,279, dom/events 566/748, domparsing 566/909), 19 probe cases from #197's review,
  COMPAT rows for what #197 left, and `readRun` naming a damaged input. Leftovers: P2-CF-21.
- **Main is red on a flaky gem test:** `test_signal_pump_never_outlives_a_render` failed again on
  bfff880b (`ruby (4.0)`; `native-gems (x86_64-linux)` one run earlier). Every other finished job
  was green. P2-PKG-12 fixes the test; it goes to the packaging engineer right after #200's fixes.
- **Merged 16 Nov 13:30:** #200 Q-PKG-03 with Q-PKG-04, approved at da6108ed after one block.
  Printer-safe output resolves print media (fulgur 0.40 lays out as `screen` and ignores
  `<style media>`): on the ten matrix pages Chromium prints the output pixel for pixel as the
  page, and fulgur's labels off Chromium go from 53 to 17. Pages with Japanese text get
  `text-autospace: no-autospace`, Chromium 153's own initial value; Raikiri then passes the five
  Japanese chart pages rendered as pages. The block: three cases where Chromium printed the
  output differently. The orchestrator took the strict gate (DECISIONS): media is resolved only
  when all of the page's CSS was read and nothing shows or reads what is rewritten.
  **The cost:** a page with a stylesheet `<link>` surimono wasn't given (a typical Rails layout
  without `resources:`), an `@import`, or an unknown at-rule gets no resolution and prints on
  fulgur without its print rules. Q-PKG-06 (Rails assets as resources), Q-PKG-07 (`@import`)
  and Q-PKG-08 (narrower gate) win that back; Q-CF-04 regenerates the evidence. Upstream draft
  for Kay: `docs/upstream/fulgur-print-media-0.40.md`.
- **Merged 16 Nov 13:50:** #202 P2-PKG-12, approved at the first review: the gem test that made
  main red twice compared a thread count while an earlier test's killed ticker thread was still
  ending. It now compares the threads, and the tickers are joined. The gem leaks nothing.
  Leftovers: P2-PKG-13. The full run on this merge was green on every job seen (all four Ruby
  jobs and the native gems; ASan was still running at 14:30).
- **Merged 16 Nov 15:40, one push:** #203 Q-PKG-06 (approved after one block) and #204 Q-CF-04
  with P2-CF-21 (approved at the first review).
  - #203: `require "surimono/rails"`, then `renderer.render_page(html, **Surimono::Rails.assets)`
    loads what `stylesheet_link_tag` and `javascript_include_tag` write (Propshaft and Sprockets,
    asset host, sub-path, `public/`), so a Rails page's sheets are inlined and #200 reaches it.
    Built as a file server for hostile input; the block was a page holding 2.1 GiB through
    query-string variants of one file (now one copy a file, 64 MiB and 1,000 paths a loader).
    Not measured: a Tailwind build's at-rules (the tailwindcss binary was refused by the
    session's permission check; Q-PKG-09). Not served: the importmap default (P2-RT-12).
  - #204: after #200 only two checkpoint-3 outputs changed, no PDF, score or image; Raikiri
    passes 11 of 11 island pages through the page path (6 of 11 from `render_islands`); COMPAT
    has a print-media section; 30 neutrality cases; `reference.sh` fails if Chromium's
    `text-autospace` default changes.
- **Main was green at 26274f65** (the #203 and #204 merge) on all 19 jobs, ASan and the soak
  included. The reference job held 30 of 30 neutrality cases on GitHub's runner, so the
  references made on the fleet machine are good there; the gem's Rails tests passed on Ruby 3.2
  to 4.0 and in the four native gems.
- **Merged 16 Nov 17:10:** #205 P2-DX-07 (approved after one block, a changelog sentence): the
  Rails guide has "Your app's own stylesheets and scripts" (`Surimono::Rails.assets`), print
  media and "the output is for printing" in the printer-safe section, the checkpoint-3 steps
  with `--rails` (run in a real Rails 8.1 app by the author and by the reviewer), Grover's
  `emulate_media` rows, and CHANGELOG entries for #197, #200 and #203.
- **Found by the docs work, high (Q-PKG-10):** the added printer-safe `<style>` (the `<svg>`
  sizes, border colour, `text-autospace`) is left out of a page with non-ASCII text and no
  early `<meta charset>`, and the layout Rails 8.1 generates has none: a default Rails page
  with Japanese text gets none of those rules. The guides give the workaround
  (`<meta charset="utf-8">` first in `<head>`); the fix is next.
- **Decided 16 Nov (TASKS P2-RT-12):** module scripts and import maps get a spike. They don't
  run today, and a default Rails 7 or 8 app writes all its JavaScript that way.
- **Merged 16 Nov 18:45:** #206, the design for module scripts and import maps
  (`crates/core/MODULES.md`), approved after one block. The spike's prototype ran a stock Rails 8
  importmap page (Turbo, Stimulus) and a Vite-style page inside the sandbox limits; the plan is
  eleven steps, about 70 agent-hours to one flip, with everything hidden until then
  (P2-MOD-01 to 11; five DECISIONS lines of 16 Nov).
- **Blocked on Kay (asked 16 Nov 18:10): the engine step, P2-MOD-01.** The spike and its review
  found defects in the vendored engine's module code. Nothing on main can reach them (no module
  loader, nothing compiles a module; reviewed). An agent working on reproducers for them was
  stopped by the platform's safeguards (`[cyber]`), so the orchestrator did not have that work
  done another way. The engine fix and audit, and the upstream report in its filing form, wait
  for Kay's choice: the Cyber Verification Program, doing the two patches by hand from the spike
  branch, or parking modules until upstream fixes it. No module loader is installed before
  P2-MOD-01 lands. Module work that needs no engine change can go on: P2-MOD-06 (the WPT list
  and baseline), the `page_url` part of P2-MOD-05, P2-DOM-20 (globals).
- **Merged 16 Nov 20:55:** #207 Q-PKG-10, approved at a5e27a4f after one block and a delta review
  (90 page pairs loaded four ways in two locales, none decodes or prints differently). A
  Japanese Rails page with no `<meta charset>` now gets the added sheet. A `<meta>` counts only
  as Chromium's prescan takes it; a late meta or an ESC character refuses every rewrite, on ASCII
  pages too. One promise is narrower and the orchestrator accepted it (DECISIONS): served as
  plain `text/html` with no charset and no meta, a page is mojibake in Chromium anyway and the
  output may be a different mojibake. Leftovers: a doc wording fix (in Q-PKG-08), the guides
  (P2-DX-08), the gate cases (Q-CF-06).
- **Main at d6c4ea97 (the #206 merge): 17 of 18 jobs green;** `test (macos-15)` was cancelled by
  GitHub ("The job was not acquired by Runner of type hosted", macOS arm64 capacity), not by a
  test. #206 added one design document, and macOS was green one commit earlier.
- **Merged 16 Nov 22:10:** #208 P2-DOM-19, approved at the first review at 7e4bd89d (main with
  #207 merged in, CI green there): a script that a script inserts runs. Inline ones run inside
  the insertion; fetched ones go through the page's loader and run in the order asked, whatever
  the loader's speed. 51 probe pages equal Chromium 153 except annotated departures (the
  reviewer re-ran them); dom/nodes 14,182 of 15,279 and domparsing 567 of 909 (15 subtests
  gained, none lost); the real-world pages are byte-identical; hostile pages end in typed errors;
  the soaks are flat. Four DECISIONS lines, one of them a logged conflict where WPT and Chromium
  win over the DOM text (preparing a script on child removal).
- **Merged 17 Nov 00:27:** #210 P2-DOM-21, approved at the first review at 53f1d2a4. The cost
  #208 added to every native DOM call is gone: natives are called as a method on a private
  record (getter 652 / 1,072 / 694 ns before #208 / with #208 / now, the reviewer's medians;
  the 2M-call page 4.95 / 5.73 / 4.79 s). Page script found no way to that record.
  `bench/call-cost/` measures it from now on. Also: a fetch round abandons only when it held no
  wait of its own; fetches past the cap fail in the order asked; `page_soak` loads inserted
  `src` scripts; a `<script>` left open at the end of the page never runs (the spec; Chromium
  runs it after a child is appended). Three DECISIONS lines of 17 Nov.
- **In review, blocked twice:** #209 Q-PKG-08 (the narrower print-media gate; fulgur's labels off
  Chromium on the matrix 17 to 11). Round one: 12 of the reviewer's 164 page pairs differed (a
  memory blow-up on nested `&`, an SVG `<style title>`, a `<link type>` of a vertical tab), and
  seven of them differ **on main too, since #200**: at the top level of a sheet and in `@media`,
  `@layer`, `@supports` the reader takes `--x: {}` as a declaration and swallows the next rule,
  which Chromium applies, so the output can show a rewritten `<style>`. Round two: the `&` bound
  was per rule and sibling rules multiplied it (2.8 GB from 480 KB of CSS); `--x: {}` in group
  rules inside `@scope` and a bare `--` still differ. The orchestrator's decisions: subjects are
  shared, not copied, with one budget per sheet in bytes; and wherever a context wasn't measured
  in Chromium the rules reader takes both readings and keeps the rules of either, while the
  media reader edits only where both agree. The fix for main rides in #209.
- **Machine fault, asked Kay 16 Nov 23:40:** `/dev/null` on the fleet machine is a regular file
  (cause unknown; nothing in the repo's scripts writes a file there). Cargo's `rustc` probe
  reads it and fails at random with an unrelated compile error, and cargo caches the failure;
  local `wci.sh` runs stop at random steps. The orchestrator's repair (recreate the device node)
  was refused by the session's permission check and was not worked around. Until Kay allows it
  or the container restarts: `wcargo.sh` and `wci.sh` turn cargo's probe cache off while
  `/dev/null` isn't a device, agents retry a probe failure, and GitHub CI is the gate.
- **Merged 17 Nov 01:48:** #211 P2-DX-08 with P2-DX-09, approved after one block (three
  sentences). The guides no longer give the `<meta charset>` workaround and say where a page is
  left as it was; README and guides say a script a script inserts runs and loads through the
  same loader, in the order asked, while the page runs; CHANGELOG has #207, #208 and #210. The
  checkpoint-3 steps were read start to finish by the reviewer: a default Rails layout gets the
  added sheet.
- **Merged 17 Nov 02:47:** #212 P2-CF-22, approved at the first review. WPT on main after #208
  and #210, confirmed by the reviewer's own run: timers 31/34, dom/nodes 14,182/15,279,
  dom/events 566/748, domparsing 567/909; 15 subtests gained, none lost. COMPAT lost the two
  "doesn't run" rows and gained rows for the order of fetched scripts, the 33-deep limit, the
  unclosed `<script>`, members' `toString()` and getter names, and a paragraph for the one
  conflict where WPT and Chromium won over the DOM text. A page whose script sets a
  `<style>`'s title prints differently from its output in Chromium: a documented limit
  (DECISIONS 17 Nov), our DOM equals Chromium's.
- **Merged 17 Nov 03:08:** #209 Q-PKG-08, approved at 9de81a60 after three blocks and three
  delta reviews. Print media is now resolved also when the only unread CSS is CSS Chromium
  never applies in print; nested rules, `@keyframes`, `@starting-style` and three newer at-rules
  no longer switch the pass off. fulgur's labels off Chromium on the matrix: 53 with no
  rewrite, 17 before, 11 now. **It also closes the hole on main since #200** (`--x: {}` in a
  list of rules swallowed the next rule, so Chromium could print the output differently from
  the page): the rules reader now takes every reading, the media reader only measured ones.
  A page's `&` copies are bounded per rule and per page. 469 page pairs printed in Chromium
  between engineer and reviewer, none differing except the `<style title>` limit of #212.
  Four DECISIONS lines of 17 Nov.
- **Main was green at 647bbbce** (the #209 merge) on all 18 jobs, macOS, ASan and the soak
  included.
- **Merged 17 Nov 06:02:** #213 Q-CF-06 with Q-CF-05, approved after two blocks, both about what
  a case says it guards. The neutrality gate has 78 cases (was 30): ten for the charset
  condition, each loaded with a UTF-8 header, from a file and as plain `text/html`, and 38 for
  the print-media gate, including every page a reviewer found differing in #209. Six mutants of
  the CLI were run against them by the reviewer; `fixtures/README.md` lists the four to run
  when the gate changes. A case whose `printer_safe` field disagrees with the run now fails it.
  The evidence after #209 reproduced unchanged (checkpoint-3 hashes, the printer matrix).
  **The 48 new references were made on the fleet machine:** the first `reference` run on main
  confirms them (Q-CF-07).
- **In review:** #214 P2-DOM-20 part one (`matchMedia`, `requestIdleCallback`,
  `CSS.escape`/`supports`, `crypto.getRandomValues`/`randomUUID`; about 3,700 lines with a
  change to the core event loop), head fb8683fd, a fresh reviewer since 05:30.
- **Found by #214: pages see a 0 by 0 window.** `innerWidth` and `innerHeight` are 0 on main
  under every layout policy, and `matchMedia` answers consistently, so a page that picks its
  layout by a width query takes its narrowest branch. P2-DOM-23 gives the window a size; the
  default is the orchestrator's to pick unless Kay says otherwise (asked 17 Nov 05:30).
- **Running:** #214's review. Free for a second agent: P2-DOM-23 waits for #214; next is
  Q-PKG-07.
- **Next, at most two agents:** Q-PKG-07 (`@import` through the loader); P2-DOM-23 (window
  size) after #214; P2-MOD-06; the `page_url` part of P2-MOD-05; P2-DOM-20 part two
  (`Headers`, `Request`, `Response`, `FormData`, a `fetch` that rejects); Q-CF-07, P2-DOM-22,
  P2-PKG-14, P2-DX-10, P2-ORC-05, Q-PKG-11, Q-PKG-09, E3-R7, P2-PKG-13; the checkpoint-3
  message (P2-ORC-04) for Sun 22 Nov; then the list below.
- **For Sunday's digest (Kay may overturn):** media features are left for the printer
  (DECISIONS 16 Nov); the strict print-media gate and its cost; module scripts (the plan, and
  the engine step that waits for him); `Surimono::Rails` as new public gem API; `url:` to come.
  Also: the charset promise for pages served as plain `text/html` with no charset (#207); the
  Tailwind binary run refused by a permission check (not worked around).
  Also: WPT and Chromium over the DOM text for scripts on child removal (#208); the hole in
  the print promise on main from #200 until #209 merged (16 Nov 13:30 to 17 Nov 03:08); the
  `/dev/null` repair refused; the `<style title>` limit (#212).
- The sent digest of Sun 15 Nov is in the session; the next is Sun 22 Nov with checkpoint 3.
- **Private, for Kay:** one more upstream finding from #192's review, in the Claude project
  (`claude/private-upstream-findings-2026-11-15.md`) and `.private-tmp/review-192.md`.
- At most two agents at a time (DECISIONS 15 Nov): the usage limit stopped the fleet three times
  in a day.
- Clean /home/claude/target only while holding the build lock (`flock` on
  `/home/claude/target/.fleet-build-lock`): a cleanup at 00:35 broke a running gate.
- Finished worktrees were removed on 14 Nov (disk was full: 240 MB free, now about 6 GB); the
  branches stay on GitHub.
- Kay's queue: report the private findings (the files in the Claude project, the newest of 2 Dec, which first needs his read of that project's reporting policy; the 13 Nov one has
  the slow fulgur pages and Raikiri's numbers on them); turn the scheduled resume task back on
  (and set it to Opus 5.5) if he wants night work.
- Standing permissions from Kay (11 Nov): merges on green CI at the exact head plus a fresh
  review; third-party printers on the fleet machine; history rewrite to his GitHub noreply
  address at a time the orchestrator picks (Q-ORC-03, when no PR is open); branches stay.

Next session, first: `ls -la /dev/null` (it must be a character device; a regular file means
local builds are unreliable); `scripts/fleet/ci-status.sh $(git rev-parse origin/main)` and
read the full run on the #232 merge: `linux-extra (asan)` is red on
`script_sheets::many_links_cost_the_scripts_little` until its small fix merges (if no pull
request for it is open, write it: the time scale back on that test's limit); a `linux`
failure in `layout_time.rs` "after the warm-up's limit" is the known 150 ms recovery check,
P2-DOM-28; anything else red is new. Then the open pull requests, each merged on
`REVIEW: APPROVE` at a green head that contains main: #230 (the printer-safe deadline fault
and the second pass's; its DECISIONS lines are in
`/home/claude/evidence/orc-pending-docs.md`) and #234 (P2-DOM-32; lines in
`/home/claude/evidence/p2-dom-32/orc-decisions-8cc2b3e8.md`). Don't
run tests that stop processes (SIGSTOP) until the restarts of 3 Dec are understood. Check
whether Kay answered (checkpoint-3 results, the scheduled task, the window size, P2-MOD-01).
Then Q-PKG-18, Q-PKG-16, P2-DOM-30, P2-DOM-34, P2-DOM-28, P2-RT-14, P2-DOM-29, P2-DOM-31, P2-RT-15, P2-RT-16, P2-DOM-35, then
Q-ORC-03 (history rewrite) in the first moment with no task branch in flight; then by value:
Q-PKG-07, P2-MOD-06, P2-MOD-05 (`page_url`), P2-DOM-20, Q-CF-05, Q-PKG-09, E3-R7, P2-PKG-13, P2-DOM-18, P2-CF-09, P2-PKG-05, P2-DOM-15 (the 757 URL hosts), P2-DOM-14, P2-DOM-11,
P2-DOM-10, Q-PKG-05, Q-CF-03 part 2, Q-GFX-04, P2-CF-08, P2-CF-11 to 13, P2-RT-11, P2-PKG-06,
P2-PKG-07, P2-PKG-10, P2-ORC-03, E3-R6. Push docs to main once per round, not per merge.
The next digest is Sun 6 Dec 20:00; checkpoint 3 waits for Kay's results.

## Earlier (Fri 13 Nov 2026, 22:35)

Session cse_011c8hfpYaknCZDyxDjnJSQG holds the fleet (Kay, 11 Nov: full authority; directive: it
works, prints on par with Chrome-based tools, faster, less memory). **Agents run on Opus 5.5 from
13 Nov 22:22** (Kay switched the session after the Fable limit). Nothing ran from 12 Nov ~15:30 to
13 Nov 22:22: every Fable agent stopped on the limit and the scheduled resume task is paused.

- **Main is green** at c8d13990 (every full.yml job).
- **Merged 14 Nov ~00:15:** #181 P2-DOM-08 (the selector cut that corrupted printed sheets) and
  #183 Q-CF-03 part 1 (Raikiri measured). #180 is blocked again on two new classes (author agent fixing).
- (22:35) Open PRs, all green on CI, all in fresh review (Opus reviewers started 22:30):
  #179 E3-00 at 37da987c (second round), #180 Q-PKG-02 at 7e363895 (second round, the
  187-page Chrome harness again), #181 P2-DOM-08 at d8efcdd2, #183 Q-CF-03 part 1 at dc2bc53e.
- **Running:** the three reviewers (one covers #181 and #183) and the DOM agent finishing
  P2-DOM-09 from WIP 5b6f202d (saved by the orchestrator from its worktree).
- Not restarted yet: Q-CF-03 part 2 (ironpress, rustyprint, forme-ruby).
- Standing permissions from Kay (11 Nov): merges on green CI at the exact head plus a fresh
  review; third-party printers on the fleet machine; history rewrite to his GitHub noreply
  address at a time the orchestrator picks (Q-ORC-03, when no PR is open); branches stay.
- Kay's queue: report the private findings upstream (three files in the Claude project) and
  file the docs/upstream drafts; turn the scheduled resume task back on (and set it to Opus 5.5)
  if he wants night work.

Next session, first: `scripts/fleet/ci-status.sh $(git rev-parse origin/main)`. A new session
can't resume this session's agents: continue each task from its pushed branch. Then: merge what
the reviews approve (local merge commits by the fleet identity; squash where a branch's history
must not reach main); hand blockers to new author agents. Then by value: E3-0R, Q-PKG-04,
Q-PKG-03, P2-CF-09, P2-PKG-05, Q-CF-03 part 2, E3-01c, Q-GFX-04, Q-GFX-03, Q-CF-02, P2-CF-07,
P2-CF-08, P2-CF-11, P2-RT-11, P2-DX-05, P2-ORC-03, and Q-ORC-03 when no PR is open.
Digest Sun 15 Nov 20:00 JST.

## Earlier (Thu 12 Nov 2026, 15:20)

Session cse_011c8hfpYaknCZDyxDjnJSQG holds the fleet (Kay, 11 Nov: full authority; directive: it
works, prints on par with Chrome-based tools, faster, less memory). Every agent runs on Fable 5.2.
The usage limit has stopped the agents six times; the scheduled resume task is paused (by its
owner), so work restarts only when Kay writes. Agents push early.

- **Main is green** at 4cf95afb (every full.yml job, nightly-extra included, after #182).
- **Raikiri result (Q-CF-03 part 1, #183):** fulgur's next layout engine passes 5 of 6
  real-world pages (stock fulgur: 2) and 8 of 13 gap reproducers (2), fails the five Japanese
  island pages on Japanese-Latin spacing, and costs about 5 ms and 7 MB more per page at the
  median. It has no Parley. Printer decision in DECISIONS (12 Nov): no Blitz-side patches,
  Raikiri tracked and spiked as a layout engine (E3-0R).
- **Open PRs:** #179 E3-00 (re-review running, head 37da987c), #181 P2-DOM-08 (review running,
  head d8efcdd2), #180 Q-PKG-02 (author fixing the review's five blockers; pushed 93f2d750 so
  far), #183 Q-CF-03 part 1 (head dc2bc53e, needs a fresh review).
- Running: reviewers of #179 and #181; PKG agent (#180); CF agent (Q-CF-03 part 2: ironpress,
  rustyprint, forme-ruby); DOM agent (P2-DOM-09: `el.hidden`, `document.body =`, an audit of
  setters that silently do nothing).
- Standing permissions from Kay (11 Nov): merges on green CI at the exact head plus a fresh
  review; third-party printers on the fleet machine; history rewrite to his GitHub noreply
  address at a time the orchestrator picks (Q-ORC-03, when no PR is open); branches stay.
- Kay's queue: report the private findings upstream (three files in the Claude project) and
  file the docs/upstream drafts; turn the scheduled resume task back on if he wants night work.

Next session, first: `scripts/fleet/ci-status.sh $(git rev-parse origin/main)`. A new session
can't resume this session's agents: continue each task from its pushed branch or its worktree
under /home/claude/wt/. Then: collect or redo the reviews of #179, #181, #180 (after its
author's push) and #183; merge on green plus approval as local merge commits by the fleet
identity; tool-touching PRs also need their tool tests run from a clean checkout. Then by value:
E3-0R (Raikiri behind the seam), Q-PKG-04 (Japanese spacing for Raikiri), Q-PKG-03 (print
media), P2-CF-09 (Chrome-equivalence check in CI), P2-PKG-05, E3-01c, Q-GFX-04, Q-GFX-03,
Q-CF-02, P2-CF-07, P2-CF-08, P2-CF-11, P2-RT-11, P2-DX-05, P2-ORC-03, and Q-ORC-03 at a
moment with no open PR. Checkpoint-3 evidence by Sun 15 Nov; digest Sun 15 Nov 20:00 JST.

## Earlier (Thu 12 Nov 2026, 07:40)

Session cse_011c8hfpYaknCZDyxDjnJSQG holds the fleet (Kay, 11 Nov: full authority; directive: it
works, prints on par with Chrome-based tools, faster, less memory). Every agent runs on Fable 5.2.
Nothing ran from 21:40 on 11 Nov to 07:25 on 12 Nov: the usage limit stopped the agents and the
scheduled resume task is paused (not by the fleet). Kay said "continue" at 07:25.

- 08:20: #182 (P2-CF-10) merged: the nightly ran the tool tests before it installed poppler.
  The run on this push shows whether `nightly-extra` is green again; read it before the next merge.
- (07:40) **Main was red** at d4f30d14 in one job, `linux-extra (nightly-extra)`: two tests of
  fixtures/tools/test/printers.test.mjs from #177 fail on the GitHub runner. Every other job is
  green, including arm64, ASan and soak on the merged #178. P2-CF-10 (CF agent) is on it, first.
- **Standing permissions from Kay (11 Nov 21:22 and 21:27):** merges on green CI at the exact
  head plus a fresh review; third-party printers on the fleet machine for comparison; history
  rewrite to his GitHub noreply address at a time the orchestrator picks (Q-ORC-03); merged
  branches are not deleted.
- **Open PRs:** #179 E3-00 (blocked by review; fixes pushed at 439a48d8, to be rebased on main
  and re-reviewed), #180 Q-PKG-02 (blocked by review; fixes in progress in wt/q-pkg-02).
- Running: CF agent (P2-CF-10, then Q-CF-03 Raikiri and other printers), PKG agent (#180),
  DOM agent (#179 rebase, then P2-DOM-08: branch p2-dom-08 has one local commit).
- Kay's queue: report the private findings upstream (three files in the Claude project) and
  file the docs/upstream drafts; turn the scheduled resume task back on if he wants night work.

Next session, first: `scripts/fleet/ci-status.sh $(git rev-parse origin/main)`; main must be
green before any other merge (P2-CF-10's PR is the exception: it is the fix). A new session
can't resume this session's agents: continue each task from its pushed branch or its worktree
under /home/claude/wt/. Then fresh reviews of #179, #180, P2-CF-10 and P2-DOM-08; merge as
local merge commits by the fleet identity. Then by value for the directive: E3-01a (canvas and
svg sizes), Q-PKG-03 (print media), P2-CF-09 (Chrome-equivalence check in CI), P2-PKG-05,
Q-ORC-01's decision on printer patches after Q-CF-03, Q-GFX-03, Q-CF-02, P2-CF-07, P2-CF-08,
Q-GFX-02, P2-RT-11, P2-DX-05, P2-ORC-03, and Q-ORC-03 at a moment with no open PR.
Checkpoint-3 evidence by Sun 15 Nov; digest Sun 15 Nov 20:00 JST.

## Earlier (Wed 11 Nov 2026, 21:35)

Session cse_011c8hfpYaknCZDyxDjnJSQG holds the fleet (Kay, 10:52: full authority; directive: it
works, prints on par with Chrome-based tools, faster, less memory). Every agent runs on Fable 5.2.

- **Kay's answers at 21:22:** merges allowed (green CI at the exact head plus a fresh review);
  third-party printers may be installed on the fleet machine for comparison; rewrite main's
  history to replace his work address with his gmail (Q-ORC-03, waits for his confirmation of
  the address and a moment with no open PR).
- **Merged 21:30:** #174, #175, #178 (merge commits), #176, #177 (squashes). Read full.yml on
  the pushed head before the next merge. P2-RT-10 stays on watch for a week of nightlies.
- **Open PRs, both blocked by review, authors fixing:** #179 E3-00 layout prototype (sheets must
  be screened before the style engine; one expectation from our own output; wording to make
  neutral), #180 Q-PKG-02 printer-safe output (26 of 187 pages differ in Chrome: shadow DOM,
  `-webkit-border-*`, bidi, ruby; one loop without a deadline check). P2-DOM-08 (selector cut
  in sheet.rs, a print-corrupting bug on main) follows on its own branch from the DOM agent.
- Running: DOM agent (#179 fixes, then P2-DOM-08), PKG agent (#180 fixes), CF agent (Q-CF-03).
- Kay's queue: confirm the gmail address for the rewrite; report the private findings upstream
  (5 Nov file and the two 11 Nov files in the Claude project) and file the docs/upstream drafts.

Next session, first: `scripts/fleet/ci-status.sh $(git rev-parse origin/main)`; a red main comes
before everything. Then: fresh reviews of #179 and #180 once their authors push (new sessions
can't resume this session's agents: continue from the pushed branches). Merge on green plus
approval, as local merge commits by the fleet identity (squash where a branch's history must
not reach main). Then by value for the directive: E3-01a (canvas and svg sizes), Q-PKG-03
(print media), P2-CF-09 (Chrome-equivalence check in CI), Q-ORC-01's decision on printer
patches after Q-CF-03, Q-GFX-03, Q-CF-02, P2-CF-07, P2-CF-08, Q-GFX-02, P2-RT-11, P2-DX-05,
P2-ORC-03. Push docs to main once per round. Checkpoint-3 evidence by Sun 15 Nov; digest Sun
15 Nov 20:00 JST.

## Earlier (Wed 11 Nov 2026, 20:45)

Session cse_011c8hfpYaknCZDyxDjnJSQG holds the fleet (Kay, 10:52: full authority; directive: it
works, prints on par with Chrome-based tools, faster, less memory). Every agent runs on Fable 5.2.
The usage limit has stopped the agents three times today; they are resumed in place each time.

- **Main is green** at 08944100, the second full.yml in a row with every job green.
- **Merges wait for Kay's explicit OK in this session.** Approved with green CI on the exact head:
  #174 (d627c628), #175 (0d7494ad), #176 (b1c2ed91, squash), #177 (a139b2c6, squash),
  #178 (4e3b8b3b). After merging #176: "five of the eight sizes" is seven
  (docs/upstream/fulgur-layout-gaps-0.40.md:129).
- Running: Q-PKG-02 printer-safe output (branch q-pkg-02 pushed, 3 commits, PR not open yet);
  #179 E3-00 cleanup (cost note made private, `<ol start=0>`), then a fresh review.
- **Blocked on Kay:** merges; installing and running third-party printers on the fleet machine
  (`fulgur-raikiri` for Q-CF-03, ironpress, rustyprint, forme); his work email as author of 167
  public merge commits; filing docs/upstream drafts and the private findings (5 Nov and 11 Nov
  files in the Claude project).
- Results today: fulgur 0.41.0 prints exactly as 0.40.0 (#177); every print gap root-caused
  (#176); real layout works behind an internal switch (#179: 1.5 ms per layout at 100 nodes,
  70 ms at 10,000, 3 to 6 KiB per node held); a real race in the time limit fixed (#178).
  New print gaps from #179: `@media print` never applies in fulgur, `line-height: normal`
  is 1.2, replaced elements aren't sized by attributes (Q-PKG-03, Q-GFX-03, E3-01a).

Next session, first: `scripts/fleet/ci-status.sh $(git rev-parse origin/main)`. Then: if Kay has
allowed merges, merge the five approved PRs (heads above; re-check each head and its CI first;
#176 and #177 by squash), then P2-ORC-03. Review #179 and Q-PKG-02's PR with fresh reviewers.
Then by value for the directive: E3-01a (canvas and svg sizes), Q-PKG-03 (print media),
Q-ORC-01's decision on printer patches (needs Q-CF-03 if Kay allows it), Q-GFX-03, Q-CF-02,
P2-CF-07, P2-CF-08, Q-GFX-02, P2-RT-11, P2-DX-05. A new session can't resume this session's
agents: continue each task from its pushed branch with a new agent, never from scratch. Push
docs to main once per round. Checkpoint-3 evidence by Sun 15 Nov; digest Sun 15 Nov 20:00 JST.

## Earlier (Wed 11 Nov 2026, 19:45)

Session cse_011c8hfpYaknCZDyxDjnJSQG holds the fleet (Kay, 10:52: full authority; directive: it
works, prints on par with Chrome-based tools, faster, less memory). Every agent runs on Fable 5.2.
The usage limit stopped all agents twice (11:40 to 14:10, about 15:10 to 19:10); they were resumed
in place each time.

- **Main is green** at ef2eaa30 (every full.yml job). The two failures at 3b4303ae (arm64
  `forks_never_hang`, ASan time limit) did not repeat on the same code; P2-RT-10 is still finding
  the cause (branch p2-rt-10, 2 commits: a deadline reported before its flag was up; the stress
  run now says why a child failed).
- **Merges wait for Kay's explicit OK in this session** (the safety check refuses them). Approved
  and green: #174 (d627c628), #175 (0d7494ad). Approved, CI to confirm: #176 (b1c2ed91, squash).
  Blocked by review, author fixing: #177 (q-cf-01).
- Running: Q-PKG-02 printer-safe output (wt/q-pkg-02, uncommitted work), E3-00 layout spike
  (wt/e3-00, 3 commits; private Blitz panic notes in .private-tmp/), P2-RT-10, #177 fixes.
- Findings today: fulgur 0.41.0 prints exactly as 0.40.0; every print gap is root-caused
  (docs/upstream, #176); workarounds alone pass d3-charts and noscript-message on stock fulgur;
  fulgur's maintainer is building a replacement layout engine (Raikiri).
- Kay's queue: allow merges; may the fleet install other printers (ironpress, rustyprint, forme);
  his work email is the author of 167 public merge commits (GitHub "Keep my email addresses
  private"; history needs a force-push only he can order); file docs/upstream drafts and the
  private findings.

Next session, first: `scripts/fleet/ci-status.sh $(git rev-parse origin/main)`. Then, if the
agents above are not running (a new session can't resume them): continue each task from its pushed
branch or worktree under /home/claude/wt/ with a new agent, never from scratch. After their
reports: fresh reviews, Q-ORC-01's decision (which printer fixes we carry), then Q-CF-03, Q-CF-02,
P2-CF-07, P2-CF-08, Q-GFX-02, P2-DX-05. Push docs to main once per round: every push restarts
full.yml. Checkpoint-3 evidence by Sun 15 Nov; digest Sun 15 Nov 20:00 JST.

## Earlier (Wed 11 Nov 2026, 11:10)

**Kay handed the fleet to session cse_011c8hfpYaknCZDyxDjnJSQG at 10:52 with full authority and one
directive: make it work, print on par with Chrome-based tools in quality, be faster and use less
memory** (DECISIONS 2026-11-11). Hard stops are unchanged.

- Done since 7 Nov (all merged on 11 Nov, 07:40 to 10:49): #166 P2-DOM-07, #167 P2-CF-06, #168 P2-GFX-01, #169 P2-PKG-04,
  #170 E2-11 musl gems, #171 P2-RT-07 (engine patch level 10), #172 P2-RT-09, #173 P2-DX-03.
  No commits between 7 Nov 01:59 and 11 Nov 04:32.
- Phase 2 targets, all met at 22153052 (COMPAT.md): timers 91.2%, dom/nodes 92.8%, dom/events and
  domparsing above target. Real-world pages: DOM equal to Chrome's; print 2 of 6, the other 4 fail
  in fulgur 0.40.0 alone (fixtures/checkpoint-3/NOTES.md).
- In progress: #174 P2-DX-04 in review. Quality track started: Q-CF-01 printer matrix (CF),
  Q-GFX-01 print-gap root causes (GFX), E3-00 layout design spike (DOM).
- Main 5a3aa25f: full.yml and ci.yml were running at 11:00; read them before the next merge.
- 11:35: Q-GFX-01 back (#176, needs review): every print gap root-caused; fulgur 0.41.0 fixes none;
  workarounds on our side alone make 4 of 6 real-world pages pass. Q-PKG-02 (printer-safe output)
  and Q-ORC-02 (fulgur's second layout backend, raikiri) started.
- 11:50: the Fable 5.2 usage limit stopped the agents (resets 14:10 JST). Their work is in their
  worktrees under /home/claude/wt/ and their branches: q-cf-01 (fulgur 0.40 vs newest; was at its
  tests), q-pkg-02 (printer-safe output), e3-00 (layout spike), and the review of #176. This session
  resumes them at 14:13; a new session that finds them stopped starts the same task ids again from
  the pushed branches (list remote branches first).
- 14:20: limit reset; the four agents were resumed in place (same worktrees). **Main is red** in
  full.yml at 3b4303ae (docs-only commit): `test (ubuntu-24.04-arm)` on core's `forks_never_hang`
  (1 child of 3000 failed, none hung; the job passed on 90427b9e) and `linux-extra (asan)` on
  `limits_are_typed_and_the_renderer_carries_on` (time limit). P2-RT-10 (RT) is on both.
  Every push to main cancels the running full.yml: batch docs pushes, one per merge round.
- Open PRs: #174 (approved, green), #175 P2-ORC-02 root pins (from the previous session; needs a
  fresh review), #176 (in review).
- **Blocked on Kay: merges.** The session's safety check refuses fleet merges until he allows them
  in this session. Waiting: #174 (approved, green), #176 (in review). Kay's queue (no deadline): file the docs/upstream drafts and the private
  findings; confirm the employer open-source check.

Next session, first: `scripts/fleet/ci-status.sh $(git rev-parse origin/main)`; fix a red main before
anything else. Then merge #174 if approved; collect Q-CF-01, Q-GFX-01 and E3-00 reports and write
Q-ORC-01's decision; start Q-CF-02 (page-path benchmark) and Q-PKG-01's design. Leftovers after that:
P2-ORC-02 root pins, P2-PKG-01, E2-14, P2-DOM-06, E2-10. Checkpoint-3 evidence ready by Sun 15 Nov;
digest Sun 15 Nov 20:00 JST.

## Earlier (Sat 7 Nov 2026, 01:30)

Session cse_011c8hfpRCVhwbjSCxu8U5UF holds the fleet. Merged since 23:00: #159 #162 #163 #164 #165. No PR is open. Phase 2's SPEC targets are met on our baseline (COMPAT.md at e879ec95): timers 91.2%, dom/nodes 92.8%, dom/events 75.7% (66.7% on wpt.fyi's count of 848: state both at checkpoint 3), domparsing 61.6%. Real-world pages: DOM 5 of 5 equal Chrome; print 2 of 6 pass, the other 4 equal fulgur printing Chrome's own DOM.

Next session, first: read full.yml on main (ruby and native-gems were red on about.toml until #159; ASan on time scales). Then in order: P2-CF-06 (rerun traversal and css/cssom, README WPT numbers via Docs), P2-DOM-07, P2-ORC-02 root pins, P2-RT-07 libm, E2-11 musl gems (third to cut), the follow-up ASan test that forks with the parent idle. Prepare the checkpoint-3 message (Sun 22 Nov 11:00) from docs/guide/checkpoint-3.md, COMPAT, fixtures/checkpoint-3, soak and determinism results. Digest due Sun 8 Nov 20:00 JST.

## Earlier (Thu 5 Nov 2026, 11:45)

Session cse_011c8hfoqJ45246YxjoyFzH7 holds the fleet. Merged today: #97 #125 #126 #127 #128 #129 (engine patch level 9). Open: #104 (needs limit errors from promises, via #127), #105 (delta approved; contains #104), #123 (WPT, approved; base e2-04b).

## Earlier (Wed 4 Nov 2026, 14:50)

**Main is green**: full.yml passed all 14 jobs at 0e67e98c (ASan leak fixed in #111, macOS flakes in #112,
symbolized ASan in #107). Merge freeze lifted. Also merged: v0.1 README/CHANGELOG (#110, #113) and the
Ruby 3.2 signal fix (#114). **v0.1.0 release PR #38 merged** (915d5cbf; pre-release review approved, 15/15 checks). Kay tags
v0.1.0 and pushes the five gems following docs/RELEASE.md. After #38: phase 2 starts
with MSRV 1.89, then the open phase-2 PRs (#88 #90 #92–#105) and #106.

## Earlier (Wed 4 Nov 2026, 13:05)

**Checkpoint 2 signed off by Kay at 12:57** (all questions approved; see DECISIONS). The live session
(cse_011c8hfp9aeYhQp5RpWyywaN) took the fleet back at 12:58. **Merge freeze until main's full.yml is
green**: linux-extra-asan reports a 1.1 MB leak at exit of the core lib tests (P1-RT-42) and test-macos-14
has timing flakes (P1-RT-43); P1-PKG-17 symbolizes ASan traces in CI. Then: v0.1 release (#38: main merged
in, dry-run, fresh review, merge; Kay tags/publishes), then phase 2 starting with MSRV 1.89 (MSRV 1.89 waits until #38 has merged, so the release docs and dry-run keep saying 1.87).

## Earlier (Wed 4 Nov 2026, 04:40)

Session cse_011c8hfnWG3Q5HtHFaa21vge resumed the fleet after 55 h with no heartbeat. No reply from Kay
to checkpoint 2 visible here (no comments or reviews from him on #38). #82 (P1-DOM-04) and #83 (P1-RT-29)
were merged on Sun evening. main adfe71a7: 13 of 14 full.yml jobs green; asan red (P1-DOM-05, a test's
2 s limit); reference red (P1-CF-30, no browser). Phase-2 internal scaffolding starts now under the
DECISIONS 2026-11-04 rule; nothing public until sign-off. macos-14 still ran on 2 Nov.

## Earlier (Sun 1 Nov 2026, 16:00)

**Phase 1: islands. Checkpoint 2 message sent to Kay at 15:58 JST** (SendUserMessage + push), in session
cse_011c8hfoBxyki5Uo3FJx7LZe. Waiting for his 5 answers: (1) engine distribution (recommend gem + CLI
v0.1, Rust crates held), (2) memory target: a) ≥5× PSS or b) keep 10× + COMPAT gap, (3) MSRV 1.89 at
phase 2, (4) outline labels default OK, (5) publish v0.1? Also asked him to copy docs/ci/*.yml into
.github/workflows before macos-14 retires on 2 Nov. The message covers today's 20:00 digest.

This session merged (each on green ci/linux + a fresh reviewer's APPROVE): #72 (RT-35 macOS preload
flake), #73 + #77 (RT-27 ASan time scale), #74 (DOM-03), #75 + #79 (BUILTIN_RENDERERS), #76 (PKG-01d),
#78 (GFX-06 stylo thread-local leak in a test), #81 (RT-23 regexp per-match polls, engine patch level 4),
#80 (DOM-02 id-handle spike, internal; first review blocked, fixed). main abd31b70: full.yml all 14 jobs
green incl. asan and macos-14. #38 head f0d7091f has main up to abd31b70 (not #80/#81).

### Checkpoint 2 evidence (all on main)
- Fixtures: fixtures/checkpoint-2/index.md (+ NOTES.md). Gate 12/12 islands pass; 34/35 comparisons
  pass; the one fail is vegalite-line-ja printed by fulgur, shape 10.2% vs 10% at the 10 px "6月"
  label (Chrome-printed 4.8%, page 7.3%). Determinism 11/11 byte-identical across processes, TZ and
  locale. Mention: local Chromium differs from CI by 65 px / 38 px on two ECharts fixtures; refs and
  fulgur floor are CI's (NOTES.md). Results predate #63 (no render-path change).
- Hostile: 59 cases, 60 results, all as the manifest expects; no crash, no hang (COMPAT.md).
- Bench (ci-results runs/15b530e0…/bench/grover/bench/summary.md; not committed to bench/):
  Grover ÷ surimono+fulgur Ruby: 2.4× cold / 2.4× warm (2× met); PSS 5.8× / 5.6× (10× not met;
  fulgur alone with Chrome's SVGs is only 8.7×). Rust: 3.0×/2.4×, PSS 8.0×/8.2×. Against
  chrome-headless-shell: 1.8–2.3× time, 3.8–5.2× PSS.
- Release PR #38 (release/v0.1.0, head 715a08f4): dry-run passes except the engine distribution
  (crates.io users get unpatched rquickjs-sys; link fails). Licence files fixed. Source gem and the
  x86_64-linux native gem build and pass. Needs main merged in again before the message.
- Kay decisions (docs/fleet/PENDING_DECISIONS.md "Open for checkpoint 2"): engine distribution
  (recommend v0.1 = gem + CLI from source, Rust crates held; publish the fork under our own names
  later), the 10× memory target (PSS vs summed RSS; fulgur's own floor), MSRV 1.89 at phase 2,
  outline text (labels not selectable), macos-14 retirement → YAML change (docs/ci/), reference.yml
  paths should include crates/gfx/**.

### Open PRs
| PR | Task | State |
|---|---|---|
| #38 | v0.1 release PR | waits for Kay; merge main in again (gets #81) before any merge |
| #84 | P1-RT-18 | ci/linux green, in review |

### Blocked / waiting on Kay
- Checkpoint 2 answers (above). Don't merge #38 or any phase-2 public API without them.

### Next (in order; a resumed session starts here)
1. #104 fix, delta review, merge; #105 merge main, CI, merge.
2. Retarget #123 to main, regenerate COMPAT (command in #123), merge. Then P2-CF-02, E2-13, E2-06/07/08, E2-10 surimono side, E2-12. Checkpoint 3 is Sun 22 Nov 11:00.
3. Sun 8 Nov 20:00 JST: five-line digest to Kay.
4. Each push to main cancels the running full.yml; batch docs commits. Read full.yml on main under Kay's adopted workflows (macos-15).

### Disk
When free space drops under ~5 GB, run `scripts/fleet/prune-target.sh`.

### Branch rule
Never rebase or force-push a pushed branch; fix with new commits; downstream branches merge their parent in. PRs merge with merge commits. The orchestrator may merge main into an approved branch when the result is exactly the mechanical merge.

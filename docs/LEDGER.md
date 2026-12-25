# rusty_rtos_json — the ledger

Every number this package claims, with the run that produced it. A row
without a method is not a number. Counters before clocks; an external oracle
before a self-metric; the method line names the machine, the pinning, the arm
order and the null-arm floor for anything timed.

## Instruction count on rv32 (2026-12-25) — nine veins, nineteen wins

**-32.7 % over the twenty rows** (13,765,098 → 9,270,648), every row down, every
anchor unmoved, and the crate as linked into the bench is 2,816 instructions of
code where it was 2,927.

Method: `bench/rv32-ir/run.sh`. rv32imac, `-O2`, no LTO, rustc 1.98, QEMU
`-icount`, retired instructions from `minstret`, so a count and not a clock: it
does not see flash wait states or a cache. 50 passes a row, inputs behind
`black_box`, an anchor per row folded from every answer. The base is `b7e4060`,
the commit that added the bench. Every commit was built and counted again at
the end, one after the other, and gave the numbers in its message.

| row | before | after | | row | before | after | |
|---|---:|---:|---:|---|---:|---:|---:|
| v_shadow | 246,156 | 164,106 | -33.3 % | q_hits | 2,457,414 | 1,539,014 | -37.4 % |
| v_pretty | 200,056 | 164,856 | -17.6 % | q_misses | 819,914 | 467,414 | -43.0 % |
| v_numbers | 83,306 | 69,256 | -16.9 % | q_bad | 373,314 | 270,114 | -27.6 % |
| v_strings | 113,756 | 62,956 | -44.7 % | q_longkey | 450,064 | 254,114 | -43.5 % |
| v_escapes | 115,706 | 60,756 | -47.5 % | q_array | 908,864 | 374,814 | -58.8 % |
| v_utf8 | 185,060 | 58,360 | -68.5 % | q_records | 746,714 | 526,614 | -29.5 % |
| v_literals | 54,206 | 43,556 | -19.6 % | q_pretty | 1,154,914 | 770,664 | -33.3 % |
| v_deep | 153,956 | 123,306 | -19.9 % | q_deep | 3,826,014 | 2,935,164 | -23.3 % |
| v_records | 117,506 | 83,906 | -28.6 % | i_objects | 708,411 | 483,411 | -31.8 % |
| v_rejects | 183,256 | 170,306 | -7.1 % | i_arrays | 866,511 | 647,961 | -25.2 % |

### The wins

The row is the one the change was made for. "All rows" is the sum over the
twenty, and "worst rise" is the row that paid most; each commit lists them all.

| vein | commit | what | row | before → after | | all rows | worst rise |
|---|---|---|---|---:|---:|---:|---|
| string | `0914ff4` | the cursor comes back by value, not through memory | v_strings | 113,756 → 89,756 | -21.1 % | -441,900 | q_array +19,350 (+2.1 %) |
| string | `e5bcf9c` | ordinary bytes go eight to a bound | v_strings | 95,256 → 62,806 | -34.1 % | -290,300 | q_deep +44,650 (+1.5 %) |
| structure | `0715c0b` | the slice is the bound, and `max` goes | v_records | 118,956 → 104,106 | -12.5 % | -400,300 | v_pretty +3,600 (+1.9 %) |
| structure | `33ec68e` | stack the bracket each level waits for | v_deep | 149,956 → 127,456 | -15.0 % | -732,400 | v_utf8 +4,400 (+2.5 %) |
| whitespace | `9bdeb26` | ask for the token before the space, once | q_records | 663,464 → 576,564 | -13.1 % | -695,000 | v_strings +8,250 (+9.5 %) |
| whitespace | `355a588` | a run of space starts inside the buffer | v_pretty | 166,506 → 164,856 | -1.0 % | -9,200 | none |
| whitespace | `d4a39b5` | the one space behind a colon needs no call | q_pretty | 796,414 → 774,314 | -2.8 % | -26,400 | none |
| utf8 | `eb95f52` | the first two bytes settle a sequence, nothing is decoded | v_utf8 | 160,310 → 77,210 | -51.8 % | -83,150 | none |
| utf8 | `756c643` | stay for the whole run of multi-byte text | v_utf8 | 77,210 → 58,210 | -24.6 % | -18,100 | v_rejects +900 (+0.5 %) |
| escape | `72511a7` | two hex digits answer for a surrogate, one bound for all four | v_escapes | 77,306 → 62,006 | -19.8 % | -17,550 | none |
| escape | `12bdbfc` | the hex table answers for the two-byte escapes too | v_escapes | 62,006 → 60,556 | -2.3 % | +950 | q_deep +1,000 (+0.0 %) |
| number | `a47859b` | the byte that chose the scanner starts it | v_numbers | 81,306 → 76,606 | -5.8 % | -270,450 | v_escapes +300 (+0.5 %) |
| number | `d57e58e` | the digits hand over the byte that stopped them | v_numbers | 76,606 → 69,256 | -9.6 % | -107,100 | none |
| query | `fd72113` | the proof of absence reads one byte in every few | q_misses | 703,664 → 479,014 | -31.9 % | -501,900 | q_deep +20,300 (+0.7 %) |
| query | `c524265` | a key is settled before its value is read | q_hits | 1,702,864 → 1,542,564 | -9.4 % | -489,350 | i_arrays +18,300 (+2.4 %) |
| array | `56c2b2c` | elements in front of an index are scanned in line | q_array | 644,564 → 400,864 | -37.8 % | -213,450 | q_hits +10,500 (+0.7 %) |
| array | `a18d342` | the walk's cursor stays in a register | q_array | 400,864 → 374,814 | -6.5 % | -55,150 | q_records +2,250 (+0.4 %) |
| iterate | `33638f1` | the cursor is handed back once | i_arrays | 766,061 → 727,211 | -5.1 % | -47,800 | none |
| iterate | `977ddb3` | a scalar is scanned in line | i_arrays | 727,211 → 647,961 | -10.9 % | -95,900 | none |

`12bdbfc` is the one that did not pay over all rows: it moves a two-byte escape
off a `match` for a few instructions on every query. It is kept for text with
escapes in it and it is the first to take out if those rows matter more.

### What did not work

Sums over all rows against the commit that was the parent then.

| vein | tried | result |
|---|---|---:|
| string | a call per string, the scanner a leaf | +1,297,900 |
| string | one table lookup a byte / four to a bound / two to a bound (kept, eight: -290,300) | -166,350 / -197,300 / +61,250 |
| string | the eight written as `position`, or over copied bytes | +3,650 / +154,500 |
| structure | one bit a level in a `u32` instead of a stack of closers (kept: -732,400) | -580,950 |
| whitespace | the token first only at the colon / only at the comma (kept, everywhere: -695,000) | -64,900 / -11,050 |
| whitespace | a run one / four spaces at a time (kept, two) | -524,550 / -684,350 |
| whitespace | the one space behind a colon in line in the validator too: v_pretty -9.3 %, compact rows +1.3 % | -24,250 for -26,400 |
| whitespace | that behind the comma as well / in every token | +38,450 / +438,350 |
| utf8 | slice patterns / a decoder by index / range matches (kept: v_utf8 77,210, then 58,210) | 79,060 / 66,460 / 79,360 |
| escape | the hex arm in its own frame / a run of escapes in one call (kept: v_escapes 62,006) | 62,906 / 68,556 and up |
| number | the scanner / its digits / both out of line | +271,050 / +86,150 / +986,600 |
| number | digits two a turn / four to a bound (kept: -270,450 and -107,100) | -129,650 / -234,650 |
| query | the first byte of the key searched eight to a bound (kept, Horspool: -501,900) | -417,400 |
| query | 64 slots in its table instead of 32 | -270,050 |
| query | the search's place used with an iterator scan, a byte at a time, under it | +772,750 |
| array | numbers in line, other scalars called (kept: -213,450) | -165,150 |
| array | the first byte handed to the called scanner | +106,700 |
| iterate | the quote as a number added to both ends (kept: i_arrays 727,211) | 732,711 |
| literals | first bytes known, the other four compared as one word: v_literals -13.2 %, v_numbers +5.0 % | -8,150 |
| literals | the same byte by byte: v_literals -14.5 %, v_numbers +4.3 %, q_deep +1.4 % | -4,200 |
| literals | the literal scanner out of line | +328,000 |

Literals were not taken: every form that helped them cost numbers about as
much, and numbers are what a device sends.

### The reason for a refusal (2026-12-25)

| quantity | value | method |
|---|---|---|
| answers of `validate` equal to `JSON_Validate`'s, reason included | **4,353 / 4,353** | `cargo test -p rusty_rtos_json-core --test jsontestsuite`: the 318 files and every prefix of those up to 1,000 bytes. C arm: `oracle/run.sh status` over `core_json.c` v3.3.1 at `cffa492`, into `oracle/status.trace`. |
| of which Valid / Illegal / Partial / MaxDepthExceeded / BadParameter | **133 / 2,544 / 390 / 970 / 316** | the trace's own letters. |
| poison | **390 answers fail** | `Partial` answered as `Illegal`. The older differential, which folds the refusals into one, passes with it. |

Checked once and not kept as a test: 308,045 generated and mutated documents,
each with its status, every `iterate` step with both cursors, and five searches,
against the same C built with AddressSanitizer. No difference.

## Conformance (2026-09-16) — the validator

A count is a number and belongs here, with its method, exactly as a timing
would. These are the numbers the README quotes.

| quantity | value | method |
|---|---|---|
| files where our verdict equals coreJSON's | **318 / 318** | `cargo test -p rusty_rtos_json-core --test jsontestsuite`. Our arm: `validate()`. C arm: `JSON_Validate` from `core_json.c`, compiled verbatim from the pinned checkout (v3.3.1 at `cffa492`), captured once into `oracle/corejson.trace` as `<name> <0 accepted \| 1 rejected>`. |
| JSONTestSuite `y_` accepted | **95 / 95** | same run. The suite's own verdict, not the C's — a separate test, because it is a separate claim. |
| JSONTestSuite `n_` rejected | **188 / 188** | same run. |
| `i_` (implementation-defined) | **35 seen**, 10 accepted / 25 rejected by coreJSON and by us | the suite has no opinion on these; only the differential does. |
| corpus pin | `nst/JSONTestSuite` @ `1ef36fa` (2024-11-22) | vendored into `oracle/test_parsing/`, MIT, licence alongside. The file counts are asserted, so a corpus that moved under us fails rather than re-scoring. |

**The C was measured against the corpus first.** coreJSON scores 100 %, which
is the only reason "agree with the C" and "pass the suite" are the same target
here. Had it failed anywhere, one of the two would have had to give.

**Poison rows.** Four behaviours were broken on purpose to prove the
differential can fail: over-long UTF-8 (fails 2 files), lone surrogates (3),
trailing commas (2), leading zeros (3).

## Conformance (2026-09-16) — the query engine

| quantity | value | method |
|---|---|---|
| trace lines agreeing with the C | **3,089 / 3,089** | `cargo test -p rusty_rtos_json-core --test query`. Our arm REGENERATES the trace in the driver's format and diffs it line for line, rather than parsing it — so a line we fail to produce at all is a divergence, which a parse-and-compare loop would simply not check. C arm: `oracle/search_driver.c` driving `core_json.c` compiled verbatim from v3.3.1 at `cffa492`. |
| queries compared | **2,124** | 30 documents x 39 queries (1,170) plus 3 queries over each of the 318 corpus files (954). Each compares status, value offset, value length and type. |
| of which succeeded / missed / were refused | **202 / 1,575 / 347** | the refusals are the point: a query engine that only answers the easy questions agrees about nothing. |
| types returned | **all 7** | Number 102, String 71, Array 10, Object 8, True 4, False 4, Null 3. A standing test fails if any type is never produced. |
| collections iterated to a verdict | **348** | 30 documents and 318 corpus files, each driven until `iterate` refuses, so the FINAL status is compared and not only the pairs before it. 267 pairs in total. |
| successful queries against MALFORMED documents | **70** | neither entry point validates first, and neither does the C. Those 70 answers came out of files JSONTestSuite marks `n_`, and every one had to match. |
| poison rows | **5 caught, 1 not** | caught: quote-stripping, the trailing-separator `- 1`, first-duplicate-key-wins, the huge-index latch to -1, the NULL key for an array element. Not caught: the scanner order in `nextValue`, which is genuinely free — see the plan's decision log. |

## The no-panic gate (2026-09-16)

| quantity | value | method |
|---|---|---|
| documents fed in with no panic | **22,085** | `cargo test -p rusty_rtos_json-core --test no_panic`, counted from the literals: 256 unstructured (every length 0..256) + 20,000 JSON-alphabet (deterministic LCG, seeds 1 and 2) + 202 truncations (6 valid documents of 35/36/38/36/26/25 bytes, cut at every offset including both ends) + 1,610 corruptions (46 positions × 35 interesting bytes) + 15 over-deep (5 depths × 3 shapes) + 2 corpus stress files. |
| deliberate panics introduced | **3** | 2 were caught (unchecked slice in the literal scanner; unchecked index into the depth stack). |
| deliberate panics NOT caught | **1** | making the universal byte reader `at()` index instead of `get()` left all 11 tests passing — so no scanner reads past the end. Recorded as a property of the transcription, not as a hole in the gate; the note lives next to the function. |
| documents fed through the QUERY surface | **50,920** | 20,000 random documents x random queries (LCG seed 3) + 20,000 iterations driven to exhaustion (seed 4) + 368 searches and 46 iterations over every truncation of a 45-byte nested document + 8,280 single-byte corruptions of it + 1,908 searches and 318 iterations over the corpus. |
| **both halves** | **73,005** | and every one deterministic: the pseudo-random arms use a written-out LCG, not a system source. |
| liveness | **asserted, not assumed** | `iterate` carries a caller-owned cursor, so one that stops advancing HANGS rather than failing, and a hang is reported as "still running". A test asserts the cursor strictly advances on every success. Stalling it on purpose produced a named assertion with the offending document printed, in place of an infinite loop. |
| deliberate panics in the query half | **3 introduced, 1 caught** | the stalled cursor was caught by the liveness test. Taking `multiSearch`'s narrowed sub-slice unchecked, and taking `search`'s returned slice unchecked, both left every test passing — the narrowing arithmetic only ever shrinks, so like `at()`'s bound these are defence in depth rather than load-bearing. |

## The build fact (2026-09-16)

| gate | result |
|---|---|
| `cargo test -p rusty_rtos_json-core` | 20 passed, 0 failed (5 differential, 10 no-panic, 2 query, 1 unit, 2 doc) |
| `cargo clippy --all-targets --all-features` under the workspace lint policy | clean, 0 warnings |
| `cargo build -p rusty_rtos_json --no-default-features --target thumbv7em-none-eabihf` | passes |
| `cargo build -p rusty_rtos_json --no-default-features --target riscv32imac-unknown-none-elf` | passes |

No speed number and no size number: neither half has been benchmarked, and
nothing here has run on a chip.

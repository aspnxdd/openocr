# OpenOCR release profile · baseline `2b5814c`

**For capture-to-text latency, prioritize the model.** [Live LM Studio measurements](#live-lm-studio) show seconds in image processing and generation versus milliseconds for local HTTP. [Controlled 1080p replays](slots.md) reproduced a decoder failure after smaller captures. One slot at 4,096 tokens or four at 8,192 handled the same sequence without resizing. These are reliability results, not speedups.

**Library search now reuses Unicode folds.** At 10,000 mixed-language captures with thumbnails enabled, median handling time for all seven keys of `invoice` fell from **56.49 to 15.85 ms** (−72%). The first key cost about half a millisecond more.

**Full-frame PNG preparation now avoids a copy.** At 1080p this saved one 8,294,400-byte allocation and cut the median from **8.00 to 4.89 ms** (−39%). Partial selections still copy their rectangle. The HTTP copy experiment remains a prototype.

## Search execution plan and allocations

There is no SQL engine or `EXPLAIN`. [The library](../../src/ui/workspace.rs#L289) uses a trimmed, case-folded query as the virtual list key. Blank input bypasses filtering. The original scan folded each full response into a temporary string, tested substring containment and collected matching indices in history order. Only **after** filtering does the virtual list limit work to visible rows. Finding 250 matches and finding 10,000 both required 10,000 folds per pass.

### Production search verification

[The session](../../src/ui.rs#L118) now folds saved text on the first nonblank search, then scans those strings on each update. The scan remains linear. Clearing the query keeps the folds for reuse. Reload, insertion, retry replacement, deletion, clearing history and closing the workspace release them. Private results and failed saves never enter the cache. No extra text is persisted.

The original scan and the actual session method ran in the same release binary, alternating order, with an empty cache before each sequence. The first warmup compared the normalized query and **all ordered indices** at each step. [Results](search.csv) cover 90 pairs per query and a separate allocation build, with 10,000 rows and thumbnails enabled. Times include the initial fold. MB counts allocation requests, not peak memory.

| Query · matches | Seven keys p50 / p95 ms, original → session | First key p50 ms | Requested MB | Faster sequences |
|---|---:|---:|---:|---:|
| `invoice` · 250 | 56.49 / 60.54 → 15.85 / 19.08 | 7.77 → 8.23 | 79.49 → 14.39 | 90/90 |
| `release` · 10,000 | 57.20 / 62.08 → 15.12 / 19.33 | 7.99 → 8.47 | 81.03 → 15.92 | 90/90 |

The cache retained **8,790,621 bytes** of vector and string capacity for this corpus. On `invoice`, the first key requested 240,000 extra bytes, while the final key fell from 7.85 to 1.13 ms. Across seven keys, allocation calls fell from 185,130 to 47,907. A single paste may see no benefit. Absolute baseline times differed substantially from the earlier prototype run; compare only within each paired experiment.

### Original prototype at `2b5814c`

The alternative lazily materializes the same Unicode folds on the first key of each sequence and scans them on subsequent keys. This removes repeated folding, not the linear scan. The table reports **p50 / p95 ms** for seven key updates with sources visible. `invoice` matches 2.5%; `release` matches all rows.

| Rows · query | Baseline | Cached | Requested MB, before → after | Faster pairs |
|---|---:|---:|---:|---:|
| 1,000 · invoice | 39.37 / 48.18 | 24.09 / 32.40 | 10.61 → 4.10 | 90/90 |
| 1,000 · release | 39.99 / 51.15 | 23.28 / 31.71 | 10.70 → 4.19 | 88/90 |
| 10,000 · invoice | 200.13 / 252.22 | 58.48 / 71.80 | 79.49 → 14.39 | 90/90 |
| 10,000 · release | 191.48 / 240.44 | 60.19 / 76.42 | 81.03 → 15.93 | 90/90 |

- **Where time went:** at 10,000 rows the last `invoice` key took 29.55 → 4.85 ms. Its scan took 25.75 → 1.70 ms (median baseline scan share 87.6% per sample). Scan allocation requests fell from 22,878 calls / 10,894,293 bytes to 7 calls / 4,064 bytes. For the entire sequence, 185,130 → 47,905 calls.
- **First key:** 28.87 → 28.62 ms for `invoice` (46/90 faster), 26.45 → 27.70 for `release` (34/90). A single paste may not benefit. The cache holds another 878,878 bytes for 1,000 entries or 8,790,621 for 10,000 (vector and string capacities, excluding allocator overhead).
- **Sensitivity:** in text-only mode the median 10,000-row sequence was 162.38 → 50.14 ms on the mixed corpus, but 35.83 → 26.03 ms for ASCII only. At 100 mixed entries it was 14.66 → 12.42 ms. Absolute time varied with host load; the three default-layout 10,000-row `invoice` medians were 192.56, 225.12 and 197.85 ms before versus 56.60, 60.30 and 60.98 after. Compare within a pair, not between unrelated runs.

## History read and write plan

[Opening history](../../src/ui.rs#L380) synchronously reads the whole UTF-8 JSON index and deserializes a vector. [Saving](../../src/history.rs#L41) locks, reloads, prepends, writes and syncs the PNG, then serializes the entire index to a temporary file, flushes, syncs and renames it. A retry update instead finds the path linearly and rewrites the index. The probe targets the last entry. Mutations run off the UI thread, but [result publication](../../src/ui.rs#L314) waits for the save. These timings exclude model inference and UI work.

| Rows · JSON MB | Load p50 / p95 ms | Save p50 / p95 ms | Replace last p50 / p95 ms | Save requests: calls / MB |
|---|---:|---:|---:|---:|
| 100 · 0.095 | 0.24 / 0.34 | 19.21 / 29.74 | 9.60 / 14.09 | 238 / 0.21 |
| 1,000 · 0.946 | 1.71 / 5.40 | 24.58 / 32.27 | 14.23 / 17.58 | 2,041 / 1.93 |
| 10,000 · 9.460 | 17.11 / 25.53 | 81.34 / 122.99 | 66.00 / 100.42 | 20,045 / 19.80 |

At 100 rows the two `sync_all` calls account for a median 92.0% of each save. At 10,000 rows this falls to 32.5% (PNG median 9.35 ms, JSON 16.83 ms); reading the index alone requests 19.79 MB. Validating and decoding the 1180×780 saved source before retry takes another 5.63 ms median and requests 4.26 MB at 1,000 rows. The follow-up below separates waiting for history from time spent on the caller. The history implementation was identical at `2b5814c` and `1257526`; compare variants within a run, not the absolute numbers across sessions.

### History follow-up

**Loading.** [OpenOCR reloads the library](../../src/ui.rs#L375) when there is no workspace or overlay, before opening the first window. With a warm page cache, handing the read and parse to `spawn_blocking` reduced time on the caller but did **not** make the snapshot available sooner. At 10,000 rows the baseline first load spent 1.67 ms reading and validating UTF-8 and 3.46 ms parsing JSON. Replacing an old snapshot also spent 1.14 ms applying the result, including dropping the old rows.

| 10,000 rows | Synchronous p50 / p95 ms | Worker total p50 / p95 ms | Worker caller p50 ms | Total faster |
|---|---:|---:|---:|---:|
| Empty session | 5.17 / 6.67 | 5.36 / 6.72 | 0.011 | 28/90 |
| Replace stale rows | 6.76 / 8.78 | 6.76 / 9.37 | 1.19 | 35/90 |

The worker total includes dispatch, waiting and installation; its caller estimate counts submission and installation only. This is a Tokio/session test, not a Freya frame or first-paint measurement. It excludes reading the newest image. The two approaches requested 19,788,140 and 19,788,503 bytes on first load. Moving the work alone would add coordination without shortening the wait. To hide the wait, capture would have to open before the data was ready; that would need separate tests for cancellation and tray actions.

**Saving.** Each trial started with the same pretty-printed index and 160,398-byte PNG. The default writer used 8 KiB here. Two independent alternatives kept the same lock, private files, flush, syncs and rename: increase the buffer to 64 KiB **or** omit JSON indentation. `write` measures serialization through flush, before sync.

| Entries | Baseline save p50 / p95 ms | 64 KiB save p50 / p95 ms | Faster | Compact save p50 / p95 ms | Faster | Baseline sync share¹ |
|---|---:|---:|---:|---:|---:|---:|
| 100 | 17.90 / 22.15 | 17.89 / 21.52 | 54/90 | 17.96 / 24.10 | 43/90 | 96.6% |
| 1,000 | 19.83 / 24.23 | 20.04 / 24.61 | 42/90 | 19.82 / 24.12 | 40/90 | 88.8% |
| 10,000 | 34.03 / 42.83 | 32.06 / 40.25 | 74/90 | 32.82 / 40.74 | 61/90 | 47.5% |

¹ Median of `(PNG sync + JSON sync) / save` for each sample, not a ratio of medians.

At 10,000 rows the larger buffer cut the write phase from 8.81 to 7.71 ms (83/90 faster). The median **paired** saving for the whole save was 1.50 ms, with 27, 25 and 22 wins in the three runs. Replacing the last response went from 35.39 to 34.69 ms (58/90); sync time was variable. The larger buffer requests another 57,344 bytes per write, including for [settings](../../src/settings.rs#L65). Compact JSON would change formatting for only a 2.5% smaller index (9,460,163 → 9,220,162 bytes). Neither consistently improved total save time on the smaller libraries. Only the buffer change was implemented.

[All 159 metrics](history.csv) include run medians, allocation counts for whole operations and matched comparisons. The test checked refreshed rows, exact serialized bytes for the chosen format, PNG contents and mode `0600`. Every timed run covered all six writer orders five times per size and operation. UUIDs and timestamps were generated by the real save path. No user library, cold disk, concurrent writer or live model was involved.

### Production writer verification

The [shared writer](../../src/history.rs#L202) at `d2cf8c5` batches writes in 64 KiB instead of the default 8 KiB. In a separate [release comparison](#reproduce-the-production-writer-comparison) against `1257526`, replacing the **same 10,000-row JSON index** took **19.16 → 17.71 ms** median (p95 21.68 → 19.21 ms, 84/90 faster). The median within-pair saving was 1.26 ms. Linux reported **1,159 → 145 write calls** on every pair. A second run of the published probe confirmed the counts (21.32 → 20.18 ms median).

This times `write_json` through sync and rename, **not** a whole capture save. It excludes locking, loading the old index and saving a PNG. Every replacement left only the expected 9,460,163-byte file with identical bytes and mode `0600`. No schema, locking, sync or error-handling changes.

## Crop and PNG encoding

[The crop path](../../src/capture.rs#L111) validates the physical frame size, then scales and clips the selection. Only a rectangle starting at (0, 0) and spanning both dimensions uses the existing pixels directly. Everything else still copies just the selected rectangle or rejects an invalid selection. Timings begin with a frame in memory and include PNG encoding, not monitor capture or model work.

### Production crop verification

The [paired release results](crop.csv) compare the original and current `crop_png` functions in one binary. All 360 timing pairs and 20 allocation pairs produced byte-identical PNGs. Decoding confirmed the selected pixels. The allocation build removed exactly one RGBA buffer on every full-frame sample, with no difference in requests for either partial crop.

| Selection | Original p50 / p95 ms | Current p50 / p95 ms | Requested MB, before → after | Faster pairs |
|---|---:|---:|---:|---:|
| 535×32 region | 0.080 / 0.121 | 0.088 / 0.123 | 0.126 → 0.126 | 37/90 |
| 640×360 region | 1.045 / 1.462 | 1.101 / 1.495 | 1.34 → 1.34 | 33/90 |
| 1180×780 full | 4.26 / 6.91 | 2.33 / 5.91 | 4.61 → 0.92 | 88/90 |
| 1920×1080 full | 8.00 / 11.76 | 4.89 / 7.46 | 10.34 → 2.04 | 90/90 |

Full-frame medians fell 45% and 39%, respectively. Both partial-crop medians rose slightly. Host speed varied across runs: the median **within-pair** change was zero for the strip and 0.0065 ms slower for 640×360. These are not differences of pooled medians. Compare within each experiment, not with the earlier prototype below.

### Original crop prototype at `2b5814c`

| Selection | Baseline p50 / p95 ms | Borrow if full p50 / p95 ms | Requested MB, before → after | Faster pairs |
|---|---:|---:|---:|---:|
| 535×32 region | 0.149 / 0.189 | 0.148 / 0.178 | 0.126 → 0.126 | 49/90 |
| 640×360 region | 1.73 / 2.47 | 1.73 / 2.46 | 1.34 → 1.34 | 44/90 |
| 1180×780 full | 7.35 / 10.34 | 4.75 / 6.84 | 4.61 → 0.92 | 90/90 |
| 1920×1080 full | 15.09 / 21.46 | 9.47 / 13.96 | 10.34 → 2.04 | 90/90 |

At 1080p this removes exactly one 8,294,400-byte allocation (`1920 × 1080 × 4`). The partial-region controls show no reliable change. This is worthwhile only if full-screen selections are common.

## Live LM Studio

The release client sent the same public fixtures to `allenai/olmocr-2-7b` (GGUF Q4_K_M, llama.cpp, Vulkan, 4,096 context, 512 evaluation batch, four parallel slots with a unified KV cache). Requests ran **serially** with the default text preset, temperature 0.5 and 120 s timeout. No settings were changed. [Per-request results](live.csv) include 23 client calls; the four diagnostic HTTP replays below are separate. Timers start with a PNG in memory and end after the client validates the response. These are small samples, not tail-latency estimates.

**First request:** LM Studio reported the model unloaded before the 535×32 request and loaded afterwards. It took **18.18 s**; the immediate repeat took **1.16 s**. The first call included 2.34 s of reported prompt evaluation and generation. The remainder includes model startup and other overhead, not a measured load time. Only one prompt token needed evaluation on the repeat, versus 62 initially.

| Loaded model · baseline | Calls | Median (range), s | Prompt tokens | Output tokens | Mock median, ms |
|---|---:|---:|---:|---:|---:|
| 535×32 | 7 | 2.55 (1.16–5.69) | 62 | 9 | 0.954 |
| 640×360 | 3 | 18.28 (13.63–24.72) | 342 | 56–98 | 1.427 |
| 1180×780 | 3 | 19.15 (15.99–20.91) | 1,219 | 66–72 | 1.917 |
| 1920×1080 tiled | 1 | HTTP 400 at 40.92 | 2,734 | — | 3.533 |

- **Prompt reuse matters.** For the first 1180×780 call, LM Studio spent 10.38 s evaluating the prompt (including 3.93 s encoding the image) and 5.35 s generating text. On the two repeats it evaluated just one token in 0.19–0.24 s, but generation took 18.58–20.22 s. Output length and generation rate varied. Repeated images do not represent fresh captures, and a loaded model does not guarantee a fast response.
- **Client copy experiment:** six alternating 535×32 pairs gave 2.61 s median for the baseline versus 2.69 s for shared bytes. Sharing won 2/6 pairs. The first baseline reprocessed the image, and two shared calls generated an extra token. This is not evidence of a latency benefit or regression. Image copy plus base64 preparation took at most 1.17 ms across successful calls.
- **1080p failure:** the app and an independent replay both received HTTP 400. On both attempts LM Studio spent about 25 s encoding the image, decoded four of six batches and then could not find a memory slot for the next batch of 512. This happened before generation and well before the timeout. The 2,734-token prompt was below the nominal context length. The [follow-up experiment](slots.md) points to pressure on the shared decoder cache, not a fixed pixel limit. This does not establish that the machine ran out of RAM.
- **Smaller frame check:** resizing the same tiled frame to 1280×720 (triangle filter) reduced the prompt to 1,239 tokens. Two later requests succeeded in 24.90 s and 19.65 s, excluding 81 and 75 ms respectively for resizing and excluding PNG encoding. Both contained “Mapping the coast” but generated 76 and 148 tokens. This is a workaround to test, not a paired speedup or an accuracy guarantee. Prefer selecting just the relevant text before downscaling small print.

### Fresh versus repeated selections

**For a new capture, select the text without large empty margins.** We compared two crops of the same agenda in [demo.png](../../demo.png) on the loaded one-slot instance. Padding `text` with white pixels reproduced `pane` exactly; neither image was resized. Median request time fell **24.8%** across eight fresh pairs. The smaller selection won all eight, saving 1.76 s per pair by median.

| Fresh selections | Prompt tokens · evaluated / total | Prompt incl. image | Image encoding alone | Generation | Total |
|---|---:|---:|---:|---:|---:|
| Pane · 489×553 | 346 / 383 | 2.64 s | 886 ms | 4.42 s | 7.14 s |
| Text · 233×344 | 102 / 139 | 0.97 s | 284 ms | 4.34 s | 5.37 s |

The server encoded all 16 fresh images. The median paired reduction in prompt time was 1.65 s. Generation still took 81% of the smaller request by median. Over 99.98% of each request elapsed after upload and before the first response byte. **Repeated inputs reversed the ranking**: 4.57 s for the pane versus 5.31 s for the smaller crop. LM Studio evaluated only one token and skipped image encoding on all eight pane repeats, but encoded all eight text repeats. An intervening request did not reliably prevent reuse.

[All 32 measured responses](margins.csv) matched the full agenda after normalizing spaces, including case, punctuation and line breaks. The exact spacing varied. This is one plain-text example, not evidence for automatically trimming code, tables or other captures. No production cropping or model settings changed in this experiment. [Replay method](#reproduce-the-margin-comparison).

### Live network waterfall

One curl replay per image, using the exact serialized JSON from the probe, after the release-client sequence and before the resize check. Each used a new local HTTP/1.1 connection. Durations are in **ms**, in replay order. More than 99.98% of each call elapsed between sending the last request byte and receiving the first response byte. That interval includes queueing, inference or failure processing and local transport. The API is non-streaming: it is **not** time to the first generated token.

| Width | HTTP | Lookup + connect | Send | Wait for first byte | Receive | Total |
|---|---:|---:|---:|---:|---:|---:|
| 1920 | 400 | 1.656 | 1.183 | 34,958.568 | 0.081 | 34,961.488 |
| 535 | 200 | 0.449 | 0.141 | 4,653.214 | 0.078 | 4,653.882 |
| 640 | 200 | 0.337 | 0.196 | 6,090.238 | 0.062 | 6,090.833 |
| 1180 | 200 | 0.399 | 0.418 | 9,390.032 | 0.073 | 9,390.922 |

`live.csv` joins the test output to server timing counters in request order, checked against prompt and completion token counts. `evaluated_tokens` excludes reused tokens; `image_encode_ms` is nested inside prompt processing. Blanks mean no timing or value was reported. `contains_mapping` checks one known phrase, not transcription accuracy. No user history, screenshots or OCR output are included.

## Controlled HTTP baseline

[The client](../../src/ocr.rs#L74) sends a single non-streaming `POST /v1/chat/completions` per successful request. These are measured **baseline median phase durations in ms** against a local HTTP/1.1 responder (`127.0.0.1`, connection closed after each reply, 2,943-byte response body). No DNS lookup or TLS handshake. The default model name and text preset are sent; the server does not run a model.

| Image · injected wait | PNG → POST body bytes | Prep | To accept | Upload | Server | Return | Total p50 / p95 |
|---|---:|---:|---:|---:|---:|---:|---:|
| 535×32 · 0 | 8,552 → 11,771 | 0.066 | 0.338 | 0.204 | 0.001 | 0.306 | 0.954 / 1.964 |
| 640×360 · 0 | 64,721 → 86,663 | 0.175 | 0.547 | 0.322 | 0.001 | 0.328 | 1.427 / 3.970 |
| 1180×780 · 0 | 160,398 → 214,231 | 0.286 | 0.830 | 0.452 | 0.001 | 0.331 | 1.917 / 3.832 |
| 1920×1080 · 0 | 386,835 → 516,147 | 0.652 | 1.579 | 0.867 | 0.001 | 0.423 | 3.533 / 6.445 |
| 1180×780 · 120 ms | 160,398 → 214,231 | 0.360 | 0.959 | 0.550 | 120.095 | 0.750 | 122.992 / 125.924 |

Prep covers the image copy and blocking base64 task. To accept includes client construction, request preparation and connection through server `accept`, **not** just TCP. Upload spans accept to complete body receipt; server spans receipt to starting the reply; return includes transmission, parsing and validation. The injected delay accounts for 97.8% of request time by median sample share; this says nothing about actual inference speed. With no delay, the mock's server phase is near clock resolution (four zero-duration samples across the two variants). The outer phase timestamps include the timing wrapper; across 900 calls their sums exceeded the inner totals by 0.002–0.025 ms.

Sharing the session's existing `Bytes` with the encoder instead of `to_vec()` reduced 1080p request allocations from 3,089,823 to 2,702,988 bytes. Latency was inconclusive: 3.53 → 3.44 ms (51/90 faster), 1.92 → 2.07 ms for 1180×780 (35/90), and 122.99 → 123.03 ms with the delay (45/90). Treat it as a memory optimization only. The live follow-up above also found no reliable speedup.

## Controlled measurement conditions

The probes run in disposable copies. They exercise real Rust, Freya, filesystem and HTTP paths with deterministic inputs, not production traces. Only the LM Studio follow-up includes live inference. The probes exclude desktop capture, native window/GPU presentation, WAN/TLS and clipboard work.

- Debian 13, Linux 6.12.122+deb13-amd64, Ryzen 7 8845HS, ext4, `rustc 1.101.0`, locked release test binary. CPU affinity 2,4,6,7; one test thread; warm page cache, no competing history writer. Frequencies and other host activity were not locked.
- Three processes × 30 measured iterations after three warmups per case and variant. Every pair alternates baseline-first and candidate-first, with the same binary, dataset and settings. Medians and nearest-rank p95 use all 90 times per variant, not the fastest run. [All metrics](summary.csv) include individual run medians, the number of faster pairs and the median within-pair saving. Do not sum independent percentiles.
- A separate release build counts Rust global allocator requests across threads (five samples after warmup, median). Each allocation, zeroed allocation and reallocation counts its full requested size. This measures churn, **not** live heap, peak RSS or native Skia allocations. Network totals include concurrent loopback server work; blank allocation fields are unmeasured, not zero. MB means 1,000,000 bytes.
- Each response has a record header, 1–40 body lines and optional Unicode and invoice lines, ~778 bytes on average. In the mixed corpus 1,981 of 10,000 include non-ASCII text. `visible` uses a 1180×780 headless workspace with the source and thumbnails enabled, one large image per eight entries, otherwise a small strip. `mixed` and `ascii` isolate text-only mode. All images derive from the tracked `demo.png`; 1080p is tiled.
- Each search starts empty. A timed key includes the update inside Freya's `write_text` and one extra `sync_and_update` for layout. `typing` sums seven such intervals, without human pauses, Escape or cache disposal. `scan` is nested in `key`. This is not time to the last asynchronous thumbnail paint.
- Checks include matching ordered result indices against the original on warmup, Unicode `STRASSE`/`Straße`, counts, visible rows and selection, exact PNG bytes and decoded pixels, history size and replacement, retry bytes, HTTP route/model and base64 image, and exact OCR text. Fixture creation, restoring the same starting index and verification are outside timed intervals.

## Reproduce

Run from the repository root with Bash, Git, Python 3, `taskset`, the Rust toolchain and the project's build prerequisites. The [probe](probe.patch) is for **a disposable test copy only**: it exposes private helpers, installs counters and adds experimental branches that depend on test modules. Do not apply it to the working source. The script below uses an isolated build directory; omit `--offline` if dependencies are not cached. Change the CPU list if necessary, keeping it fixed for all runs.

```bash
(
set -euo pipefail
mkdir -p target
lab=$(mktemp -d target/profile.XXXXXXXX)
git archive 2b5814cbc518756f1006e44d9204001b75841b8a src Cargo.toml Cargo.lock demo.png | tar -x -C "$lab"
git apply --directory="$lab" docs/performance/probe.patch
mkdir "$lab/tmp"
export TMPDIR="$PWD/$lab/tmp" NO_PROXY='*' no_proxy='*'
unset COUNT_ALLOC
for name in timing repeat third allocations; do
  if [[ $name == allocations ]]; then export COUNT_ALLOC=1; fi
  taskset -c 2,4,6,7 cargo test --manifest-path "$lab/Cargo.toml" \
    --target-dir "$PWD/$lab/target" --release --locked --offline profile::measure \
    -- --ignored --nocapture --test-threads=1 > "$lab/$name.csv"
done
python3 docs/performance/summarize.py "$lab"
)
```

The four raw test logs contain `F` fixture records and `S,metric,size,iteration,ns,calls,requested_bytes` records. `size` is the row count for history/search and pixel width for images/HTTP. `ocr_120` denotes a **120 ms injected delay**, not the app's 120 s timeout. The [summarizer](summarize.py) checks the fixtures, sample counts and seven-key sums. It also checks that the waterfall covers at least the timed request before writing `$lab/summary.csv`. Keep the raw files for paired comparisons; the temporary directory can be removed afterwards.

### Reproduce the production search comparison

For [search.csv](search.csv), insert these two lines **immediately after** applying `probe.patch` above. The first extracts the measured `src/ui.rs` by its Git blob ID. The [second patch](search.patch) replaces the prototype with the session method, includes query folding in both scan timers, and resets the cache outside timed intervals. Leave the rest of the loop unchanged. Compare the `visible_*` rows at size `10000` from the resulting summary; `visible_all` is `release`.

```bash
git show 4045906179866b11c70810effdce926dbf8984ff > "$lab/src/ui.rs"
git apply --directory="$lab" docs/performance/search.patch
```

### Reproduce the production crop comparison

Start from the original disposable copy above. Insert these lines **immediately after** applying `probe.patch`, instead of the search or live variants. The [crop patch](crop.patch) restores the original crop code, exposes both versions to the test and adds a crop-only run. The Git blob is the measured `src/capture.rs`.

```bash
git show 3e7f0538702ed398670eca3751534c3dba24957f > "$lab/src/current.rs"
git apply --directory="$lab" docs/performance/crop.patch
```

Change the test filter from `profile::measure` to `profile::measure_crops`. For the original run order, use `for name in allocations timing repeat third; do` and `if [[ $name == allocations ]]; then export COUNT_ALLOC=1; else unset COUNT_ALLOC; fi`. The same summarizer produces the eight [crop metrics](crop.csv).

### Reproduce the history experiments

In a fresh disposable copy, insert these lines immediately after applying `probe.patch` in the original script. Use the measured session source from `1257526` with [history-only instrumentation](history.patch). The original search probe does not call the newer session search method, so a dead-code warning in this copy is expected.

```bash
git show 4045906179866b11c70810effdce926dbf8984ff > "$lab/src/ui.rs"
git apply --directory="$lab" docs/performance/history.patch
```

Use the test filter `profile::persistence::measure_history` and the allocation-first loop described for the crop comparison. The summarizer also prints the median sync share and per-run 64 KiB save wins for each size. The [summary](history.csv) uses `base` for synchronous loading or default pretty printing, `worker` for the off-thread load, `large` for the larger buffer and `compact` for unindented output. `launch` starts with zero rows and `reopen` with a stale snapshot of the same size. The timed history work excludes fixture restoration and verification.

### Reproduce the production writer comparison

Use a new Linux test copy without any patches. The [probe](writer.rs) reads the thread's `syscw` counter from `/proc/thread-self/io` around each replacement, outside the timer. Counts are write calls, not physical disk operations. After three warmup pairs, each log has 30 pairs of `iteration,variant,ns,writes` (0 = original, 1 = larger buffer). Pool each variant's 90 times; pair by run and iteration.

```bash
(
set -euo pipefail
mkdir -p target
lab=$(mktemp -d target/writer.XXXXXXXX)
git archive d2cf8c5 Cargo.toml Cargo.lock demo.png src/history.rs | tar -x -C "$lab"
git show 1257526:src/history.rs > "$lab/src/old.rs"
cp docs/performance/writer.rs "$lab/src/main.rs"
for run in 1 2 3; do
  taskset -c 2,4,6,7 cargo test --manifest-path "$lab/Cargo.toml" \
    --target-dir "$PWD/$lab/target" --release --locked --offline batch_large_index \
    -- --nocapture --test-threads=1 > "$lab/$run.log"
done
)
```

### Reproduce the live follow-up

Start with the [original disposable copy](#reproduce) of `2b5814c` with `probe.patch` applied, not the writer-only setup. **Replace the loop and summarizer** inside that subshell with the following [live probe](live.patch). This sends only `demo.png` derivatives to local LM Studio on port 1234. It may auto-load the model. Check its initial state before calling the first result cold. Curl 8.10+ reports cumulative seconds; subtract successive timestamps and convert to ms for the waterfall. Inspect LM Studio’s prompt and generation counters separately. Cache contents, host load and stochastic output will vary.

```bash
git apply --directory="$lab" docs/performance/live.patch
live() {
  LIVE_CASES="$1" taskset -c 2,4,6,7 cargo test --manifest-path "$lab/Cargo.toml" \
    --target-dir "$PWD/$lab/target" --release --locked --offline profile::live \
    -- --ignored --nocapture --test-threads=1
}
live base:535,base:535
# Continue only on success or the specific 1080p rejection observed here.
live base:640,base:1180,base:1920 |& tee "$lab/sizes.log" ||
  grep -q 'base:1920 failed after .*OCR server returned HTTP 400' "$lab/sizes.log"
live body:535,body:640,body:1180,body:1920  # capture JSON via the mock only
live base:535,share:535,share:535,base:535,base:535,share:535,share:535,base:535,base:535,share:535,share:535,base:535,base:1180,base:640,base:640,base:1180
for w in 1920 535 640 1180; do
  taskset -c 2,4,6,7 curl -q --noproxy '*' -sS --http1.1 --max-time 120 \
    -H 'Content-Type: application/json' --data-binary "@$lab/body-$w.json" -o "$lab/reply-$w.json" \
    -w "$w %{http_code} %{time_connect} %{time_posttransfer} %{time_starttransfer} %{time_total}\n" \
    http://localhost:1234/v1/chat/completions
done
live base:1280,base:1280,body:1280
```

### Reproduce the margin comparison

With the [one-slot load](slots.md#active-model-verification) idle, use the `live` function above to run **only** `live body:535` (local mock). Replay that JSON with the curl options above, replacing only the base64 PNG for the two selections. Give each call a unique sequence number `n` and save the response with `-o "$lab/reply-$n.json"` separately from the timing output. Record the same `n` in place of `$w` in `-w`. Use Pillow 11.1.0 to crop the RGBA `demo.png` at `(661,160,1150,713)` and `(673,178,906,522)` respectively, right and bottom exclusive, and save as default PNG. Paste the smaller at `(12,18)` on a white 489×553 canvas and verify identical RGBA bytes to the larger.

1. Warm up with the unmodified 535×32 strip, then a text/pane pair. Before **each** selection, including warmups, send the strip. Exclude strips and warmups from timings.
2. Run eight pairs with fixed crops, pane first on odd pairs and text first on even pairs. Repeat with the eight `(dx,dy)` offsets in [margins.csv](margins.csv), adding the same offset to both corners of both boxes. Each fresh crop has a distinct PNG but the same visible text pixels. These are serial HTTP replays, not application capture times.
3. Check HTTP 200, `stop`, nonempty text and no refusal. Compare the ten agenda lines and blank lines to the fixture, collapsing runs of spaces within each line. Check slot, prompt and completion counts against runtime logs in order, including strips. `image_encode_ms` is inside `prompt_ms`; blank means no encode reported. Separate fresh decodes from prompt reuse using actual evaluation and image batch counters, not just request order.

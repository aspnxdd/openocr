"""Check and summarize the OpenOCR release probe logs in the supplied directory."""

import csv
import sys
from collections import defaultdict
from math import ceil, isclose
from pathlib import Path
from statistics import median

root = Path(sys.argv[1])


def read_run(name, allocations=False):
    data = defaultdict(list)
    text = (root / f"{name}.csv").read_text()
    count = 5 if allocations else 30
    assert "test result: ok. 1 passed;" in text, name
    assert f"F,alloc,{str(allocations).lower()},runs,{count}" in text, name
    for line in text.splitlines():
        if line.startswith("S,"):
            _, metric, size, run, ns, calls, requested = line.split(",")
            samples = data[metric, int(size)]
            assert len(samples) == int(run), (metric, size, run)
            samples.append((int(calls), int(requested)) if allocations else int(ns) / 1e6)
    assert data and all(len(v) == count for v in data.values()), name
    return data, [line for line in text.splitlines() if line.startswith("F,")]


memory, fixtures = read_run("allocations", allocations=True)
runs = []
phases = ("prep", "to_accept", "upload", "server", "return")
for name in ("timing", "repeat", "third"):
    run, recorded = read_run(name)
    assert fixtures == recorded and memory.keys() == run.keys(), name
    for (metric, size), samples in run.items():
        if "_typing_" in metric:
            keys = [run[metric.replace("typing", f"key{k}"), size] for k in range(7)]
            assert all(isclose(sum(v), t) for v, t in zip(zip(*keys), samples)), metric
        if metric.startswith("ocr_"):
            steps = [run[metric.replace("ocr_", p + "_"), size] for p in phases]
            # Outer timestamps also include the measurement wrapper.
            assert all(sum(v) + 1e-6 >= t for v, t in zip(zip(*steps), samples)), metric
    runs.append(run)


def pooled(key):
    return [value for run in runs for value in run[key]]


with (root / "summary.csv").open("w", newline="") as out:
    writer = csv.writer(out, lineterminator="\n")
    writer.writerow([
        "metric", "size", "p50_ms", "p95_ms", "run1_p50_ms", "run2_p50_ms", "run3_p50_ms",
        "median_alloc_calls", "median_requested_bytes", "paired_faster_of_90", "paired_median_ms_saved",
    ])
    for key, counts in memory.items():
        metric, size = key
        values = pooled(key)
        p95 = sorted(values)[ceil(.95 * len(values)) - 1]
        times = [median(values), p95, *(median(run[key]) for run in runs)]
        allocs = [int(median(v)) for v in zip(*counts)]
        history_phase = metric.rpartition("_")[0].endswith(
            ("_caller", "_apply", "_read", "_parse", "_write", "_sync")
        )
        if metric.rsplit("_", 2)[0] in phases or metric.endswith("_sync") or history_phase:
            allocs = ["", ""]
        paired = ["", ""]
        if metric.endswith(("_cache", "_share", "_borrow", "_worker", "_large", "_compact")):
            base = pooled((metric.rsplit("_", 1)[0] + "_base", size))
            saved = [x - y for x, y in zip(base, values)]
            paired = [sum(x > 0 for x in saved), f"{median(saved):.5f}"]
        writer.writerow([*key, *(f"{v:.5f}" for v in times), *allocs, *paired])
print(f"Checked {len(memory)} metrics across four runs. Wrote {root / 'summary.csv'}")

for metric, size in memory:
    if metric != "save_total_base":
        continue
    share = median(
        (png + index) / total
        for png, index, total in zip(
            pooled(("save_png_sync_base", size)),
            pooled(("save_json_sync_base", size)),
            pooled((metric, size)),
        )
    )
    wins = [
        sum(a < b for a, b in zip(run["save_total_large", size], run[metric, size]))
        for run in runs
    ]
    print(f"{size} rows: baseline median sync share {share:.1%}; 64 KiB save wins per run {wins}")

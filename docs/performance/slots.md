# Why the same 1080p capture failed after smaller requests

**For a dedicated OpenOCR model, try Max Concurrent Predictions = 1 with the existing 4,096-token context.** This let the same full-resolution image finish without enlarging the decoder cache. Other requests to that instance will queue. If sharing the model, four slots with an 8,192-token context also worked here, at a cost of another 224 MiB for the cache alone. We tested serial traffic, not concurrent throughput.

These are LM Studio **model load** options. See [LM Studio’s description of concurrency and the unified KV cache](https://lmstudio.ai/blog/0.4.0). Check the runtime log for `decode: failed to find a memory slot for batch of size 512` before attributing an HTTP 400 to this problem. Increasing OpenOCR’s timeout won't free a slot.

## Same 2,734-token request, different prior state

Each row starts with a fresh model instance. The sequence was 535×32 twice, 640×360, 1180×780, then the tiled 1920×1080 frame from the [original live profile](README.md#live-lm-studio). Only the 1080p call is shown. The control skipped the smaller images.

| Run | Slots | Context | KV cache | 1080p batches decoded | HTTP | Seconds |
|---|---:|---:|---:|---:|---:|---:|
| `four` · sequence | 4 | 4,096 | 224 MiB | 4/6 | 400 | 25.27 |
| `one` · sequence | 1 | 4,096 | 224 MiB | 6/6 | 200 | 51.23 |
| `first` · 1080p alone | 4 | 4,096 | 224 MiB | 6/6 | 200 | 50.36 |
| `larger` · sequence | 4 | 8,192 | 448 MiB | 6/6 | 200 | 47.20 |

**What failed:** the four-slot sequence reproduced both earlier failures at the fifth batch, before generation. The same image worked as the first request on an otherwise identical instance. Changing just the slot count or just the context also let it finish after the smaller captures. These are single observations of reliability, not a speed ranking. A failed request did less work.

**Likely explanation:** prior requests on slots 3 and 2 ended with 437 and 1,284 tokens. Slot 1 had 37 tokens before the image. If the other slots retained their entries, four batches would use `437 + 1,284 + 37 + 4 × 512 = 3,806` of 4,096 cells. Batch five would need 4,318. This predicts where the decoder stopped. The release counters are not a direct measurement of cache occupancy, so the precise eviction behavior is unconfirmed. The one-slot instance reused slot 0 throughout.

## Resolution check

The `one` run continued with 720p. The `reverse` run repeated its setup and smaller captures, then sent 720p before 1080p. Both sizes use the same tiled frame; 720p uses a triangle resize.

| One slot, 4,096 context | 1080p · seconds / output tokens | 720p · seconds / output tokens |
|---|---:|---:|
| `one` · 1080p first | 51.23 / 140 | 20.56 / 70 |
| `reverse` · 720p first | 36.98 / 140 | 15.68 / 66 |

**Do not automatically downscale on this evidence.** In both orders the smaller image finished sooner but returned the agenda once instead of twice. The tiled frame includes repeated text. Both sizes matched all 15 distinct phrases, so that check alone missed the difference. The outputs also omitted UI labels. This is not a complete transcription at either size or a general accuracy estimate.

[All 23 requests](slots.csv) are in execution order. For the resolution checks, `agenda_hits` counts distinct whole phrases after case folding and collapsing whitespace. The three header phrases are “Field notes”, “Saturday, 12 June” and “Room 3”; the other twelve are the time, title and description for each of the four items in [the fixture](../../demo.png). `agenda_copies` counts exact repetitions of this normalized agenda in order, including the slash between the date and room. Blank scores mean failed or unscored.

## Active model verification

After the isolated trials, we reloaded the idle `allenai/olmocr-2-7b` instance with its original identifier and one-hour idle timeout. The runtime confirmed one slot, 4,096 tokens, unified KV (224 MiB) and batch size 512. All five original requests completed on slot 0 with HTTP 200, nonempty text and `finish_reason: stop`. The 1080p request decoded 6/6 batches in a **28.40 s total request** (2,734 input, 76 output tokens). It returned all 15 phrases **once**, unlike the two copies in the earlier 1080p trials. A completed request does not guarantee complete transcription, even at full resolution.

This command applies to **one load**, not future automatic loads. On the headless server, run it when the instance is unloaded, before the next OCR request:

```bash
lms load allenai/olmocr-2-7b --identifier allenai/olmocr-2-7b --parallel 1 --context-length 4096 --ttl 3600
```

The desktop app also provides [per-model defaults](https://lmstudio.ai/docs/app/advanced/per-model). Other clients using the same instance will queue. To return to the tested four-slot configuration on a subsequent load, replace `--parallel 1` with `--parallel 4`.

## Reproduce

Use the [live probe setup](README.md#reproduce-the-live-follow-up) through the `live()` function definition. Instead of the original live calls, run the following in that subshell. This needs `lms` and enough memory for one additional model. Keep the original idle. Each trial uses a unique identifier, unloads only that instance and sets a four-minute idle expiry as a fallback. The first `live` command only captures JSON via the mock. Curl writes responses from the public fixture into the disposable directory.

```bash
live body:535,body:640,body:1180,body:1920,body:1280
trial() (
  set -euo pipefail
  id=ocrprobe-$(python3 -c 'import uuid; print(uuid.uuid4().hex[:10])')
  lms load allenai/olmocr-2-7b --identifier "$id" --parallel "$1" --context-length "$2" --ttl 240
  trap 'lms unload "$id"' EXIT
  shift 2
  i=0
  for w; do
    i=$((i+1))
    python3 -c '
import sys
body = open(sys.argv[1], "rb").read()
model = b"allenai/olmocr-2-7b"
assert body.count(model) == 1
sys.stdout.buffer.write(body.replace(model, sys.argv[2].encode()))
' "$lab/body-$w.json" "$id" | taskset -c 2,4,6,7 curl -q --noproxy '*' -sS --http1.1 \
      --max-time 120 -H 'Content-Type: application/json' --data-binary @- \
      -o "$lab/$id-$i.json" -w "$id $w %{http_code} %{time_total}\n" \
      http://localhost:1234/v1/chat/completions
  done
)
trial 4 4096 535 535 640 1180 1920
trial 1 4096 535 535 640 1180 1920 1280
trial 4 4096 1920
trial 4 8192 535 535 640 1180 1920
trial 1 4096 535 535 640 1180 1280 1920
```

The HTTP body changed only in the equal-length model identifier. Timings exclude loading, resizing and PNG encoding. We used `allenai/olmocr-2-7b` Q4_K_M, `llama.cpp-linux-x86_64-vulkan-avx2@2.5.0`, unified KV, 512 evaluation batch, flash attention, GPU KV offload and temperature 0.5. Host load and model output varied. Verify the runtime’s actual load configuration, batch progress, slot and timing counters against the HTTP response usage in order. A success requires nonempty text, no refusal and `finish_reason: stop`. A blank batch count means no image batches were logged for a repeated prompt; blank durations were not reported.

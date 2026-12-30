# Library Search Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Avoid folding the same saved OCR text on every keystroke without changing search results.

**Architecture:** Keep one lazy vector of folded responses beside the session’s saved rows. Clear it at the common mutable access point and on workspace dismissal. Keep the virtual list and original row indices.

**Tech Stack:** Rust 2024, Freya 0.5.0, `std::cell::OnceCell`, existing `unicase` and `freya-testing`.

**Spec:** [Reuse Unicode folds during library search](../specs/2026-12-30-library-search-design.md)

## Global Constraints

- No changes to history JSON, dependencies, model requests, settings or UI controls. No real user data in tests.
- Keep the [original measurements and probe](../../performance/README.md) reproducible against `2b5814c`. Use a disposable copy and separate Cargo target for instrumentation.

## Review Focus

- Whitespace alone must not initialize a second copy of history.
- A Unicode match on a later line must keep its original row and not select it automatically.
- Retry and external reload may change text without changing either row count or path.
- A prepend, delete, clear or failed reload must not leave old indices or deleted text searchable.
- Private and failed saves must not enter the cache; dismissing the workspace must release it.

---

### Task 1: Cache the saved snapshot and verify the measured path

**Files:** `src/ui.rs` (session and all mutations), `src/ui/workspace.rs` (library), `src/ui/workspace/tests.rs` (regressions), `docs/performance/README.md` (distinguish prototype from verified implementation).

**Interfaces:** Consume `ScreenshotSession::apply_result`, `reload_history` and `fixture_session(false)`. Add private `ScreenshotSession::history_mut(&mut self) -> &mut Vec<history::ScreenshotData>` and `ScreenshotSession::search_history(&self, query: &str) -> Option<Vec<usize>>`.

- [ ] Add `search_cache_tracks_saved_rows` using `fixture_session(false)`. Start with the existing scan extracted to `search_history` and an empty `folded_history: OnceCell<Vec<String>>`. Assert `search_history("  ") == None`, `folded_history.get().is_none()`, then `search_history(" SECOND ") == Some(vec![1])` and `folded_history.get().is_some()`. Exercise the existing Unicode selection test with a padded query and check reuse across keys.
- [ ] Run `cargo test --release --locked --offline search_cache_tracks_saved_rows`. Expect failure on the populated-cache assertion, not a build error.
- [ ] In `search_history`, trim and fold the query, return `None` on blank, otherwise call `get_or_init` to fold each full response once with `UniCase::new(&entry.response).to_folded_case()`. Return matching indices in order; `library` consumes this instead of its inline scan. Run the focused test; expect a pass.
- [ ] Extend `search_cache_tracks_saved_rows`: prepend an unrelated `Saved::New` and assert `search_history("second") == Some(vec![2])`. Retry the second capture via `Saved::Replaced` with a new response but unchanged path and count; expect `Some(vec![])`. Reload that same three-row snapshot with the old response restored; expect `Some(vec![2])`.
- [ ] Test `search_cache_after_removal` using the in-memory snapshot assignment used by deletion, **not** real disk deletion. Keep only the second capture, then clear; expect `Some(vec![0])` then `Some(vec![])`. A failed reload after a match must also return `Some(vec![])` and retain the history warning.
- [ ] Test `search_cache_excludes_unsaved_text`: `Saved::Private` and a save error must leave `search_history("second") == Some(vec![1])` and `search_history("private") == Some(vec![])` for unsaved text `private`. In the headless workspace assert `folded_history.get().is_none()` after successful `dismiss_workspace`.
- [ ] Run `cargo test --release --locked --offline ui::`; expect stale matches or retained folds before invalidation.
- [ ] Take the cell in `history_mut` before returning the mutable vector. Route reload (including errors), insert, retry and deletion through it, including test fixture writes. Drop the cell contents when dismissal succeeds, not when blocked by saving. Do not clear on selection, typing or an unsuccessful save.
- [ ] Run `cargo fmt --check`, `cargo test --release --locked --offline` and `git diff --check`. Expect all tests passing, no ignored probes and no whitespace errors.
- [ ] In the disposable [release probe](../../performance/probe.patch), use the production session and `search_history` for the candidate instead of the thread-local prototype. Reset the cell before each paired sequence. Run the [same commands](../../performance/README.md#reproduce) on CPUs 2,4,6,7 with 10,000 mixed entries, thumbnails on, `invoice` and `release`. Require identical indices and lower median seven-key time and allocation bytes. Report first-key time and retained capacity separately. Do not claim the prototype’s 71% as the production result.
- [ ] Update `docs/performance/README.md` with measured results. Review `git diff -- src/ui.rs src/ui/workspace.rs src/ui/workspace/tests.rs` and commit only the tested search changes. Keep unrelated files out of the commit.

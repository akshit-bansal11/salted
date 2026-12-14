# DRIFT.md — Salted

Docs and code that disagree. An entry is deleted when they agree again.

- `docs/DESIGN.md` §7 says "No logging of any kind". `app/src/os_events.rs` writes `eprintln!` diagnostics (lines ~63, 91, 113, 119, 250, 254, 292) when OS lock-event registration fails. Code wins until the owner decides which should change.

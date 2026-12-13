# Local runtime bridge verification

**Date:** 2026-12-13  
**Implementation commit:** `d16bf18aa11e094ff204f045bd5defdb2c24a0ca`
**Purpose:** Verify the local runtime bridge and synthetic IPC conversation path.  
**Conformance status:** `IPC-01`, `GODOT-01`, `ADAPTER-01`, `HYPR-01`, `HYPR-02`, `MODEL-01`, `SPEECH-01`, and `MEM-01` remain **Not Run**. This record is not a live-gate result.

## Environment

- Linux `7.3.6-arch1-2` x86_64.
- Rust/Cargo `1.100.1`; repository bootstrap could not run because `rustup` is not installed.
- Node `v26.13.1`, npm `12.2.3` (the bootstrap pin is npm `12.2.2`). Dependencies installed from the lockfile with `npm ci --ignore-scripts --no-audit --no-fund`.
- Python `3.14.10`.
- No Godot executable or PostgreSQL 16.16 service/`DATABASE_URL` was available.

## Results

- `cargo build -p lia-device-agent`: passed. `cargo run -q -p lia-device-agent -- --help` printed the expected CLI and renderer-PID requirement.
- `cargo fmt --all -- --check`: passed.
- `cargo test --workspace`: passed; library tests reported 109 passed, 0 failed, 1 ignored; the binary target had 0 tests; `tests/local_runtime.rs` reported 1 passed. The ignored namespace case requires user-namespace mappings.
- The runtime integration test started the binary with `--mock-compositor`, completed authenticated `SO_PEERCRED` hello/ready, exercised `chat.input` through the coordinator, checked `state.replace`, canonical denied `action.play`, correlated `chat.reply`, saved/inspected/deleted an S1 preference, verified the tombstoned value no longer appears, sent SIGTERM, and confirmed the socket path was removed.
- `cargo clippy --workspace --all-targets -- -D warnings`: passed without warnings.
- `python3 scripts/check-blueprint-integrity.py`: passed; 742,980 bytes, 8,963 lines, 696 headings.
- `npm run check:openapi`, `check:types`, `check:json`, `check:sqlite`, and `check:proto`: passed. SQLite used runtime 3.54.1; Protobuf used `libprotoc 36.2`.
- `npm run check:postgres`: could not run; it exited because `DATABASE_URL` is required. No PostgreSQL service was available to supply the pinned 16.16 runtime.
- `bash toolchain/bootstrap.sh`: stopped because `rustup` is unavailable. Individual Node checks ran with npm 12.2.3, one patch release above the repository's 12.2.2 pin.
- Godot scene/script import, rendering, and live IPC were not run because Godot is not installed.

## Limits preserved

- The mock compositor performs no desktop effects.
- The default runtime authority allows R0/R1 presentation and conversation controls and denies R3 window moves. No grant or policy exception is created here.
- No real model, ASR, or TTS provider, network egress, or raw audio capture was added.
- No conformance gate or acceptance-condition status was promoted from Not Run.

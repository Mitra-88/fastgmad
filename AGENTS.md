# Agent Instructions

Scope: `third_party/fastgmad`, extraction-only Rust fork of `gmad` for `.gma` addons (magic `GMAD`, format up to v3). `fastgmad-lib/` is package `fastgmad` (all logic); `fastgmad-bin/` is package `fastgmad-bin` (binary `fastgmad`, thin CLI). The parent project parses its stdout and bundles builds of this branch as `resources/bin/<OS>/fastgmad[.exe]`.

## Commands

| Task | Command |
|------|---------|
| Build binary | `cargo build --release -p fastgmad-bin --bin fastgmad` (`target/release/fastgmad`) |
| Test workspace | `cargo test --release` |
| One slow test | `cargo test --release -p fastgmad --test extract randomized_roundtrip_of_60_gmas` |
| Lint | `cargo clippy --release --all-targets` |
| Format | `cargo fmt` |
| Criterion benches | `cargo bench --bench extract_criterion` |
| Divan benches | `cargo bench --bench extract_divan` |
| Puffin scope profile | `cargo run --release -p fastgmad --features profile-with-puffin --example puffin_profile -- [--stdin] <gma-file> <out-dir> [threads]` |
| Flamegraph profile | `cargo run --release -p fastgmad-bin --features flamegraph --example flamegraph_run -- --deterministic -o out.svg -- <fastgmad.exe> extract ...` |

## Layout and boundaries

- `fastgmad-lib/src/extract/mod.rs`: header/index parsing, path sanitising, both engines, streaming and positional writers, CRC tally, `ExtractSummary`, and `profiling::scope!` spans. `extract/conf.rs`: `ExtractGmaConfig` and CLI parsing behind the `binary` feature. `error.rs`: `FastGmadError`/`FastGmadErrorKind`. `util.rs`: `BufReadEx`, `ReadSkip`.
- Public API: `extract_gma(&ExtractGmaConfig, &mut impl BufRead)` and `extract_gma_file(&ExtractGmaConfig, &Path)` return `Result<ExtractSummary, FastGmadError>`. `ExtractSummary` serializes in fixed order: `v, entries, bad_names, crc_checked, crc_mismatch`. Workspace version lives in `third_party/fastgmad/Cargo.toml` `[workspace.package].version`; both crates inherit it, and the root `Cargo.toml` mirrors it (the release workflow reads the `fastgmad` version via `cargo metadata`).
- `fastgmad-bin/src/main.rs`: stderr logger, dispatch, help, version diagnostics, status line; stdin is wrapped in `BufReader::with_capacity(1 << 20, stdin.lock())` (1 MiB). Keep it thin; behavior belongs in `fastgmad-lib`.
- `fastgmad-bin/build.rs`: emits build profile, target, timestamp, commit, and dirty state via `vergen-gitcl` and `PROFILE`/`TARGET`, then rewrites the README usage block from `src/usage.txt`; edit `usage.txt` for usage changes, keep both markers, and missing markers fail the build.
- Tooling: `fastgmad-lib/benches/{common/mod.rs,extract_criterion.rs,extract_divan.rs}`; `fastgmad-lib/examples/puffin_profile.rs` behind the non-default `profile-with-puffin` feature (`profiling` has no backend by default); `fastgmad-bin/examples/flamegraph_run.rs` behind the non-default `flamegraph` feature (optional `flamegraph` and `clap` dependencies). Benchmarks use synthetic in-memory/temp fixtures; no bundled binary is touched.

## Rules to preserve

- Shared parse phase runs before any worker: `read_header`, `write_addon_json`, `read_index`, `create_output_dirs`. The root output directory is created before `write_addon_json` and `read_index`; nested output directories are created after index parsing.
- `extract_gma` (stdin): sequential when `max_io_threads == 1`; otherwise a producer/worker queue bounded by `max_io_memory_usage` (default 256 MiB), with entries over the cap streaming inline. Workers write queued entries with `std::fs::write` and hash from memory; queued entries are stored by index with preallocated buffers, and worker count is `min(max_io_threads, queued entries)`.
- `write_entry_streaming` (stdin sequential and inline entries): reads through `BufRead::fill_buf`/`consume`, hashes each chunk as it is written, and writes directly to `File`. Full chunks up to `COPY_CHUNK` (1 MiB) are written directly from the buffer; partial reads are coalesced in reusable scratch until a full chunk (or entry tail) is ready, so writes are never smaller than `min(remaining, 1 MiB)`. A write failure warns, counts, and skips the remaining entry bytes to keep the stream aligned.
- `extract_gma_file`: positional reads (`read_at`/`seek_read`) into a reused 1 MiB scratch buffer. When `max_io_threads == 1` or `entries.len() <= 1`, extraction runs inline on the caller thread using the already-open GMA handle, with no worker thread. Otherwise it spawns `min(max_io_threads, entries.len())` workers, each opening its own handle, dispatched by an `AtomicUsize` cursor. `max_io_memory_usage` does not apply here.
- Read errors and truncation abort hard as `InvalidGma` naming the entry. Per-entry create/write failures warn, count, and fail the run at the end (`finish_failed_writes`).
- `entry_path`: non-UTF-8, empty, `..`/root/prefix, duplicate, and (Windows only) device names go to `<out>/badnames/N.unk`, still counted in `entries`. Duplicate keys are lowercased on Windows/macOS, exact on Linux.
- `read_header`: magic, version (reject > 3, warn and read older), skip 16 bytes, required-content NUL loop when version > 1, title, addon JSON, skip author and 4-byte addon version. `write_addon_json`: a JSON object gets `title` only if absent; non-JSON becomes `{title, description}`.
- CLI: a first arg ending in `.gma` (case-insensitive) extracts to the path without extension; otherwise the first arg must be `extract` with `-file`, `-out`, `-stdin`, `-max-io-threads`, `-max-io-memory-usage`, `--strict` (`-out` is required with `-stdin`). `-h`/`--help` and `-V`/`--version` print to stdout and exit 0. Unknown/missing args print usage on stderr and exit 2.
- Help and version output use `owo-colors` only when the target stream is a terminal; a non-empty `NO_COLOR` disables ANSI colors. `usage.txt` stays plain so `build.rs` can copy it into the README; the runtime adds the version title and build footer.
- Exit codes: 0 success, 1 failure, 2 bad/missing args. On success with piped stdout print exactly one JSON line and nothing else; nothing on stdout when stdout is a terminal or on failure.
- CRC: per-entry CRC32 hashed while copying (`crc32fast`); expected `0` means unrecorded and is not counted. `--strict` writes all files first, then exits 1 naming the first mismatch (`and N more`); without it mismatches only warn. The 4-byte trailer after the last entry is deliberately not checked.
- Defaults: thread count is `available - 2`, capped at `available * 3 / 4`, clamped `1..=32` (unit test in `extract/conf.rs`); memory cap is 256 MiB.

## Testing

- `fastgmad-lib/tests/extract.rs` (18 tests): both engines, multi-chunk and zero-size entries, bad names, duplicates, Windows device names, truncation, write failures, CRC counting and `--strict`, partial-read coalescing through a 1 MiB `BufReader`, stdin memory-cap inline streaming, cross-engine/thread output-tree equivalence, and a seeded 60-GMA random roundtrip that alternates 1 and 4 threads (slow, hundreds of MB in temp). Extend it when touching extraction.
- `fastgmad-bin/tests/summary_line.rs` runs the real binary via `CARGO_BIN_EXE_fastgmad` and pins the status line, exit codes, `--strict`, `--help`, `--version`, and the no-argument case. `main.rs` has unit tests for terminal suppression and `NO_COLOR` palette handling; `extract/conf.rs` has a unit test for the default thread count.

## Gotchas & quirks

- `fastgmad-bin/build.rs` rewrites the README usage block between `<!--BEGINUSAGE><!-->` and `<!--ENDUSAGE><!-->` from `src/usage.txt` on every build; edit `usage.txt` only for usage changes, keep the markers, and avoid edits inside the block.
- `.cargo/config.toml` hardcodes `lld-link` (Windows MSVC), `clang` + `mold` (Linux), and `-C target-cpu=x86-64-v3` / `apple-m1`. Builds fail without those linkers and binaries do not run on pre-AVX2 x86 CPUs; do not relax.
- Both Cargo profiles set `panic = "abort"`; `strip = "symbols"` only in release (`dev` has `strip = "none"`, `debug = false`).
- The logger prints `INFO` as `[+duration] msg` and `W`/`E` prefixed lines to stderr; the parent strips the first `E`/`W` of the first stderr line.
- CI (`.github/workflows/build.yml`): push to `main`, daily schedule (`0 3 * * *`), or manual dispatch. Jobs are gated on `github.repository == 'Mitra-88/fastgmad'`; the `changes` job skips scheduled builds when the `nightly` tag matches HEAD or has no newer commits. Runners are `ubuntu-26.04` (changes, linux-x64, release), `windows-2025`, and macOS arm64 (`macos-26` by default; use the `workflow_dispatch` input `macos_runner=macos-15` or repository variable `MACOS_RUNNER=macos-15` for long macOS queues, since Actions has no automatic queued-runner fallback and `timeout-minutes` excludes queue wait; release notes record the actual macOS version from `macos-version.txt`); actions are pinned to full commit SHAs and Linux uses `rui314/setup-mold` because the runner images do not include mold. Jobs publish one asset per OS to a delete-and-recreate `nightly` release/tag: `fastgmad-x86_64-pc-windows-msvc-<version>-<sha>.zip`, `fastgmad-x86_64-unknown-linux-gnu-<version>-<sha>.zip`, and `fastgmad-aarch64-apple-darwin-<version>-<sha>.zip` (parent recovery depends on those names and the GitHub digest). Transport artifacts use 1-day retention; workflow permissions are `contents: write`.
- The Windows smoke test runs `fastgmad.exe` with no args in `pwsh` and checks the usage output. `flamegraph_run` on Windows needs an elevated shell (blondie ETW) and writes `cargo-flamegraph.stacks` to the current directory; run it from a temp directory.
- Conventions (`rustfmt.toml`, `.editorconfig`): Rust 2024, hard tabs, LF, `max_width = 150`, crate-granularity imports; YAML uses 2 spaces. No inline rationale comments; durable knowledge belongs in `AGENTS.md`, deliberate limits use a one-line `shortcut:` comment. Conventional Commits (`type(scope): lowercase imperative`, no period, `!` + `BREAKING CHANGE:` footer for breaks). Never use em dashes in files or messages.

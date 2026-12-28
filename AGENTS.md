# Agent Instructions

Scope: `third_party/fastgmad`, Rust fork of `gmad` that extracts `.gma` addons (magic `GMAD`, format up to v3). Extraction only, no creation. `fastgmad-lib/` is package `fastgmad` (all logic); `fastgmad-bin/` is package `fastgmad-bin` (binary `fastgmad`, thin CLI). The parent project parses its stdout and bundles builds of this branch as `Src/Bin/<OS>/fastgmad[.exe]` (Windows/Linux hashes recorded in `RESUME.md`; the 0.8.0 build folder label corresponds to crates 0.7.0 at `5cbec78`).

## Commands

| Task | Command |
|------|---------|
| Build binary | `cargo build --release -p fastgmad-bin --bin fastgmad` (`target/release/fastgmad`) |
| Test workspace | `cargo test --release` |
| One slow test | `cargo test --release -p fastgmad --test extract randomized_roundtrip_of_60_gmas` |
| Lint | `cargo clippy --release --all-targets` |
| Format | `cargo fmt` |

## Layout and boundaries

- `fastgmad-lib/src/extract/mod.rs`: header/index parsing, path sanitising, both engines, CRC tally, `ExtractSummary`. `extract/conf.rs`: `ExtractGmaConfig` and CLI parsing behind the `binary` feature. `error.rs`: `FastGmadError`/`FastGmadErrorKind`. `util.rs`: `BufReadEx`, `ReadSkip`.
- Public API: `extract_gma(&ExtractGmaConfig, &mut impl BufRead)` and `extract_gma_file(&ExtractGmaConfig, &Path)` return `Result<ExtractSummary, FastGmadError>`. `ExtractSummary` serializes in fixed order: `v, entries, bad_names, crc_checked, crc_mismatch`.
- `fastgmad-bin/src/main.rs`: stderr logger, dispatch, status line. Keep it thin; behavior belongs in `fastgmad-lib`.
- Both crates share version `0.7.0`; bump together (CI reads the version from `fastgmad-lib/Cargo.toml`).

## Rules to preserve

- Shared parse phase runs before any worker: `read_header`, `write_addon_json`, `read_index`, `create_output_dirs`.
- `extract_gma` (stdin): sequential when `max_io_threads == 1`; otherwise a producer/worker queue bounded by `max_io_memory_usage` (default 256 MiB), and entries over the cap stream inline.
- `extract_gma_file`: each worker opens its own handle and does positional reads (`read_at`/`seek_read`) into a reused 1 MiB buffer, dispatched by an `AtomicUsize` cursor; `max_io_memory_usage` does not apply.
- Read errors and truncation abort hard as `InvalidGma` naming the entry. Per-entry create/write failures warn, count, and fail the run at the end (`finish_failed_writes`).
- `entry_path`: non-UTF-8, empty, `..`/root/prefix, duplicate, and (Windows only) device names go to `<out>/badnames/N.unk`, still counted in `entries`. Duplicate keys are lowercased on Windows/macOS, exact on Linux.
- `read_header`: magic, version (reject > 3, warn and read older), skip 16 bytes, required-content NUL loop when version > 1, title, addon JSON, skip author and 4-byte addon version. `write_addon_json`: a JSON object gets `title` only if absent; non-JSON becomes `{title, description}`.
- CLI: a first arg ending in `.gma` (case-insensitive) extracts to the path without extension; otherwise the first arg must be `extract` with `-file`, `-out`, `-stdin`, `-max-io-threads`, `-max-io-memory-usage`, `--strict` (`-out` is required with `-stdin`). Unknown/missing args print usage on stderr and exit 2.
- Exit codes: 0 success, 1 failure, 2 bad/missing args. On success with piped stdout print exactly one JSON line and nothing else; nothing on stdout when stdout is a terminal or on failure.
- CRC: per-entry CRC32 hashed while copying (`crc32fast`); expected `0` means unrecorded and is not counted. `--strict` writes all files first, then exits 1 naming the first mismatch (`and N more`); without it mismatches only warn. The 4-byte trailer after the last entry is deliberately not checked.
- Default thread count: `available - 2`, capped at `available * 3 / 4`, clamped `1..=32` (unit test in `extract/conf.rs`).

## Testing

- `fastgmad-lib/tests/extract.rs`: both engines, bad names, duplicates, truncation, Windows device names, zero-size entries, CRC counting and `--strict`, seeded 60-GMA random roundtrip (slow, hundreds of MB in temp). Extend it when touching extraction.
- `fastgmad-bin/tests/summary_line.rs` runs the real binary via `CARGO_BIN_EXE_fastgmad` and pins the status line, exit codes, `--strict` and the no-argument case. `main.rs` has a unit test for terminal suppression.

## Gotchas & quirks

- `fastgmad-bin/build.rs` rewrites the README usage block between `<!--BEGINUSAGE><!-->` and `<!--ENDUSAGE><!-->` from `src/usage.txt` on every build; edit `usage.txt` only, expect README churn, and missing markers fail the build.
- `.cargo/config.toml` hardcodes `lld-link` (Windows MSVC), `clang` + `mold` (Linux), and `-C target-cpu=x86-64-v3` / `apple-m1`. Builds fail without those linkers and binaries do not run on pre-AVX2 CPUs; do not relax.
- Both Cargo profiles set `panic = "abort"`; `strip = "symbols"` only in release.
- The logger prints `INFO` as `[+duration] msg` and `W`/`E` prefixed lines to stderr; the parent strips the first `E`/`W` of the first stderr line.
- CI (`.github/workflows/build.yml`): push to `updated-fastgmad`, daily schedule, or manual dispatch. Jobs are gated on `github.repository == 'Mitra-88/fastgmad'` and publish one asset per OS (`windows`, `linux`, `macos` in the name) to a delete-and-recreate `nightly` release/tag. Parent recovery depends on those names and the GitHub digest.
- Conventions (`rustfmt.toml`, `.editorconfig`): Rust 2024, hard tabs, LF, `max_width = 150`, crate-granularity imports; YAML uses 2 spaces. No inline rationale comments; durable knowledge belongs in `AGENTS.md`, deliberate limits use a one-line `shortcut:` comment. Conventional Commits (`type(scope): lowercase imperative`, no period, `!` + `BREAKING CHANGE:` footer for breaks). Never use em dashes in files or messages.

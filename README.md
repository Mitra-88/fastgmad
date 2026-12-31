<p align="center">
  <img src="assets/fastgmad.png" width="140" alt="Fastgmad logo">
</p>

# Fastgmad

[![Fastgmad nightly](https://github.com/Mitra-88/fastgmad/actions/workflows/build.yml/badge.svg?branch=main)](https://github.com/Mitra-88/fastgmad/actions/workflows/build.yml)
[![Nightly release](https://img.shields.io/badge/release-nightly-blue)](https://github.com/Mitra-88/fastgmad/releases/tag/nightly)

> Note: Unofficial fork of fastgmad, not endorsed by or affiliated with the WilliamVenner's fastgmad project.

Fastgmad is a fast, extraction-only fork of [WilliamVenner/fastgmad](https://github.com/WilliamVenner/fastgmad) for Garry's Mod `.gma` addons.

## Differences from upstream

| Area | This fork |
| --- | --- |
| Commands | Extraction only. `create`, `publish`, `update`, `-warninvalid`, and `-noprogress` are not included. |
| CRC32 | Verifies each entry's stored CRC32 while extracting. `--strict` makes a mismatch fail the run. |
| Piped output | A successful extraction writes one JSON summary line (`v` 1) to stdout. |
| Report | `extract --report <path>` writes an atomic per-entry JSON report (`v` 2) after a successful extraction. `--protocol` prints the handshake line `{"v":1,"report_v":2,"version":"<package version>"}`. |
| Diagnostics | `-h`/`--help` (also after `extract`) prints compact usage; `-V`/`--version` (also after `extract`) prints the version, build profile, time, commit, and target. Colors respect `NO_COLOR`. |
| Defaults | `-max-io-threads` defaults to `cores - 2` (capped at three quarters of available cores, clamped to `1..=32`); `-max-io-memory-usage` defaults to 256 MiB. |
| Binaries | Nightly builds publish binaries for Windows x64, Linux x64, and macOS arm64. |

## Installation

Prebuilt binaries are available on the [Releases](https://github.com/Mitra-88/fastgmad/releases) page.

| Platform | Target |
| --- | --- |
| Windows | x64 (`x86-64-v3`) |
| Linux | x64 (`x86-64-v3`) |
| macOS | arm64 (Apple Silicon) |

## Building

Requires Rust with the 2024 edition and the linkers configured in `.cargo/config.toml`.

```sh
cargo build --release -p fastgmad-bin --bin fastgmad
```

## Usage
<!--BEGINUSAGE><!-->
```
Fastgmad

Usage:
  fastgmad <file.gma>
  fastgmad extract -file <file.gma> [-out <dir>]
  fastgmad extract -stdin -out <dir>
  fastgmad --protocol

Options:
  -out <dir>                 Output folder (default: input without .gma)
  --report <path>            Write per-entry JSON report after success
  -max-io-threads <n>        Worker threads (default: CPU-based)
  -max-io-memory-usage <n>   Stdin memory cap in bytes (default: 268435456)
  --strict                   Exit 1 on CRC mismatch
  -h, --help                 Show this help
  -V, --version              Show build details
  --protocol                 Print report protocol handshake JSON
```
<!--ENDUSAGE><!-->

## Extraction report

`fastgmad --protocol` prints one JSON handshake line and exits 0 (trailing arguments are ignored, like `--help` and `--version`):

```json
{"v":1,"report_v":2,"version":"0.8.0"}
```

`version` is the fastgmad package version. `fastgmad extract ... --report <path>` writes a report only when extraction succeeds, via a temporary sibling file and an atomic rename to `<path>`. Failed extractions write no report. Report write, flush, or rename failures exit 1 without printing the stdout summary line. The stdout summary line (`v` 1) is unchanged.

Report schema (`v` 2):

```json
{
  "v": 2,
  "tool": "fastgmad",
  "entries": [
    {
      "index": 0,
      "path": "lua/example.lua",
      "output": "lua/example.lua",
      "declared_size": 123,
      "written": 123,
      "crc_expected": 305419896,
      "crc_actual": 305419896,
      "crc_status": "match",
      "status": "ok"
    }
  ],
  "summary": {
    "entries": 1,
    "bad_names": 0,
    "crc_checked": 1,
    "crc_mismatch": 0
  }
}
```

- `path` is the original GMA entry name, lossily decoded as UTF-8.
- `output` is the actual path relative to the output folder, with forward slashes.
- `crc_expected` is `null` when the stored CRC is `0`; `crc_status` is then `unrecorded`.
- `crc_status` is one of `match`, `mismatch`, `unrecorded`, or `not_checked`.
- `status` is `ok`, `bad_name` (written to `badnames/N.unk`), or `write_error`.
- `summary` has the same counts as the stdout summary line.

## License

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) at your option.

<p align="center">
  <img src="assets/giphy.gif" width="360" alt="Fastgmad demo">
</p>

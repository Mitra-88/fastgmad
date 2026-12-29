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
| Piped output | A successful extraction writes one JSON summary line to stdout. |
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

Options:
  -out <dir>                 Output folder (default: input without .gma)
  -max-io-threads <n>        Worker threads (default: CPU-based)
  -max-io-memory-usage <n>   Stdin memory cap in bytes (default: 268435456)
  --strict                   Exit 1 on CRC mismatch
  -h, --help                 Show this help
  -V, --version              Show build details
```
<!--ENDUSAGE><!-->

## License

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) at your option.

<p align="center">
  <img src="assets/giphy.gif" width="360" alt="Fastgmad demo">
</p>

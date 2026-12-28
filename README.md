<p align="center">
  <img src="assets/fastgmad.png" width="140" alt="FastGMAD logo">
</p>

# FastGMAD

[![FastGMAD nightly](https://github.com/Mitra-88/fastgmad/actions/workflows/build.yml/badge.svg?branch=main)](https://github.com/Mitra-88/fastgmad/actions/workflows/build.yml)
[![Nightly release](https://img.shields.io/badge/release-nightly-blue)](https://github.com/Mitra-88/fastgmad/releases/tag/nightly)

> Note: Unofficial fork of fastgmad, not endorsed by or affiliated with the WilliamVenner's fastgmad project.

FastGMAD is a fast, extraction-only fork of [WilliamVenner/fastgmad](https://github.com/WilliamVenner/fastgmad) for Garry's Mod `.gma` addons.

## Differences from upstream

| Area | This fork |
| --- | --- |
| Commands | Extraction only. `create`, `publish`, `update`, `-warninvalid`, and `-noprogress` are not included. |
| CRC32 | Verifies each entry's stored CRC32 while extracting. `--strict` makes a mismatch fail the run. |
| Piped output | A successful extraction writes one JSON summary line to stdout. |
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
FastGMAD ⚡

Extracting GMAs
---------------
fastgmad extract -file path/to/gma.gma -out path/to/folder
fastgmad extract -file path/to/gma.gma
fastgmad extract -stdin -out path/to/folder
fastgmad path/to/gma.gma

Options
-------
--strict    Exit with code 1 when a file's stored CRC does not match its data

```
<!--ENDUSAGE><!-->

## License

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) at your option.

<p align="center">
  <img src="assets/giphy.gif" width="360" alt="FastGMAD demo">
</p>

# FastGMAD

Note: Unofficial fork of fastgmad, not endorsed by or affiliated with the WilliamVenner's fastgmad project.

FastGMAD is a fast, extraction-only fork of [WilliamVenner/fastgmad](https://github.com/WilliamVenner/fastgmad) for Garry's Mod `.gma` addons.

## Differences from upstream

- Extraction only: `create`, `publish`, `update`, `-warninvalid`, and `-noprogress` are not included.
- Verifies each entry's stored CRC32 while extracting. `--strict` makes a CRC mismatch fail the run, and a successful extraction with piped stdout prints a one-line JSON summary.
- `-max-io-threads` defaults to `cores - 2`, capped at three quarters of available cores and clamped to `1..=32`; `-max-io-memory-usage` defaults to 256 MiB.
- Nightly builds publish binaries for Windows x64, Linux x64, and macOS arm64.

## Requirements

Windows x64, Linux x64, or macOS arm64. Prebuilt binaries are available on the [Releases](https://github.com/Mitra-88/fastgmad/releases) page.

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

![FastGMAD demo](assets/giphy.gif)

use fastgmad::error::FastGmadError;
use fastgmad::extract::{ExtractGmaConfig, ExtractGmadIn, ExtractSummary};
use owo_colors::OwoColorize;
use std::{
	ffi::OsStr,
	io::{self, BufReader, IsTerminal, Write},
	path::Path,
	time::Instant,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const BUILD_PROFILE: &str = env!("FASTGMAD_BUILD_PROFILE");
const BUILD_TARGET: &str = env!("FASTGMAD_BUILD_TARGET");
const BUILD_TIMESTAMP: Option<&str> = option_env!("VERGEN_BUILD_TIMESTAMP");
const GIT_SHA: Option<&str> = option_env!("VERGEN_GIT_SHA");
const GIT_DIRTY: Option<&str> = option_env!("VERGEN_GIT_DIRTY");
const USAGE: &str = include_str!("usage.txt");

fn main() {
	init_logger();

	match bin() {
		Ok(summary) => {
			log::info!("Finished");
			let mut stdout = std::io::stdout();
			let piped = !stdout.is_terminal();
			print_summary(&summary, &mut stdout, piped);
			std::process::exit(0);
		}
		Err(FastGmadBinError::FastGmadError(err)) => {
			eprintln!();
			log::error!("{err}\n");
			std::process::exit(1);
		}
		Err(FastGmadBinError::PrintHelp(None)) => {
			print_help(Output::Stderr);
			std::process::exit(2);
		}
		Err(FastGmadBinError::PrintHelp(Some(msg))) => {
			log::error!("{msg}\n");
			print_help(Output::Stderr);
			std::process::exit(2);
		}
		Err(FastGmadBinError::ShowHelp) => {
			print_help(Output::Stdout);
			std::process::exit(0);
		}
		Err(FastGmadBinError::ShowVersion) => {
			print_version();
			std::process::exit(0);
		}
	}
}

#[derive(Clone, Copy)]
enum Output {
	Stdout,
	Stderr,
}

#[derive(Clone, Copy)]
struct Palette {
	enabled: bool,
}

fn colors_enabled(is_terminal: bool, no_color: Option<&OsStr>) -> bool {
	is_terminal && no_color.is_none_or(|value| value.is_empty())
}

impl Palette {
	fn for_terminal(is_terminal: bool) -> Self {
		let no_color = std::env::var_os("NO_COLOR");
		Self {
			enabled: colors_enabled(is_terminal, no_color.as_deref()),
		}
	}

	fn heading(self, text: &str) -> String {
		if self.enabled {
			text.bold().cyan().to_string()
		} else {
			text.to_string()
		}
	}

	fn accent(self, text: &str) -> String {
		if self.enabled { text.cyan().to_string() } else { text.to_string() }
	}

	fn muted(self, text: &str) -> String {
		if self.enabled { text.dimmed().to_string() } else { text.to_string() }
	}
}

fn print_help(target: Output) {
	match target {
		Output::Stdout => {
			let stdout = io::stdout();
			let palette = Palette::for_terminal(stdout.is_terminal());
			let mut out = stdout.lock();
			let _ = write_usage(&mut out, palette);
			let _ = out.flush();
		}
		Output::Stderr => {
			let stderr = io::stderr();
			let palette = Palette::for_terminal(stderr.is_terminal());
			let mut out = stderr.lock();
			let _ = write_usage(&mut out, palette);
			let _ = out.flush();
		}
	}
}

fn print_version() {
	let stdout = io::stdout();
	let palette = Palette::for_terminal(stdout.is_terminal());
	let mut out = stdout.lock();
	let _ = write_version(&mut out, palette);
	let _ = out.flush();
}

fn write_usage(out: &mut impl Write, palette: Palette) -> io::Result<()> {
	for (index, line) in USAGE.lines().enumerate() {
		if index == 0 {
			writeln!(out, "{}", palette.heading(&format!("Fastgmad {VERSION}")))?;
			continue;
		}
		if line == "Usage:" || line == "Options:" {
			writeln!(out, "{}", palette.heading(line))?;
			continue;
		}
		if let Some(rest) = line.strip_prefix("  ") {
			let token = rest.trim_start();
			let padding = rest.len() - token.len();
			let token_end = token.find(char::is_whitespace).unwrap_or(token.len());
			let (word, tail) = token.split_at(token_end);
			if word == "fastgmad" || word.starts_with('-') {
				writeln!(out, "  {}{}{}", " ".repeat(padding), palette.accent(word), tail)?;
				continue;
			}
		}
		writeln!(out, "{line}")?;
	}
	writeln!(out)?;
	writeln!(out, "{}", palette.muted(&build_line()))
}

fn write_version(out: &mut impl Write, palette: Palette) -> io::Result<()> {
	writeln!(out, "{}", palette.heading(&format!("Fastgmad {VERSION}")))?;
	writeln!(out, "{}{}", palette.muted(&format!("{:<8}", "Profile")), BUILD_PROFILE)?;
	writeln!(out, "{}{}", palette.muted(&format!("{:<8}", "Built")), built_at())?;
	writeln!(out, "{}{}", palette.muted(&format!("{:<8}", "Commit")), commit_status())?;
	writeln!(out, "{}{}", palette.muted(&format!("{:<8}", "Target")), BUILD_TARGET)
}

fn build_line() -> String {
	format!("{} build, built {}, commit {}", BUILD_PROFILE, built_at(), short_commit())
}

fn built_at() -> String {
	match BUILD_TIMESTAMP.and_then(|timestamp| timestamp.get(..19)) {
		Some(prefix) => format!("{} UTC", prefix.replacen('T', " ", 1)),
		None => BUILD_TIMESTAMP.unwrap_or("unknown").to_string(),
	}
}

fn short_commit() -> String {
	match GIT_SHA {
		Some(sha) => {
			let short = sha.get(..7).unwrap_or(sha);
			if GIT_DIRTY == Some("true") {
				format!("{short} (dirty)")
			} else {
				short.to_string()
			}
		}
		None => "unknown".to_string(),
	}
}

fn commit_status() -> String {
	match GIT_SHA {
		Some(sha) => {
			let state = if GIT_DIRTY == Some("true") { "dirty" } else { "clean" };
			format!("{sha} ({state})")
		}
		None => "unknown".to_string(),
	}
}

fn print_summary(summary: &ExtractSummary, out: &mut impl Write, piped: bool) {
	if !piped {
		return;
	}
	let _ = writeln!(out, "{}", summary.to_json());
	let _ = out.flush();
}

fn init_logger() {
	struct Logger(Instant);
	impl log::Log for Logger {
		fn enabled(&self, metadata: &log::Metadata) -> bool {
			metadata.level() <= log::Level::Info
		}
		fn log(&self, record: &log::Record) {
			if record.level() == log::Level::Info {
				eprintln!("[+{:?}] {}", self.0.elapsed(), record.args());
			} else {
				eprintln!("{}{}", record.level().as_str().chars().next().unwrap_or(' '), record.args());
			}
		}
		fn flush(&self) {
			let _ = std::io::stderr().lock().flush();
		}
	}

	log::set_logger(Box::leak(Box::new(Logger(Instant::now())))).unwrap();
	log::set_max_level(log::LevelFilter::Info);
}

fn bin() -> Result<ExtractSummary, FastGmadBinError> {
	let mut args = std::env::args_os().skip(1);
	let Some(cmd) = args.next() else {
		return Err(FastGmadBinError::PrintHelp(None));
	};
	match cmd.to_str() {
		Some("-h") | Some("--help") => return Err(FastGmadBinError::ShowHelp),
		Some("-V") | Some("--version") => return Err(FastGmadBinError::ShowVersion),
		_ => {}
	}
	let path = Path::new(&cmd);

	if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("gma")) {
		if let Some(extra) = args.next() {
			let message = format!("Unexpected argument '{}'", extra.to_string_lossy());
			return Err(FastGmadBinError::PrintHelp(Some(Box::leak(message.into_boxed_str()))));
		}
		let out = path.with_extension("");
		if out.exists() && !out.is_dir() {
			return Err(FastGmadBinError::PrintHelp(Some(
				"Default output path exists as a file. Please specify an output folder with -out",
			)));
		}
		let conf = ExtractGmaConfig { out, ..Default::default() };
		extract(conf, ExtractGmadIn::File(cmd.into()))
	} else if cmd.to_str() == Some("extract") {
		let (conf, input) = ExtractGmaConfig::from_args(args).map_err(|h| FastGmadBinError::PrintHelp(h.0))?;
		extract(conf, input)
	} else {
		Err(FastGmadBinError::PrintHelp(Some("Unknown command")))
	}
}

fn extract(conf: ExtractGmaConfig, input: ExtractGmadIn) -> Result<ExtractSummary, FastGmadBinError> {
	let summary = match input {
		ExtractGmadIn::File(path) => fastgmad::extract::extract_gma_file(&conf, &path)?,
		ExtractGmadIn::Stdin => {
			let mut r = BufReader::with_capacity(1 << 20, std::io::stdin().lock());
			fastgmad::extract::extract_gma(&conf, &mut r)?
		}
	};
	Ok(summary)
}

enum FastGmadBinError {
	FastGmadError(FastGmadError),
	PrintHelp(Option<&'static str>),
	ShowHelp,
	ShowVersion,
}

impl From<FastGmadError> for FastGmadBinError {
	fn from(e: FastGmadError) -> Self {
		Self::FastGmadError(e)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn summary() -> ExtractSummary {
		ExtractSummary {
			v: 1,
			entries: 2,
			bad_names: 0,
			crc_checked: 1,
			crc_mismatch: 0,
		}
	}

	#[test]
	fn status_line_is_printed_only_when_piped() {
		let mut piped = Vec::new();
		print_summary(&summary(), &mut piped, true);
		assert_eq!(
			String::from_utf8(piped).unwrap(),
			"{\"v\":1,\"entries\":2,\"bad_names\":0,\"crc_checked\":1,\"crc_mismatch\":0}\n"
		);

		let mut terminal = Vec::new();
		print_summary(&summary(), &mut terminal, false);
		assert!(terminal.is_empty());
	}

	#[test]
	fn palette_respects_no_color() {
		assert!(colors_enabled(true, None));
		assert!(colors_enabled(true, Some(OsStr::new(""))));
		assert!(!colors_enabled(true, Some(OsStr::new("1"))));
		assert!(!colors_enabled(false, None));
	}

	#[test]
	fn disabled_palette_has_no_ansi() {
		let palette = Palette { enabled: false };
		assert_eq!(palette.heading("Usage:"), "Usage:");
		assert_eq!(palette.accent("-out"), "-out");
		assert_eq!(palette.muted("build"), "build");
	}

	#[test]
	fn enabled_palette_adds_ansi() {
		let palette = Palette { enabled: true };
		assert!(palette.heading("Usage:").contains('\x1b'));
		assert!(palette.accent("-out").contains('\x1b'));
		assert!(palette.muted("build").contains('\x1b'));
	}
}

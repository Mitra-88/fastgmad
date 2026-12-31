use crate::{
	GMA_MAGIC, GMA_VERSION,
	error::{FastGmadError, FastGmadErrorKind},
	util::{BufReadEx, ReadSkip},
};
use serde::Deserialize;
use std::{
	borrow::Cow,
	collections::{HashMap, HashSet, VecDeque},
	fs::File,
	io::{BufRead, BufReader, BufWriter, Seek, Write},
	path::{Component, Path, PathBuf},
	sync::{
		Condvar, Mutex,
		atomic::{AtomicBool, AtomicUsize, Ordering},
	},
};

mod conf;
pub use conf::ExtractGmaConfig;
#[cfg(feature = "binary")]
pub use conf::{ExtractGmadIn, PrintHelp, default_output_path};

const COPY_CHUNK: u64 = 1 << 20;
const SUMMARY_VERSION: u8 = 1;
const MAX_HEADER_STRING: usize = 8 * 1024 * 1024;
const MAX_ENTRY_NAME: usize = 64 * 1024;
const MAX_ADDON_JSON_DEPTH: usize = 256;
const MAX_ENTRIES: usize = 1_000_000;
const MAX_IO_THREADS: usize = 64;
const QUEUE_ENTRY_OVERHEAD: usize = 128;
const BADNAMES_DIR: &str = "badnames";
const RESERVED_TOP_LEVEL_NAMES: [&str; 2] = [BADNAMES_DIR, "addon.json"];

#[derive(Debug, serde::Serialize)]
pub struct ExtractSummary {
	pub v: u8,
	pub entries: usize,
	pub bad_names: u64,
	pub crc_checked: usize,
	pub crc_mismatch: usize,
}

impl ExtractSummary {
	pub fn to_json(&self) -> String {
		serde_json::to_string(self).expect("ExtractSummary is always serializable")
	}
}

#[derive(Default)]
struct CrcTally {
	checked: AtomicUsize,
	mismatched: AtomicUsize,
	first_mismatch: Mutex<Option<(usize, PathBuf)>>,
}

fn gma_err(message: impl Into<String>) -> FastGmadError {
	FastGmadError {
		kind: FastGmadErrorKind::InvalidGma(message.into()),
		context: None,
	}
}

fn map_io<T>(res: std::io::Result<T>, context: &str) -> Result<T, FastGmadError> {
	res.map_err(|e| {
		if e.kind() == std::io::ErrorKind::UnexpectedEof {
			gma_err(format!("{context}: unexpected end of file, GMA is truncated"))
		} else if e.kind() == std::io::ErrorKind::InvalidData {
			gma_err(format!("{context}: {e}"))
		} else {
			FastGmadError::io(e, context, None)
		}
	})
}

fn entry_truncated(e: std::io::Error, path: &Path) -> FastGmadError {
	if e.kind() == std::io::ErrorKind::UnexpectedEof {
		gma_err(format!("GMA is truncated, entry \"{}\" is cut short", path.display()))
	} else {
		FastGmadError::io(e, "reading GMA entry data", Some(path))
	}
}

fn validate_output_path(conf: &ExtractGmaConfig) -> Result<(), FastGmadError> {
	if conf.out.as_os_str().is_empty() {
		return Err(FastGmadError::io(
			std::io::Error::new(std::io::ErrorKind::InvalidInput, "output path is empty"),
			"validating output path",
			None,
		));
	}
	Ok(())
}

fn finish_failed_writes(failed: usize) -> Result<(), FastGmadError> {
	if failed == 0 {
		return Ok(());
	}
	Err(FastGmadError::io(
		std::io::Error::other(format!("{failed} files failed to write")),
		"extracting GMA entries",
		None,
	))
}

fn human_bytes(bytes: u64) -> String {
	let (value, unit) = match bytes {
		b if b >= 1 << 30 => (b as f64 / (1 << 30) as f64, "GiB"),
		b if b >= 1 << 20 => (b as f64 / (1 << 20) as f64, "MiB"),
		b if b >= 1 << 10 => (b as f64 / (1 << 10) as f64, "KiB"),
		b => (b as f64, "bytes"),
	};
	format!("{value:.2} {unit}")
}

fn read_u32_le(r: &mut impl BufRead) -> std::io::Result<u32> {
	let mut buf = [0u8; 4];
	r.read_exact(&mut buf)?;
	Ok(u32::from_le_bytes(buf))
}

fn read_u64_le(r: &mut impl BufRead) -> std::io::Result<u64> {
	let mut buf = [0u8; 8];
	r.read_exact(&mut buf)?;
	Ok(u64::from_le_bytes(buf))
}

fn read_header(r: &mut impl BufRead) -> Result<(Vec<u8>, Vec<u8>), FastGmadError> {
	profiling::scope!("read_header");
	log::debug!("Reading metadata...");

	let mut magic = [0u8; 4];
	map_io(r.read_exact(&mut magic), "reading GMA magic")?;
	if magic != GMA_MAGIC {
		return Err(gma_err("bad magic bytes, this is not a GMA file"));
	}

	let mut version_buf = [0u8; 1];
	map_io(r.read_exact(&mut version_buf), "reading GMA version")?;
	let version = version_buf[0];
	if !(1..=GMA_VERSION).contains(&version) {
		return Err(gma_err(format!(
			"unsupported GMA version {version}, this tool supports versions 1 to {GMA_VERSION}"
		)));
	}
	if version != GMA_VERSION {
		log::warn!("GMA is version {version} instead of {GMA_VERSION}, reading anyway");
	}

	map_io(r.skip(16), "reading SteamID and timestamp")?;

	let mut buf = Vec::new();
	if version > 1 {
		loop {
			let content = map_io(r.read_nul_str(&mut buf, MAX_HEADER_STRING), "reading required content")?;
			if content.is_empty() {
				break;
			}
		}
	}

	let title = map_io(r.read_nul_str(&mut buf, MAX_HEADER_STRING), "reading addon name")?.to_vec();
	let addon_json = map_io(r.read_nul_str(&mut buf, MAX_HEADER_STRING), "reading addon description")?.to_vec();
	map_io(r.skip_nul_str(MAX_HEADER_STRING), "reading addon author")?;
	map_io(r.skip(4), "reading addon version")?;

	Ok((title, addon_json))
}

fn json_depth_within_limit(bytes: &[u8], limit: usize) -> bool {
	let mut depth = 0usize;
	let mut in_string = false;
	let mut escaped = false;
	for &byte in bytes {
		if in_string {
			if escaped {
				escaped = false;
			} else if byte == b'\\' {
				escaped = true;
			} else if byte == b'"' {
				in_string = false;
			}
			continue;
		}
		match byte {
			b'"' => in_string = true,
			b'{' | b'[' => {
				depth += 1;
				if depth > limit {
					return false;
				}
			}
			b'}' | b']' => depth = depth.saturating_sub(1),
			_ => {}
		}
	}
	true
}

fn parse_addon_json(addon_json: &[u8]) -> Option<serde_json::Map<String, serde_json::Value>> {
	if !json_depth_within_limit(addon_json, MAX_ADDON_JSON_DEPTH) {
		return None;
	}
	let mut deserializer = serde_json::Deserializer::from_slice(addon_json);
	deserializer.disable_recursion_limit();
	let map = serde_json::Map::<String, serde_json::Value>::deserialize(&mut deserializer).ok()?;
	deserializer.end().ok()?;
	Some(map)
}

fn write_addon_json(conf: &ExtractGmaConfig, title: &[u8], addon_json: &[u8]) -> Result<(), FastGmadError> {
	profiling::scope!("write_addon_json");
	log::debug!("Writing addon.json...");
	let addon_json = addon_json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(addon_json);
	let path = conf.out.join("addon.json");
	let mut f = BufWriter::new(File::create(&path).map_err(|e| FastGmadError::io(e, "creating addon.json", Some(&path)))?);

	let res = if let Some(mut kv) = parse_addon_json(addon_json) {
		kv.entry("title".to_string())
			.or_insert_with(|| serde_json::Value::String(String::from_utf8_lossy(title).into_owned()));
		serde_json::to_writer_pretty(&mut f, &kv)
	} else {
		serde_json::to_writer_pretty(
			&mut f,
			&StubAddonJson {
				title: String::from_utf8_lossy(title),
				description: String::from_utf8_lossy(addon_json),
			},
		)
	};
	res.map_err(|e| FastGmadError::io(std::io::Error::from(e), "writing addon.json", Some(&path)))?;
	f.flush().map_err(|e| FastGmadError::io(e, "writing addon.json", Some(&path)))?;
	Ok(())
}

#[derive(serde::Serialize)]
struct StubAddonJson<'a> {
	title: Cow<'a, str>,
	description: Cow<'a, str>,
}

fn read_index(conf: &ExtractGmaConfig, r: &mut impl BufRead) -> Result<(Vec<GmaEntry>, u64), FastGmadError> {
	profiling::scope!("read_index");
	log::debug!("Reading file list...");

	let mut entries = Vec::new();
	let mut buf = Vec::new();
	let mut offset = 0u64;
	let mut bad_names = 0u64;
	let mut seen: HashSet<String> = HashSet::new();

	loop {
		let file_id = map_io(read_u32_le(r), "reading file index")?;
		if file_id == 0 {
			break;
		}
		if entries.len() >= MAX_ENTRIES {
			return Err(gma_err("file index has too many entries"));
		}
		let name = map_io(r.read_nul_str(&mut buf, MAX_ENTRY_NAME), "reading file index")?.to_vec();
		let size = map_io(read_u64_le(r), "reading file index")?;
		let crc = map_io(read_u32_le(r), "reading file index")?;

		let entry_offset = offset;
		offset = offset.checked_add(size).ok_or_else(|| gma_err("file index is too large"))?;

		entries.push(GmaEntry {
			path: entry_path(&conf.out, &name, &mut bad_names, &mut seen),
			offset: entry_offset,
			size,
			crc,
		});
	}

	Ok((entries, bad_names))
}

fn normalize_entry_path(raw: &[u8]) -> Result<PathBuf, &'static str> {
	let name = std::str::from_utf8(raw).map_err(|_| "is not valid UTF-8")?;
	if name.is_empty() {
		return Err("is empty");
	}
	let mut normalized = PathBuf::new();
	let mut parts = 0usize;
	for component in Path::new(name).components() {
		match component {
			Component::Normal(part) => {
				let part = part.to_str().ok_or("is not valid UTF-8")?;
				if component_too_long(part) {
					return Err("has a component that is too long");
				}
				#[cfg(windows)]
				validate_windows_component(part)?;
				normalized.push(part);
				parts += 1;
			}
			Component::CurDir => {}
			Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
				return Err("escapes the output folder");
			}
		}
	}
	if parts == 0 {
		return Err("is empty");
	}
	Ok(normalized)
}

#[cfg(windows)]
fn component_too_long(component: &str) -> bool {
	component.encode_utf16().count() > 255
}

#[cfg(not(windows))]
fn component_too_long(component: &str) -> bool {
	component.len() > 255
}

#[cfg(any(windows, test))]
fn windows_path_key(text: &str) -> String {
	let mut key = String::with_capacity(text.len());
	for ch in text.chars() {
		match ch {
			'\\' => key.push('/'),
			'ẞ' | 'K' | 'ǅ' => key.push(ch),
			_ => key.extend(ch.to_lowercase()),
		}
	}
	key
}

#[cfg(any(target_os = "macos", test))]
fn macos_path_key(text: &str) -> String {
	use unicode_normalization::UnicodeNormalization;
	text.nfd()
		.collect::<String>()
		.to_lowercase()
		.to_uppercase()
		.to_lowercase()
		.nfd()
		.collect()
}

#[cfg(any(not(any(windows, target_os = "macos")), test))]
fn posix_path_key(text: &str) -> String {
	text.to_string()
}

#[cfg(windows)]
fn path_key(path: &Path) -> String {
	windows_path_key(&path.to_string_lossy())
}

#[cfg(target_os = "macos")]
fn path_key(path: &Path) -> String {
	macos_path_key(&path.to_string_lossy())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn path_key(path: &Path) -> String {
	posix_path_key(&path.to_string_lossy())
}

fn is_reserved_top_level_path(path: &Path) -> bool {
	let Some(Component::Normal(first)) = path.components().next() else {
		return false;
	};
	let Some(first) = first.to_str() else {
		return false;
	};
	let key = path_key(Path::new(first));
	RESERVED_TOP_LEVEL_NAMES.iter().any(|name| path_key(Path::new(name)) == key)
}

fn entry_path(out: &Path, raw: &[u8], bad_names: &mut u64, seen: &mut HashSet<String>) -> PathBuf {
	let normalized = match normalize_entry_path(raw) {
		Ok(path) => path,
		Err(reason) => return bad_path(out, bad_names, reason, raw),
	};
	if is_reserved_top_level_path(&normalized) {
		return bad_path(out, bad_names, "uses a reserved output name", raw);
	}
	let key = path_key(&normalized);
	if seen.contains(&format!("f:{key}")) {
		return bad_path(out, bad_names, "is a duplicate entry", raw);
	}
	if seen.contains(&format!("d:{key}")) {
		return bad_path(out, bad_names, "conflicts with a directory entry", raw);
	}
	for (index, _) in key.match_indices('/') {
		if seen.contains(&format!("f:{}", &key[..index])) {
			return bad_path(out, bad_names, "conflicts with a file entry", raw);
		}
	}
	seen.insert(format!("f:{key}"));
	for (index, _) in key.match_indices('/') {
		seen.insert(format!("d:{}", &key[..index]));
	}
	out.join(normalized)
}

fn bad_path(out: &Path, bad_names: &mut u64, reason: &str, raw: &[u8]) -> PathBuf {
	let path = out.join(BADNAMES_DIR).join(format!("{bad_names}.unk"));
	log::warn!(
		"Entry name '{}' {reason}, writing to {BADNAMES_DIR}/{bad_names}.unk",
		String::from_utf8_lossy(raw)
	);
	*bad_names += 1;
	path
}

#[cfg(windows)]
fn validate_windows_component(component: &str) -> Result<(), &'static str> {
	if component.ends_with('.') || component.ends_with(' ') {
		return Err("has a trailing dot or space");
	}
	if component
		.chars()
		.any(|c| c <= '\u{1f}' || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
	{
		return Err("contains a reserved Windows character");
	}
	let stem = component.split('.').next().unwrap_or(component).trim_end_matches(' ').to_uppercase();
	let reserved = matches!(
		stem.as_str(),
		"CON"
			| "CONIN$"
			| "CONOUT$"
			| "PRN"
			| "AUX"
			| "NUL"
			| "COM1"
			| "COM2"
			| "COM3"
			| "COM4"
			| "COM5"
			| "COM6"
			| "COM7"
			| "COM8"
			| "COM9"
			| "COM¹"
			| "COM²"
			| "COM³"
			| "LPT1"
			| "LPT2"
			| "LPT3"
			| "LPT4"
			| "LPT5"
			| "LPT6"
			| "LPT7"
			| "LPT8"
			| "LPT9"
			| "LPT¹"
			| "LPT²"
			| "LPT³"
	);
	if reserved {
		return Err("is a reserved Windows device name");
	}
	Ok(())
}

fn create_output_dirs(entries: &mut [GmaEntry], out: &Path, bad_names: &mut u64) -> Result<(), FastGmadError> {
	profiling::scope!("create_output_dirs");
	let mut dir_results: HashMap<PathBuf, bool> = HashMap::new();
	let mut badnames_needed = false;
	for entry in entries {
		let Some(parent) = entry.path.parent() else {
			continue;
		};
		let parent = parent.to_path_buf();
		let created = match dir_results.get(&parent) {
			Some(&created) => created,
			None => {
				let created = match std::fs::create_dir_all(&parent) {
					Ok(()) => true,
					Err(e) => {
						log::warn!("Failed to create directory \"{}\": {}", parent.display(), e);
						false
					}
				};
				dir_results.insert(parent, created);
				created
			}
		};
		if !created {
			let path = out.join(BADNAMES_DIR).join(format!("{bad_names}.unk"));
			log::warn!(
				"Entry \"{}\" has a parent directory that cannot be created, writing to {BADNAMES_DIR}/{bad_names}.unk",
				entry.path.display()
			);
			entry.path = path;
			*bad_names += 1;
			badnames_needed = true;
		}
	}
	if badnames_needed {
		let badnames = out.join(BADNAMES_DIR);
		std::fs::create_dir_all(&badnames).map_err(|e| FastGmadError::io(e, "creating directory", Some(&badnames)))?;
	}
	Ok(())
}

struct GmaEntry {
	path: PathBuf,
	offset: u64,
	size: u64,
	crc: u32,
}

pub fn extract_gma(conf: &ExtractGmaConfig, r: &mut impl BufRead) -> Result<ExtractSummary, FastGmadError> {
	profiling::scope!("extract_gma");
	validate_output_path(conf)?;
	let (title, addon_json) = read_header(r)?;
	{
		profiling::scope!("create_output_dir");
		std::fs::create_dir_all(&conf.out).map_err(|e| FastGmadError::io(e, "creating output directory", Some(&conf.out)))?;
	}
	write_addon_json(conf, &title, &addon_json)?;
	let (mut entries, mut bad_names) = read_index(conf, r)?;
	create_output_dirs(&mut entries, &conf.out, &mut bad_names)?;

	let tally = CrcTally::default();
	if conf.max_io_threads.get() == 1 {
		write_entries_sequential(r, &entries, &tally)?;
	} else {
		write_entries_parallel(conf, r, &entries, &tally)?;
	}

	log::info!("Extracted {} entries ({})", entries.len(), human_bytes(total_size(&entries)));
	summary(conf, entries.len(), bad_names, &tally)
}

fn total_size(entries: &[GmaEntry]) -> u64 {
	entries.iter().map(|e| e.size).sum()
}

pub fn extract_gma_file(conf: &ExtractGmaConfig, path: &Path) -> Result<ExtractSummary, FastGmadError> {
	profiling::scope!("extract_gma_file");
	validate_output_path(conf)?;
	let file = {
		profiling::scope!("open_gma");
		File::open(path).map_err(|e| FastGmadError::io(e, "opening GMA file", Some(path)))?
	};
	let mut r = BufReader::with_capacity(1 << 20, file);

	let (title, addon_json) = read_header(&mut r)?;
	{
		profiling::scope!("create_output_dir");
		std::fs::create_dir_all(&conf.out).map_err(|e| FastGmadError::io(e, "creating output directory", Some(&conf.out)))?;
	}
	write_addon_json(conf, &title, &addon_json)?;
	let (mut entries, mut bad_names) = read_index(conf, &mut r)?;
	let data_start = {
		profiling::scope!("locate_data");
		r.stream_position()
			.map_err(|e| FastGmadError::io(e, "locating GMA data block", Some(path)))?
	};
	for entry in &mut entries {
		entry.offset = entry
			.offset
			.checked_add(data_start)
			.ok_or_else(|| gma_err("GMA file index is too large"))?;
	}
	create_output_dirs(&mut entries, &conf.out, &mut bad_names)?;
	let tally = CrcTally::default();
	if conf.max_io_threads.get() == 1 || entries.len() <= 1 {
		profiling::scope!("write_entries_single_thread");
		let file = r.into_inner();
		let failed_writes = AtomicUsize::new(0);
		let mut scratch = Vec::new();
		for (index, entry) in entries.iter().enumerate() {
			write_entry_at(&file, entry, &mut scratch, &failed_writes, &tally, index)?;
		}
		finish_failed_writes(failed_writes.load(Ordering::Relaxed))?;
	} else {
		drop(r);
		extract_entries_parallel(conf, path, &entries, &tally)?;
	}

	log::info!("Extracted {} entries ({})", entries.len(), human_bytes(total_size(&entries)));
	summary(conf, entries.len(), bad_names, &tally)
}

fn write_entries_sequential(r: &mut impl BufRead, entries: &[GmaEntry], tally: &CrcTally) -> Result<(), FastGmadError> {
	profiling::scope!("write_entries_sequential");
	let mut failed_writes = 0usize;
	let mut scratch = Vec::new();
	for (index, entry) in entries.iter().enumerate() {
		write_entry_streaming(r, entry, index, &mut scratch, &mut failed_writes, tally)?;
	}
	finish_failed_writes(failed_writes)
}

fn write_entry_streaming(
	r: &mut impl BufRead,
	entry: &GmaEntry,
	index: usize,
	scratch: &mut Vec<u8>,
	failed_writes: &mut usize,
	tally: &CrcTally,
) -> Result<(), FastGmadError> {
	profiling::scope!("write_entry_streaming");
	let path = entry.path.as_path();
	let crc = entry.crc;
	let size = entry.size;
	let mut file = match File::create(path) {
		Ok(f) => f,
		Err(e) => {
			log::warn!("Failed to create \"{}\": {}", path.display(), e);
			*failed_writes += 1;
			r.skip(size).map_err(|e| entry_truncated(e, path))?;
			return Ok(());
		}
	};

	let mut hasher = crc32fast::Hasher::new();
	let mut remaining = size;
	while remaining > 0 {
		let chunk_size = remaining.min(COPY_CHUNK) as usize;
		let mut filled: usize;
		let mut direct = false;
		let mut write_res = Ok(());
		{
			let available = loop {
				match r.fill_buf() {
					Ok(buf) => break buf,
					Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
					Err(e) => return Err(entry_truncated(e, path)),
				}
			};
			if available.is_empty() {
				return Err(entry_truncated(std::io::Error::from(std::io::ErrorKind::UnexpectedEof), path));
			}
			if available.len() >= chunk_size {
				hasher.update(&available[..chunk_size]);
				write_res = file.write_all(&available[..chunk_size]);
				filled = chunk_size;
				direct = true;
			} else {
				if scratch.len() < chunk_size {
					scratch.resize(chunk_size, 0);
				}
				filled = available.len();
				scratch[..filled].copy_from_slice(available);
			}
			r.consume(filled);
		}
		if !direct {
			while filled < chunk_size {
				let n = {
					let available = loop {
						match r.fill_buf() {
							Ok(buf) => break buf,
							Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
							Err(e) => return Err(entry_truncated(e, path)),
						}
					};
					if available.is_empty() {
						return Err(entry_truncated(std::io::Error::from(std::io::ErrorKind::UnexpectedEof), path));
					}
					let n = available.len().min(chunk_size - filled);
					scratch[filled..filled + n].copy_from_slice(&available[..n]);
					n
				};
				r.consume(n);
				filled += n;
			}
			let chunk = &scratch[..chunk_size];
			hasher.update(chunk);
			write_res = file.write_all(chunk);
		}
		remaining -= chunk_size as u64;
		if let Err(e) = write_res {
			log::warn!("Failed to write \"{}\": {}", path.display(), e);
			*failed_writes += 1;
			r.skip(remaining).map_err(|e| entry_truncated(e, path))?;
			return Ok(());
		}
	}

	if let Err(e) = file.flush() {
		log::warn!("Failed to write \"{}\": {}", path.display(), e);
		*failed_writes += 1;
		return Ok(());
	}
	verify_crc(path, crc, hasher.finalize(), tally, index);
	Ok(())
}

fn queue_cost(entry: &GmaEntry) -> Option<usize> {
	if entry.size > isize::MAX as u64 {
		return None;
	}
	usize::try_from(entry.size).ok()?.checked_add(QUEUE_ENTRY_OVERHEAD)
}

fn allocate_queued_buffer(size: u64) -> Vec<u8> {
	let size = usize::try_from(size).expect("queued entry size fits in memory");
	vec![0u8; size]
}

fn write_entries_parallel(conf: &ExtractGmaConfig, r: &mut impl BufRead, entries: &[GmaEntry], tally: &CrcTally) -> Result<(), FastGmadError> {
	profiling::scope!("write_entries_parallel");
	struct State {
		queue: VecDeque<(usize, Vec<u8>)>,
		mem_used: usize,
		failed_writes: usize,
		producer_done: bool,
	}

	let state = Mutex::new(State {
		queue: VecDeque::new(),
		mem_used: 0,
		failed_writes: 0,
		producer_done: false,
	});
	let queue_cv = Condvar::new();
	let mem_cv = Condvar::new();

	struct ProducerGuard<'a> {
		state: &'a Mutex<State>,
		queue_cv: &'a Condvar,
		mem_cv: &'a Condvar,
	}
	impl Drop for ProducerGuard<'_> {
		fn drop(&mut self) {
			let mut s = self.state.lock().unwrap();
			s.producer_done = true;
			drop(s);
			self.queue_cv.notify_all();
			self.mem_cv.notify_all();
		}
	}

	let mut inline_failed_writes = 0usize;
	let mut scratch = Vec::new();
	let cap = conf.max_io_memory_usage.get();
	let queued_entries = entries.iter().filter(|entry| queue_cost(entry).is_some_and(|cost| cost <= cap)).count();
	let worker_count = conf.max_io_threads.get().min(MAX_IO_THREADS).min(queued_entries);

	let result = std::thread::scope(|s| -> Result<(), FastGmadError> {
		let _guard = ProducerGuard {
			state: &state,
			queue_cv: &queue_cv,
			mem_cv: &mem_cv,
		};

		for _ in 0..worker_count {
			std::thread::Builder::new()
				.spawn_scoped(s, || {
					profiling::scope!("stdin_worker");
					loop {
						let (index, buf) = {
							let mut s = state.lock().unwrap();
							loop {
								if s.producer_done && s.queue.is_empty() {
									return;
								}
								if let Some(item) = s.queue.pop_front() {
									break item;
								}
								s = queue_cv.wait(s).unwrap();
							}
						};
						let entry = &entries[index];
						let path = entry.path.as_path();

						let res = {
							profiling::scope!("stdin_write_entry");
							std::fs::write(path, &buf)
						};
						if res.is_ok() {
							profiling::scope!("stdin_verify_crc");
							verify_crc(path, entry.crc, crc32fast::hash(&buf), tally, index);
						}
						drop(buf);
						let mut s = state.lock().unwrap();
						if let Some(cost) = queue_cost(entry) {
							s.mem_used = s.mem_used.saturating_sub(cost);
						}
						if let Err(e) = res {
							s.failed_writes += 1;
							log::warn!("Failed to write \"{}\": {}", path.display(), e);
						}
						drop(s);
						mem_cv.notify_one();
					}
				})
				.map_err(|e| FastGmadError::io(e, "spawning worker thread", None))?;
		}

		for (index, entry) in entries.iter().enumerate() {
			let Some(cost) = queue_cost(entry).filter(|cost| *cost <= cap) else {
				write_entry_streaming(r, entry, index, &mut scratch, &mut inline_failed_writes, tally)?;
				continue;
			};

			{
				profiling::scope!("queue_wait_memory");
				let mut s = state.lock().unwrap();
				while s.mem_used.saturating_add(cost) > cap {
					s = mem_cv.wait(s).unwrap();
				}
				s.mem_used += cost;
			}

			let buf = {
				profiling::scope!("stdin_read_entry");
				let mut buf = allocate_queued_buffer(entry.size);
				r.read_exact(&mut buf).map_err(|e| entry_truncated(e, &entry.path))?;
				buf
			};

			{
				profiling::scope!("stdin_enqueue");
				let mut s = state.lock().unwrap();
				s.queue.push_back((index, buf));
				drop(s);
				queue_cv.notify_one();
			}
		}

		Ok(())
	});

	result?;

	let mut s = state.lock().unwrap();
	s.failed_writes += inline_failed_writes;
	finish_failed_writes(s.failed_writes)
}

fn extract_entries_parallel(conf: &ExtractGmaConfig, gma_path: &Path, entries: &[GmaEntry], tally: &CrcTally) -> Result<(), FastGmadError> {
	profiling::scope!("extract_entries_parallel");
	let worker_count = conf.max_io_threads.get().min(MAX_IO_THREADS).min(entries.len());
	if worker_count == 0 {
		return Ok(());
	}
	let next_entry = AtomicUsize::new(0);
	let failed_writes = AtomicUsize::new(0);
	let stop = AtomicBool::new(false);
	let read_error: Mutex<Option<(usize, FastGmadError)>> = Mutex::new(None);

	let spawn_result = std::thread::scope(|s| -> Result<(), FastGmadError> {
		for _ in 0..worker_count {
			std::thread::Builder::new()
				.spawn_scoped(s, || {
					profiling::scope!("file_worker");
					let file = match File::open(gma_path) {
						Ok(f) => f,
						Err(e) => {
							let mut slot = read_error.lock().unwrap();
							if slot.as_ref().is_none_or(|(existing, _)| 0 < *existing) {
								*slot = Some((0, FastGmadError::io(e, "opening GMA file", Some(gma_path))));
							}
							drop(slot);
							stop.store(true, Ordering::Release);
							return;
						}
					};

					let mut scratch: Vec<u8> = Vec::new();
					loop {
						if stop.load(Ordering::Acquire) {
							return;
						}
						let index = next_entry.fetch_add(1, Ordering::Relaxed);
						let Some(entry) = entries.get(index) else {
							return;
						};
						if let Err(e) = write_entry_at(&file, entry, &mut scratch, &failed_writes, tally, index) {
							let mut slot = read_error.lock().unwrap();
							if slot.as_ref().is_none_or(|(existing, _)| index < *existing) {
								*slot = Some((index, e));
							}
							drop(slot);
							stop.store(true, Ordering::Release);
							return;
						}
					}
				})
				.map_err(|e| {
					stop.store(true, Ordering::Release);
					FastGmadError::io(e, "spawning worker thread", None)
				})?;
		}
		Ok(())
	});
	spawn_result?;

	if let Some((_, e)) = read_error.into_inner().unwrap() {
		return Err(e);
	}
	finish_failed_writes(failed_writes.load(Ordering::Relaxed))
}

fn validate_entry_range(file: &File, path: &Path, mut position: u64, mut remaining: u64, scratch: &mut Vec<u8>) -> Result<(), FastGmadError> {
	while remaining > 0 {
		let chunk = remaining.min(COPY_CHUNK) as usize;
		if scratch.len() < chunk {
			scratch.resize(chunk, 0);
		}
		read_exact_at(file, &mut scratch[..chunk], position).map_err(|e| entry_truncated(e, path))?;
		position += chunk as u64;
		remaining -= chunk as u64;
	}
	Ok(())
}

fn write_entry_at(
	file: &File,
	entry: &GmaEntry,
	scratch: &mut Vec<u8>,
	failed_writes: &AtomicUsize,
	tally: &CrcTally,
	index: usize,
) -> Result<(), FastGmadError> {
	write_entry_at_with(file, entry, scratch, failed_writes, tally, index, |path| File::create(path))
}

fn write_entry_at_with<W: Write>(
	file: &File,
	entry: &GmaEntry,
	scratch: &mut Vec<u8>,
	failed_writes: &AtomicUsize,
	tally: &CrcTally,
	index: usize,
	create: impl FnOnce(&Path) -> std::io::Result<W>,
) -> Result<(), FastGmadError> {
	profiling::scope!("write_entry_at");
	let path = entry.path.as_path();
	let mut out = match create(path) {
		Ok(f) => f,
		Err(e) => {
			log::warn!("Failed to create \"{}\": {}", path.display(), e);
			failed_writes.fetch_add(1, Ordering::Relaxed);
			validate_entry_range(file, path, entry.offset, entry.size, scratch)?;
			return Ok(());
		}
	};

	let mut hasher = crc32fast::Hasher::new();
	let mut remaining = entry.size;
	let mut position = entry.offset;
	while remaining > 0 {
		let chunk = remaining.min(COPY_CHUNK) as usize;
		if scratch.len() < chunk {
			scratch.resize(chunk, 0);
		}
		read_exact_at(file, &mut scratch[..chunk], position).map_err(|e| entry_truncated(e, path))?;
		position += chunk as u64;
		remaining -= chunk as u64;
		if let Err(e) = out.write_all(&scratch[..chunk]) {
			log::warn!("Failed to write \"{}\": {}", path.display(), e);
			failed_writes.fetch_add(1, Ordering::Relaxed);
			validate_entry_range(file, path, position, remaining, scratch)?;
			return Ok(());
		}
		hasher.update(&scratch[..chunk]);
	}
	verify_crc(path, entry.crc, hasher.finalize(), tally, index);
	Ok(())
}

fn verify_crc(path: &Path, expected: u32, actual: u32, tally: &CrcTally, index: usize) {
	if expected == 0 {
		return;
	}
	tally.checked.fetch_add(1, Ordering::Relaxed);
	if actual == expected {
		return;
	}
	tally.mismatched.fetch_add(1, Ordering::Relaxed);
	{
		let mut first = tally.first_mismatch.lock().unwrap();
		let replace = match first.as_ref() {
			Some((existing, _)) => index < *existing,
			None => true,
		};
		if replace {
			*first = Some((index, path.to_path_buf()));
		}
	}
	log::warn!("CRC mismatch for \"{}\": stored {expected:08x}, computed {actual:08x}", path.display());
}

fn summary(conf: &ExtractGmaConfig, entries: usize, bad_names: u64, tally: &CrcTally) -> Result<ExtractSummary, FastGmadError> {
	let crc_mismatch = tally.mismatched.load(Ordering::Relaxed);
	if conf.strict && crc_mismatch > 0 {
		let first = tally.first_mismatch.lock().unwrap();
		let name = &first.as_ref().expect("every mismatch records its path").1.display();
		let others = if crc_mismatch > 1 {
			format!(" and {} more", crc_mismatch - 1)
		} else {
			String::new()
		};
		return Err(gma_err(format!("CRC mismatch for \"{name}\"{others}")));
	}
	Ok(ExtractSummary {
		v: SUMMARY_VERSION,
		entries,
		bad_names,
		crc_checked: tally.checked.load(Ordering::Relaxed),
		crc_mismatch,
	})
}

#[cfg(unix)]
fn read_exact_at(file: &File, mut buf: &mut [u8], mut position: u64) -> std::io::Result<()> {
	use std::os::unix::fs::FileExt;
	while !buf.is_empty() {
		match file.read_at(buf, position) {
			Ok(0) => return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "unexpected end of file")),
			Ok(n) => {
				buf = &mut buf[n..];
				position += n as u64;
			}
			Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
			Err(e) => return Err(e),
		}
	}
	Ok(())
}

#[cfg(windows)]
fn read_exact_at(file: &File, mut buf: &mut [u8], mut position: u64) -> std::io::Result<()> {
	use std::os::windows::fs::FileExt;
	while !buf.is_empty() {
		match file.seek_read(buf, position) {
			Ok(0) => return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "unexpected end of file")),
			Ok(n) => {
				buf = &mut buf[n..];
				position += n as u64;
			}
			Err(e) => return Err(e),
		}
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn bad_names_path(out: &Path, index: u64) -> PathBuf {
		out.join("badnames").join(format!("{index}.unk"))
	}

	#[test]
	#[cfg(windows)]
	fn windows_console_device_names_and_trimmed_stems_go_to_badnames() {
		let out = Path::new("out");
		let mut bad_names = 0;
		let mut seen = HashSet::new();
		for (index, raw) in [b"CONIN$".as_slice(), b"conout$.txt", b"NUL .txt", b"NUL  .txt"].into_iter().enumerate() {
			assert_eq!(entry_path(out, raw, &mut bad_names, &mut seen), bad_names_path(out, index as u64));
			assert_eq!(bad_names, index as u64 + 1);
		}
		assert_eq!(entry_path(out, b"lua/ok.lua", &mut bad_names, &mut seen), out.join("lua/ok.lua"));
		assert_eq!(bad_names, 4);
		assert!(validate_windows_component("CONIN$").is_err());
		assert!(validate_windows_component("conout$.txt").is_err());
		assert!(validate_windows_component("NUL .txt").is_err());
		assert!(validate_windows_component("normal.txt").is_ok());
	}

	#[test]
	fn reserved_top_level_output_names_go_to_badnames() {
		let out = Path::new("out");
		let mut bad_names = 0;
		let mut seen = HashSet::new();
		let reserved = [b"addon.json".as_slice(), b"addon.json/nested.txt", b"badnames", b"badnames/file.txt"];
		for (index, raw) in reserved.into_iter().enumerate() {
			assert_eq!(entry_path(out, raw, &mut bad_names, &mut seen), bad_names_path(out, index as u64));
			assert_eq!(bad_names, index as u64 + 1);
		}
		assert_eq!(entry_path(out, b"addons.json", &mut bad_names, &mut seen), out.join("addons.json"));
		assert_eq!(entry_path(out, b"addon.json.bak", &mut bad_names, &mut seen), out.join("addon.json.bak"));
		assert_eq!(bad_names, 4);
	}

	#[test]
	#[cfg(any(windows, target_os = "macos"))]
	fn reserved_top_level_output_names_ignore_case() {
		let out = Path::new("out");
		let mut bad_names = 0;
		let mut seen = HashSet::new();
		let reserved = [b"ADDON.JSON".as_slice(), b"Addon.Json/nested.txt", b"BADNAMES", b"BadNames/file.txt"];
		for (index, raw) in reserved.into_iter().enumerate() {
			assert_eq!(entry_path(out, raw, &mut bad_names, &mut seen), bad_names_path(out, index as u64));
			assert_eq!(bad_names, index as u64 + 1);
		}
	}

	#[test]
	fn macos_path_key_folds_unicode_aliases() {
		assert_eq!(macos_path_key("café.txt"), macos_path_key("cafe\u{301}.txt"));
		assert_eq!(macos_path_key("CAFÉ.TXT"), macos_path_key("café.txt"));
		assert_eq!(macos_path_key("badnameſ"), macos_path_key("badnames"));
		assert_eq!(macos_path_key("ς.txt"), macos_path_key("σ.txt"));
		assert_eq!(macos_path_key("ß.txt"), macos_path_key("ẞ.txt"));
		assert_eq!(macos_path_key("ß.txt"), "ss.txt");
		assert_eq!(macos_path_key("ẞ.txt"), "ss.txt");
		assert_ne!(macos_path_key("x².txt"), macos_path_key("x2.txt"));
	}

	#[test]
	fn windows_path_key_keeps_ntfs_distinct_letters() {
		assert_ne!(windows_path_key("ς.txt"), windows_path_key("σ.txt"));
		assert_ne!(windows_path_key("ſ.txt"), windows_path_key("s.txt"));
		assert_eq!(windows_path_key("a\\b.txt"), windows_path_key("a/b.txt"));
	}

	#[test]
	fn windows_path_key_matches_ntfs_distinctions() {
		assert_ne!(windows_path_key("ß.txt"), windows_path_key("ẞ.txt"));
		assert_ne!(windows_path_key("K.txt"), windows_path_key("k.txt"));
		assert_ne!(windows_path_key("ǅ.txt"), windows_path_key("ǆ.txt"));
		assert_ne!(windows_path_key("K.txt"), windows_path_key("K.txt"));
		assert_eq!(windows_path_key("Σ.txt"), windows_path_key("σ.txt"));
		assert_eq!(windows_path_key("Ǆ.txt"), windows_path_key("ǆ.txt"));
		assert_eq!(windows_path_key("AbC.txt"), windows_path_key("aBc.txt"));
	}

	#[test]
	fn posix_path_key_keeps_backslashes_literal() {
		assert_ne!(posix_path_key("a\\b.txt"), posix_path_key("a/b.txt"));
	}

	#[test]
	fn queued_buffer_capacity_matches_declared_size() {
		for size in [0u64, 1, 1024 * 1024 + 17, 16 * 1024 * 1024] {
			let buf = allocate_queued_buffer(size);
			assert_eq!(buf.len(), size as usize);
			assert_eq!(buf.capacity(), size as usize);
		}
	}

	struct FailingWriter;

	impl Write for FailingWriter {
		fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
			Err(std::io::Error::other("simulated write failure"))
		}

		fn flush(&mut self) -> std::io::Result<()> {
			Ok(())
		}
	}

	fn source_file(tag: &str, bytes: &[u8]) -> (PathBuf, File) {
		let path = std::env::temp_dir().join(format!("fastgmad-unit-{}-{tag}.gma", std::process::id()));
		let mut file = File::create(&path).unwrap();
		file.write_all(bytes).unwrap();
		file.flush().unwrap();
		drop(file);
		let file = File::open(&path).unwrap();
		(path, file)
	}

	#[test]
	fn positional_write_failure_with_valid_range_reports_generic_error() {
		let out = std::env::temp_dir().join(format!("fastgmad-unit-{}-pos-write-ok", std::process::id()));
		let _ = std::fs::remove_dir_all(&out);
		std::fs::create_dir_all(&out).unwrap();
		let (source_path, source) = source_file("pos-write-ok", b"data");
		let entry = GmaEntry {
			path: out.join("out.txt"),
			offset: 0,
			size: 4,
			crc: 0x1234_5678,
		};
		let mut scratch = Vec::new();
		let failed = AtomicUsize::new(0);
		let tally = CrcTally::default();

		write_entry_at_with(&source, &entry, &mut scratch, &failed, &tally, 0, |_| {
			Ok::<_, std::io::Error>(FailingWriter)
		})
		.unwrap();

		assert_eq!(failed.load(Ordering::Relaxed), 1);
		assert_eq!(tally.checked.load(Ordering::Relaxed), 0);
		let err = finish_failed_writes(failed.load(Ordering::Relaxed)).unwrap_err();
		assert!(format!("{err}").contains("failed to write"), "unexpected error: {err}");
		let _ = std::fs::remove_dir_all(&out);
		let _ = std::fs::remove_file(&source_path);
	}

	#[test]
	fn positional_write_failure_validates_truncated_remaining_range() {
		let out = std::env::temp_dir().join(format!("fastgmad-unit-{}-pos-write-truncated", std::process::id()));
		let _ = std::fs::remove_dir_all(&out);
		std::fs::create_dir_all(&out).unwrap();
		let source_bytes = vec![0xAB; COPY_CHUNK as usize + 10];
		let (source_path, source) = source_file("pos-write-truncated", &source_bytes);
		let entry = GmaEntry {
			path: out.join("cut.bin"),
			offset: 0,
			size: COPY_CHUNK + 100,
			crc: 0x1234_5678,
		};
		let mut scratch = Vec::new();
		let failed = AtomicUsize::new(0);
		let tally = CrcTally::default();

		let err = write_entry_at_with(&source, &entry, &mut scratch, &failed, &tally, 0, |_| {
			Ok::<_, std::io::Error>(FailingWriter)
		})
		.unwrap_err();

		let message = format!("{err}");
		assert!(matches!(err.kind, FastGmadErrorKind::InvalidGma(_)), "unexpected error: {message}");
		assert!(
			message.contains("truncated") && message.contains("cut.bin"),
			"unexpected error: {message}"
		);
		assert_eq!(failed.load(Ordering::Relaxed), 1);
		assert_eq!(tally.checked.load(Ordering::Relaxed), 0);
		let _ = std::fs::remove_dir_all(&out);
		let _ = std::fs::remove_file(&source_path);
	}
}

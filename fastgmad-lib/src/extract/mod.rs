use crate::{
	GMA_MAGIC, GMA_VERSION,
	error::{FastGmadError, FastGmadErrorKind},
	util::{BufReadEx, ReadSkip},
};
use std::{
	borrow::Cow,
	collections::{HashSet, VecDeque},
	fs::File,
	io::{BufRead, BufReader, BufWriter, Read, Seek, Write},
	path::{Component, Path, PathBuf},
	sync::{
		Condvar, Mutex,
		atomic::{AtomicBool, AtomicUsize, Ordering},
	},
};

mod conf;
pub use conf::ExtractGmaConfig;
#[cfg(feature = "binary")]
pub use conf::{ExtractGmadIn, PrintHelp};

const COPY_CHUNK: u64 = 1 << 20;
const SUMMARY_VERSION: u8 = 1;
const MAX_HEADER_STRING: usize = 8 * 1024 * 1024;
const MAX_ENTRY_NAME: usize = 64 * 1024;
const MAX_ENTRIES: usize = 1_000_000;
const MAX_IO_THREADS: usize = 64;
const QUEUE_ENTRY_OVERHEAD: usize = 128;
const STDIN_PREALLOC_LIMIT: u64 = 1 << 20;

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

fn write_addon_json(conf: &ExtractGmaConfig, title: &[u8], addon_json: &[u8]) -> Result<(), FastGmadError> {
	profiling::scope!("write_addon_json");
	log::debug!("Writing addon.json...");
	let path = conf.out.join("addon.json");
	let mut f = BufWriter::new(File::create(&path).map_err(|e| FastGmadError::io(e, "creating addon.json", Some(&path)))?);

	let res = if let Ok(mut kv) = serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(addon_json) {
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

fn path_key(path: &Path) -> String {
	let text = path.to_string_lossy().replace('\\', "/");
	if cfg!(any(windows, target_os = "macos")) {
		text.to_lowercase()
	} else {
		text
	}
}

fn is_reserved_badname_path(path: &Path) -> bool {
	let Some(Component::Normal(first)) = path.components().next() else {
		return false;
	};
	let Some(first) = first.to_str() else {
		return false;
	};
	if cfg!(any(windows, target_os = "macos")) {
		first.eq_ignore_ascii_case("badnames")
	} else {
		first == "badnames"
	}
}

fn entry_path(out: &Path, raw: &[u8], bad_names: &mut u64, seen: &mut HashSet<String>) -> PathBuf {
	let normalized = match normalize_entry_path(raw) {
		Ok(path) => path,
		Err(reason) => return bad_path(out, bad_names, reason, raw),
	};
	if is_reserved_badname_path(&normalized) {
		return bad_path(out, bad_names, "uses the reserved badnames folder", raw);
	}
	let key = path_key(&normalized);
	if !seen.insert(key) {
		return bad_path(out, bad_names, "is a duplicate entry", raw);
	}
	out.join(normalized)
}

fn bad_path(out: &Path, bad_names: &mut u64, reason: &str, raw: &[u8]) -> PathBuf {
	let path = out.join("badnames").join(format!("{bad_names}.unk"));
	log::warn!(
		"Entry name '{}' {reason}, writing to badnames/{bad_names}.unk",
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
	let stem = component.split('.').next().unwrap_or(component).to_uppercase();
	let reserved = matches!(
		stem.as_str(),
		"CON"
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

fn create_output_dirs(entries: &[GmaEntry]) -> Result<(), FastGmadError> {
	profiling::scope!("create_output_dirs");
	let mut dirs: HashSet<&Path> = HashSet::new();
	for entry in entries {
		if let Some(parent) = entry.path.parent() {
			dirs.insert(parent);
		}
	}
	for dir in dirs {
		std::fs::create_dir_all(dir).map_err(|e| FastGmadError::io(e, "creating directory", Some(dir)))?;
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
	let (title, addon_json) = read_header(r)?;
	{
		profiling::scope!("create_output_dir");
		std::fs::create_dir_all(&conf.out).map_err(|e| FastGmadError::io(e, "creating output directory", Some(&conf.out)))?;
	}
	write_addon_json(conf, &title, &addon_json)?;
	let (entries, bad_names) = read_index(conf, r)?;
	create_output_dirs(&entries)?;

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
	let (mut entries, bad_names) = read_index(conf, &mut r)?;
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
	create_output_dirs(&entries)?;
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
		let direct = {
			let available = r.fill_buf().map_err(|e| entry_truncated(e, path))?;
			available.len() >= chunk_size
		};
		let (chunk, write_res) = if direct {
			let (chunk, write_res) = {
				let available = r.fill_buf().map_err(|e| entry_truncated(e, path))?;
				hasher.update(&available[..chunk_size]);
				(chunk_size, file.write_all(&available[..chunk_size]))
			};
			r.consume(chunk);
			(chunk, write_res)
		} else {
			if scratch.len() < chunk_size {
				scratch.resize(chunk_size, 0);
			}
			let mut filled = 0usize;
			while filled < chunk_size {
				let n = {
					let available = r.fill_buf().map_err(|e| entry_truncated(e, path))?;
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
			(chunk_size, file.write_all(chunk))
		};
		remaining -= chunk as u64;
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
	usize::try_from(entry.size).ok()?.checked_add(QUEUE_ENTRY_OVERHEAD)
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
				let mut buf = Vec::with_capacity(entry.size.min(STDIN_PREALLOC_LIMIT) as usize);
				(&mut *r)
					.take(entry.size)
					.read_to_end(&mut buf)
					.map_err(|e| entry_truncated(e, &entry.path))?;
				if buf.len() as u64 != entry.size {
					return Err(gma_err(format!("GMA is truncated, entry \"{}\" is cut short", entry.path.display())));
				}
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
	let read_error: Mutex<Option<FastGmadError>> = Mutex::new(None);

	let spawn_result = std::thread::scope(|s| -> Result<(), FastGmadError> {
		for _ in 0..worker_count {
			std::thread::Builder::new()
				.spawn_scoped(s, || {
					profiling::scope!("file_worker");
					let file = match File::open(gma_path) {
						Ok(f) => f,
						Err(e) => {
							read_error
								.lock()
								.unwrap()
								.get_or_insert(FastGmadError::io(e, "opening GMA file", Some(gma_path)));
							stop.store(true, Ordering::Relaxed);
							return;
						}
					};

					let mut scratch: Vec<u8> = Vec::new();
					loop {
						if stop.load(Ordering::Relaxed) {
							return;
						}
						let index = next_entry.fetch_add(1, Ordering::Relaxed);
						let Some(entry) = entries.get(index) else {
							return;
						};
						if let Err(e) = write_entry_at(&file, entry, &mut scratch, &failed_writes, tally, index) {
							read_error.lock().unwrap().get_or_insert(e);
							stop.store(true, Ordering::Relaxed);
							return;
						}
					}
				})
				.map_err(|e| {
					stop.store(true, Ordering::Relaxed);
					FastGmadError::io(e, "spawning worker thread", None)
				})?;
		}
		Ok(())
	});
	spawn_result?;

	if let Some(e) = read_error.into_inner().unwrap() {
		return Err(e);
	}
	finish_failed_writes(failed_writes.load(Ordering::Relaxed))
}

fn write_entry_at(
	file: &File,
	entry: &GmaEntry,
	scratch: &mut Vec<u8>,
	failed_writes: &AtomicUsize,
	tally: &CrcTally,
	index: usize,
) -> Result<(), FastGmadError> {
	profiling::scope!("write_entry_at");
	let path = entry.path.as_path();
	let mut out = match File::create(path) {
		Ok(f) => f,
		Err(e) => {
			log::warn!("Failed to create \"{}\": {}", path.display(), e);
			failed_writes.fetch_add(1, Ordering::Relaxed);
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
		hasher.update(&scratch[..chunk]);
		if let Err(e) = out.write_all(&scratch[..chunk]) {
			log::warn!("Failed to write \"{}\": {}", path.display(), e);
			failed_writes.fetch_add(1, Ordering::Relaxed);
			return Ok(());
		}
		position += chunk as u64;
		remaining -= chunk as u64;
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

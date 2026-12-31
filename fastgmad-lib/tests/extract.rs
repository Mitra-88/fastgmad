use fastgmad::extract::{ExtractGmaConfig, extract_gma, extract_gma_file};
use serde::Deserialize;
use std::{
	io::{BufRead, BufReader, Cursor, Read, Write},
	num::NonZeroUsize,
	path::{Path, PathBuf},
};

fn push_nul_bytes(buf: &mut Vec<u8>, s: &[u8]) {
	buf.extend_from_slice(s);
	buf.push(0);
}

fn push_nul(buf: &mut Vec<u8>, s: &str) {
	push_nul_bytes(buf, s.as_bytes());
}

fn build_gma_from(entries: &[(&str, &[u8])]) -> Vec<u8> {
	let with_crc: Vec<(&str, &[u8], u32)> = entries.iter().map(|(name, data)| (*name, *data, 0)).collect();
	build_gma_with_crc(&with_crc)
}

fn build_gma_with_crc(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
	build_gma_with_meta("Test Addon", b"{}", entries)
}

fn build_gma_with_meta(title: &str, addon_json: &[u8], entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
	let mut b = Vec::new();
	b.extend_from_slice(b"GMAD");
	b.push(3);
	b.extend_from_slice(&0u64.to_le_bytes());
	b.extend_from_slice(&0u64.to_le_bytes());
	b.push(0);
	push_nul(&mut b, title);
	push_nul_bytes(&mut b, addon_json);
	push_nul(&mut b, "author");
	b.extend_from_slice(&0u32.to_le_bytes());

	for (i, (name, data, crc)) in entries.iter().enumerate() {
		b.extend_from_slice(&(i as u32 + 1).to_le_bytes());
		push_nul(&mut b, name);
		b.extend_from_slice(&(data.len() as u64).to_le_bytes());
		b.extend_from_slice(&crc.to_le_bytes());
	}
	b.extend_from_slice(&0u32.to_le_bytes());
	for (_, data, _) in entries {
		b.extend_from_slice(data);
	}
	b
}

#[allow(clippy::too_many_arguments)]
fn build_gma_full(
	version: u8,
	required_content: &[&str],
	steam_id: u64,
	timestamp: u64,
	author: &str,
	addon_version: u32,
	entries: &[(u32, &str, &[u8], u32)],
) -> Vec<u8> {
	let mut b = Vec::new();
	b.extend_from_slice(b"GMAD");
	b.push(version);
	b.extend_from_slice(&steam_id.to_le_bytes());
	b.extend_from_slice(&timestamp.to_le_bytes());
	if version > 1 {
		for item in required_content {
			push_nul(&mut b, item);
		}
		b.push(0);
	}
	push_nul(&mut b, "Test Addon");
	push_nul(&mut b, "{}");
	push_nul(&mut b, author);
	b.extend_from_slice(&addon_version.to_le_bytes());
	for (file_id, name, data, crc) in entries {
		b.extend_from_slice(&file_id.to_le_bytes());
		push_nul(&mut b, name);
		b.extend_from_slice(&(data.len() as u64).to_le_bytes());
		b.extend_from_slice(&crc.to_le_bytes());
	}
	b.extend_from_slice(&0u32.to_le_bytes());
	for (_, _, data, _) in entries {
		b.extend_from_slice(data);
	}
	b
}

fn build_gma_version(version: u8, required_content: &[&str], entries: &[(&str, &[u8])]) -> Vec<u8> {
	let indexed: Vec<(u32, &str, &[u8], u32)> = entries
		.iter()
		.enumerate()
		.map(|(index, (name, data))| (index as u32 + 1, *name, *data, 0))
		.collect();
	build_gma_full(version, required_content, 0, 0, "author", 0, &indexed)
}

fn write_gma(tag: &str, bytes: &[u8]) -> PathBuf {
	let path = temp_out(tag).with_extension("gma");
	std::fs::write(&path, bytes).unwrap();
	path
}

fn crc_mismatch_gma(entry: &str) -> Vec<u8> {
	build_gma_with_crc(&[(entry, b"hello", crc32fast::hash(b"hello") ^ 1)])
}

fn build_gma() -> Vec<u8> {
	build_gma_from(&[
		("lua/test.lua", b"hello"),
		("sub/dir/bin.png", &[1, 2, 3, 4, 5]),
		("../evil.txt", b"evil"),
		("lua/test.lua", b"duplicate"),
	])
}

fn temp_out(tag: &str) -> PathBuf {
	let dir = std::env::temp_dir().join(format!("fastgmad-test-{}-{tag}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	dir
}

fn test_conf(out: &Path, threads: usize) -> ExtractGmaConfig {
	ExtractGmaConfig {
		out: out.to_path_buf(),
		max_io_threads: threads.try_into().unwrap(),
		..Default::default()
	}
}

fn assert_extracted(out: &Path) {
	assert_eq!(std::fs::read(out.join("lua/test.lua")).unwrap(), b"hello");
	assert_eq!(std::fs::read(out.join("sub/dir/bin.png")).unwrap(), &[1, 2, 3, 4, 5][..]);
	assert_eq!(std::fs::read(out.join("badnames/0.unk")).unwrap(), b"evil");
	assert_eq!(std::fs::read(out.join("badnames/1.unk")).unwrap(), b"duplicate");
	let json = std::fs::read_to_string(out.join("addon.json")).unwrap();
	assert!(json.contains("Test Addon"));
}

#[test]
fn default_config_with_empty_output_path_is_rejected() {
	struct CwdGuard(PathBuf);
	impl Drop for CwdGuard {
		fn drop(&mut self) {
			let _ = std::env::set_current_dir(&self.0);
		}
	}

	let sandbox = temp_out("empty-out-sandbox");
	std::fs::create_dir_all(&sandbox).unwrap();
	let gma = build_gma();
	let gma_path = write_gma("empty-out-gma", &gma);
	let guard = CwdGuard(std::env::current_dir().unwrap());
	std::env::set_current_dir(&sandbox).unwrap();
	let results = [
		extract_gma(&ExtractGmaConfig::default(), &mut Cursor::new(gma.clone())),
		extract_gma_file(&ExtractGmaConfig::default(), &gma_path),
	];
	for (index, result) in results.into_iter().enumerate() {
		let err = result.expect_err("empty output path must fail");
		assert!(format!("{err}").contains("output path is empty"), "case {index}: unexpected error: {err}");
	}
	assert_eq!(
		std::fs::read_dir(&sandbox).unwrap().count(),
		0,
		"empty output path wrote files into the current directory"
	);
	drop(guard);
	let _ = std::fs::remove_dir_all(&sandbox);
	let _ = std::fs::remove_file(&gma_path);
}

#[test]
fn extracts_from_stream() {
	let out = temp_out("stream");
	extract_gma(&test_conf(&out, 4), &mut Cursor::new(build_gma())).unwrap();
	assert_extracted(&out);
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn extracts_from_file() {
	let out = temp_out("file");
	let gma_path = temp_out("gma").with_extension("gma");
	std::fs::create_dir_all(&out).unwrap();
	std::fs::write(&gma_path, build_gma()).unwrap();

	extract_gma_file(&test_conf(&out, 4), &gma_path).unwrap();
	assert_extracted(&out);
	let _ = std::fs::remove_dir_all(&out);
	let _ = std::fs::remove_file(&gma_path);
}

#[test]
fn rejects_truncated_gma() {
	let mut gma = build_gma();
	gma.truncate(gma.len() - 2);
	let out = temp_out("truncated");
	let err = extract_gma(&test_conf(&out, 4), &mut Cursor::new(gma)).unwrap_err();
	assert!(format!("{err}").contains("truncated"), "unexpected error: {err}");
}

#[test]
fn rejects_bad_magic() {
	let mut gma = build_gma_from(&[("a.txt", b"hello")]);
	gma[..4].copy_from_slice(b"BAD!");
	let out = temp_out("bad-magic");
	let err = extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap_err();
	assert!(format!("{err}").contains("bad magic"), "unexpected error: {err}");
	assert!(!out.exists());
}

#[test]
fn accepts_versions_one_to_three_with_required_content() {
	let cases: &[(u8, &[&str])] = &[(1, &[]), (2, &["gameinfo.txt", "models/foo.mdl"]), (3, &["gameinfo.txt"])];
	for &(version, required_content) in cases {
		let gma = build_gma_version(version, required_content, &[("a.txt", b"hello")]);
		let out = temp_out(&format!("version-{version}"));
		let summary = extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap();
		assert_eq!(std::fs::read(out.join("a.txt")).unwrap(), b"hello", "version {version}");
		assert_eq!((summary.entries, summary.bad_names), (1, 0), "version {version}");
		let _ = std::fs::remove_dir_all(&out);
	}
}

#[test]
fn rejects_version_above_supported() {
	let gma = build_gma_full(4, &[], 0, 0, "author", 0, &[(1, "a.txt", b"hello", 0)]);
	let out = temp_out("version-4");
	let err = extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap_err();
	assert!(format!("{err}").contains("unsupported GMA version 4"), "unexpected error: {err}");
	assert!(!out.exists());
}

#[test]
fn ignores_identity_author_and_addon_version_fields() {
	let entries = [(1u32, "a.txt", b"hello".as_slice(), 0u32)];
	let gma = build_gma_full(
		3,
		&["required/content.txt"],
		0x0123_4567_89AB_CDEF,
		0x1122_3344_5566_7788,
		"Different Author",
		4242,
		&entries,
	);
	let out = temp_out("header-fields");
	let summary = extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap();
	assert_eq!(std::fs::read(out.join("a.txt")).unwrap(), b"hello");
	assert_eq!((summary.entries, summary.bad_names), (1, 0));
	let json = std::fs::read_to_string(out.join("addon.json")).unwrap();
	assert!(json.contains("\"title\": \"Test Addon\""), "unexpected addon.json: {json}");
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn ignores_non_sequential_file_numbers() {
	let entries = [(42u32, "a.txt", b"A".as_slice(), 0u32), (7, "b.txt", b"B".as_slice(), 0u32)];
	let gma = build_gma_full(3, &[], 0, 0, "author", 0, &entries);
	let out = temp_out("odd-file-ids");
	let summary = extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap();
	assert_eq!(std::fs::read(out.join("a.txt")).unwrap(), b"A");
	assert_eq!(std::fs::read(out.join("b.txt")).unwrap(), b"B");
	assert_eq!((summary.entries, summary.bad_names), (2, 0));
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn missing_input_file_is_reported() {
	let missing = temp_out("missing-input").with_extension("gma");
	let _ = std::fs::remove_file(&missing);
	let out = temp_out("missing-input-out");
	let err = extract_gma_file(&test_conf(&out, 1), &missing).unwrap_err();
	assert!(format!("{err}").contains("opening GMA file"), "unexpected error: {err}");
	assert!(!out.exists());
}

#[test]
fn rooted_and_absolute_entry_names_go_to_badnames() {
	let mut bad_names: Vec<&str> = vec!["/absolute.txt"];
	#[cfg(windows)]
	{
		bad_names.extend([r"C:\absolute.txt", "C:/absolute.txt", r"\\server\share\file.txt"]);
	}
	let mut entries: Vec<(&str, &[u8])> = bad_names.iter().map(|name| (*name, b"bad".as_slice())).collect();
	entries.push(("ok.txt", b"ok".as_slice()));
	let out = temp_out("absolute-paths");
	let summary = extract_gma(&test_conf(&out, 1), &mut Cursor::new(build_gma_from(&entries))).unwrap();
	assert_eq!(std::fs::read(out.join("ok.txt")).unwrap(), b"ok");
	for index in 0..bad_names.len() {
		assert_eq!(
			std::fs::read(out.join("badnames").join(format!("{index}.unk"))).unwrap(),
			b"bad",
			"entry {index}"
		);
	}
	assert_eq!((summary.entries, summary.bad_names), (entries.len(), bad_names.len() as u64));
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn current_dir_components_are_normalized() {
	let gma = build_gma_from(&[("./a.txt", b"hello"), ("sub/./b.txt", b"world")]);
	let out = temp_out("dot-components");
	let summary = extract_gma(&test_conf(&out, 2), &mut Cursor::new(gma)).unwrap();
	assert_eq!(std::fs::read(out.join("a.txt")).unwrap(), b"hello");
	assert_eq!(std::fs::read(out.join("sub/b.txt")).unwrap(), b"world");
	assert_eq!((summary.entries, summary.bad_names, summary.crc_checked), (2, 0, 0));
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
#[cfg(windows)]
fn windows_case_insensitive_duplicate_goes_to_badnames() {
	let gma = build_gma_from(&[("a.txt", b"first"), ("A.TXT", b"second"), ("ok.txt", b"ok")]);
	let out = temp_out("windows-case-duplicate");
	let summary = extract_gma(&test_conf(&out, 2), &mut Cursor::new(gma)).unwrap();
	assert_eq!(std::fs::read(out.join("a.txt")).unwrap(), b"first");
	assert_eq!(std::fs::read(out.join("badnames/0.unk")).unwrap(), b"second");
	assert_eq!(std::fs::read(out.join("ok.txt")).unwrap(), b"ok");
	assert_eq!((summary.entries, summary.bad_names), (3, 1));
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
#[cfg(windows)]
fn windows_device_names_go_to_badnames() {
	let out = temp_out("devices");
	let gma = build_gma_from(&[("CON", b"c"), ("settings/nul.txt", b"n"), ("lua/ok.lua", b"ok")]);
	extract_gma(&test_conf(&out, 2), &mut Cursor::new(gma)).unwrap();
	assert_eq!(std::fs::read(out.join("badnames/0.unk")).unwrap(), b"c");
	assert_eq!(std::fs::read(out.join("badnames/1.unk")).unwrap(), b"n");
	assert_eq!(std::fs::read(out.join("lua/ok.lua")).unwrap(), b"ok");
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn blocked_parent_redirects_entry_to_badnames() {
	let out = temp_out("blocked-parent");
	std::fs::create_dir_all(&out).unwrap();
	std::fs::write(out.join("blocked"), b"existing file").unwrap();
	let gma = build_gma_from(&[("blocked/file.txt", b"bad"), ("ok/good.txt", b"good")]);
	let summary = extract_gma(&test_conf(&out, 2), &mut Cursor::new(gma)).unwrap();
	assert_eq!(std::fs::read(out.join("badnames/0.unk")).unwrap(), b"bad");
	assert_eq!(std::fs::read(out.join("ok/good.txt")).unwrap(), b"good");
	assert_eq!(std::fs::read(out.join("blocked")).unwrap(), b"existing file");
	assert_eq!((summary.entries, summary.bad_names), (2, 1));
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn overlong_parent_component_redirects_entry_to_badnames() {
	let out = temp_out("overlong-parent");
	let long_component = "a".repeat(300);
	let long_entry = format!("{long_component}/file.txt");
	let gma = build_gma_from(&[(long_entry.as_str(), b"bad"), ("ok/good.txt", b"good")]);
	let gma_path = write_gma("overlong-parent", &gma);
	let summary = extract_gma_file(&test_conf(&out, 1), &gma_path).unwrap();
	assert_eq!(std::fs::read(out.join("badnames/0.unk")).unwrap(), b"bad");
	assert_eq!(std::fs::read(out.join("ok/good.txt")).unwrap(), b"good");
	assert_eq!((summary.entries, summary.bad_names), (2, 1));
	let _ = std::fs::remove_dir_all(&out);
	let _ = std::fs::remove_file(&gma_path);
}

#[test]
fn overlong_leaf_component_redirects_entry_to_badnames() {
	let out = temp_out("overlong-leaf");
	let long_leaf = "a".repeat(300);
	let gma = build_gma_from(&[(long_leaf.as_str(), b"bad"), ("ok.txt", b"ok")]);
	let summary = extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap();
	assert_eq!(std::fs::read(out.join("badnames/0.unk")).unwrap(), b"bad");
	assert_eq!(std::fs::read(out.join("ok.txt")).unwrap(), b"ok");
	assert_eq!((summary.entries, summary.bad_names), (2, 1));
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn file_directory_prefix_conflicts_redirect_later_entry() {
	for (tag, entries, winner, winner_data, loser_data) in [
		(
			"file-first",
			[("a", b"file".as_slice()), ("a/b", b"nested".as_slice())],
			"a",
			b"file".as_slice(),
			b"nested".as_slice(),
		),
		(
			"dir-first",
			[("a/b", b"nested".as_slice()), ("a", b"file".as_slice())],
			"a/b",
			b"nested".as_slice(),
			b"file".as_slice(),
		),
	] {
		let out = temp_out(tag);
		let mut all = entries.to_vec();
		all.push(("ok.txt", b"ok"));
		let gma = build_gma_from(&all);
		let summary = extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap();
		assert_eq!(std::fs::read(out.join(winner)).unwrap(), winner_data, "{tag}");
		assert_eq!(std::fs::read(out.join("badnames/0.unk")).unwrap(), loser_data, "{tag}");
		assert_eq!(std::fs::read(out.join("ok.txt")).unwrap(), b"ok", "{tag}");
		assert_eq!((summary.entries, summary.bad_names), (3, 1), "{tag}");
		let _ = std::fs::remove_dir_all(&out);
	}
}

#[test]
fn unwritable_entry_keeps_stream_aligned() {
	let out = temp_out("blocked");
	std::fs::create_dir_all(out.join("blocker/file.bin")).unwrap();
	let gma = build_gma_from(&[("blocker/file.bin", b"BBBB"), ("after/ok.txt", b"good")]);
	let err = extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap_err();
	assert!(format!("{err}").contains("failed to write"), "unexpected error: {err}");
	assert_eq!(std::fs::read(out.join("after/ok.txt")).unwrap(), b"good");
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn counts_correct_crcs_and_skips_unrecorded() {
	let good = crc32fast::hash(b"hello");
	let gma = build_gma_with_crc(&[("a/good.txt", b"hello", good), ("b/unrecorded.txt", b"hello", 0)]);
	let gma_path = write_gma("crc-ok", &gma);
	let out = temp_out("crc-ok-out");

	let summary = extract_gma_file(&test_conf(&out, 4), &gma_path).unwrap();

	assert_eq!((summary.entries, summary.crc_checked, summary.crc_mismatch), (2, 1, 0));
	let _ = std::fs::remove_dir_all(&out);
	let _ = std::fs::remove_file(&gma_path);
}

#[test]
fn crc_mismatch_is_counted_and_the_file_is_written() {
	let gma = crc_mismatch_gma("a/bad.txt");
	let gma_path = write_gma("crc-bad", &gma);
	let out = temp_out("crc-bad-out");

	let summary = extract_gma_file(&test_conf(&out, 4), &gma_path).unwrap();

	assert_eq!((summary.crc_checked, summary.crc_mismatch), (1, 1));
	assert_eq!(std::fs::read(out.join("a/bad.txt")).unwrap(), b"hello");
	let _ = std::fs::remove_dir_all(&out);
	let _ = std::fs::remove_file(&gma_path);
}

#[test]
fn strict_crc_mismatch_fails_after_writing_the_files() {
	let good = crc32fast::hash(b"hello");
	let gma = build_gma_with_crc(&[("a/bad.txt", b"hello", good ^ 1), ("b/ok.txt", b"hello", good)]);
	let gma_path = write_gma("crc-strict", &gma);
	let out = temp_out("crc-strict-out");
	let conf = ExtractGmaConfig {
		strict: true,
		..test_conf(&out, 4)
	};

	let err = extract_gma_file(&conf, &gma_path).unwrap_err();

	assert!(format!("{err}").replace('\\', "/").contains("a/bad.txt"), "unexpected error: {err}");
	assert_eq!(std::fs::read(out.join("a/bad.txt")).unwrap(), b"hello");
	assert_eq!(std::fs::read(out.join("b/ok.txt")).unwrap(), b"hello");
	let _ = std::fs::remove_dir_all(&out);
	let _ = std::fs::remove_file(&gma_path);
}

#[test]
fn stream_engine_checks_crcs_too() {
	let good = crc32fast::hash(b"hello");
	for threads in [1, 2] {
		let gma = build_gma_with_crc(&[("a/ok.txt", b"hello", good), ("b/bad.txt", b"hello", good ^ 1)]);
		let out = temp_out(&format!("crc-stream-{threads}"));

		let summary = extract_gma(&test_conf(&out, threads), &mut Cursor::new(gma)).unwrap();

		assert_eq!((summary.crc_checked, summary.crc_mismatch), (2, 1), "threads {threads}");
		assert_eq!(std::fs::read(out.join("b/bad.txt")).unwrap(), b"hello");
		let _ = std::fs::remove_dir_all(&out);
	}
}

#[test]
fn zero_size_entries_in_sequential_mode() {
	let out = temp_out("zero");
	let gma = build_gma_from(&[("a/empty.bin", b""), ("b/data.bin", b"payload"), ("c/empty2", b"")]);
	extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap();
	assert_eq!(out.join("a/empty.bin").metadata().unwrap().len(), 0);
	assert_eq!(std::fs::read(out.join("b/data.bin")).unwrap(), b"payload");
	assert_eq!(out.join("c/empty2").metadata().unwrap().len(), 0);
	let _ = std::fs::remove_dir_all(&out);
}

struct XorShift(u64);

impl XorShift {
	fn next(&mut self) -> u64 {
		let mut x = self.0;
		x ^= x << 13;
		x ^= x >> 7;
		x ^= x << 17;
		self.0 = x;
		x
	}

	fn below(&mut self, n: u64) -> u64 {
		self.next() % n
	}
}

fn fnv1a(bytes: &[u8]) -> u64 {
	let mut hash = 0xcbf29ce484222325;
	for &byte in bytes {
		hash ^= byte as u64;
		hash = hash.wrapping_mul(0x100000001b3);
	}
	hash
}

const KIB: u64 = 1024;
const MIB: u64 = 1024 * 1024;

#[test]
fn randomized_roundtrip_of_60_gmas() {
	let root = temp_out("fuzz");
	std::fs::create_dir_all(&root).unwrap();
	let mut rng = XorShift(0x9E3779B97F4A7C15);
	let mut total_gma_bytes = 0u64;

	for gma_index in 0..60u64 {
		let unit = (rng.below(10_000)) as f64 / 10_000.0;
		let total_size = (400.0 * KIB as f64 + (90.0 * MIB as f64 - 400.0 * KIB as f64) * unit * unit * unit * unit).round() as u64;
		let entry_count = 1 + rng.below(8) as usize;
		let base = total_size / entry_count as u64;

		let mut lens: Vec<u64> = Vec::with_capacity(entry_count);
		let mut remaining = total_size;
		for i in 0..entry_count {
			let len = if i + 1 == entry_count {
				remaining
			} else if rng.below(10) == 0 {
				0
			} else {
				base / 2 + rng.below(base / 2 + 1)
			};
			lens.push(len);
			remaining -= len;
		}

		let mut names: Vec<String> = Vec::with_capacity(entry_count);
		for i in 0..entry_count {
			let (dir, ext) = [
				("maps", "bsp"),
				("lua/autorun", "lua"),
				("materials/models", "vtf"),
				("sound/weapons", "wav"),
				("data", "json"),
			][rng.below(5) as usize];
			names.push(format!("{dir}/fuzz_{gma_index}_{i}.{ext}"));
		}
		let has_evil = rng.below(6) == 0;

		let mut data = vec![0u8; total_size as usize];
		{
			let (chunks, tail) = data.as_chunks_mut::<8>();
			for chunk in chunks {
				chunk.copy_from_slice(&rng.next().to_le_bytes());
			}
			if !tail.is_empty() {
				let bytes = rng.next().to_le_bytes();
				tail.copy_from_slice(&bytes[..tail.len()]);
			}
		}

		let mut prefix = Vec::new();
		prefix.extend_from_slice(b"GMAD");
		prefix.push(3);
		prefix.extend_from_slice(&0u64.to_le_bytes());
		prefix.extend_from_slice(&0u64.to_le_bytes());
		prefix.push(0);
		push_nul(&mut prefix, "Fuzz Addon");
		push_nul(&mut prefix, "{}");
		push_nul(&mut prefix, "fuzzer");
		prefix.extend_from_slice(&0u32.to_le_bytes());
		for (i, name) in names.iter().enumerate() {
			prefix.extend_from_slice(&(i as u32 + 1).to_le_bytes());
			push_nul(&mut prefix, name);
			prefix.extend_from_slice(&lens[i].to_le_bytes());
			prefix.extend_from_slice(&0u32.to_le_bytes());
		}
		if has_evil {
			prefix.extend_from_slice(&(names.len() as u32 + 1).to_le_bytes());
			push_nul(&mut prefix, "../fuzz_evil.bin");
			prefix.extend_from_slice(&7u64.to_le_bytes());
			prefix.extend_from_slice(&0u32.to_le_bytes());
		}
		prefix.extend_from_slice(&0u32.to_le_bytes());

		let gma_path = root.join(format!("fuzz_{gma_index}.gma"));
		{
			let mut file = std::fs::File::create(&gma_path).unwrap();
			file.write_all(&prefix).unwrap();
			file.write_all(&data).unwrap();
			if has_evil {
				file.write_all(b"badname").unwrap();
			}
		}
		total_gma_bytes += gma_path.metadata().unwrap().len();

		let out = root.join(format!("out_{gma_index}"));
		let threads = if gma_index % 3 == 0 { 1 } else { 4 };
		let conf = test_conf(&out, threads);
		if gma_index % 2 == 0 {
			extract_gma_file(&conf, &gma_path).unwrap();
		} else {
			let evil: &[u8] = if has_evil { b"badname" } else { &[] };
			extract_gma(&conf, &mut Cursor::new(prefix).chain(Cursor::new(&data)).chain(Cursor::new(evil))).unwrap();
		}

		let mut offset = 0u64;
		for (i, name) in names.iter().enumerate() {
			let bytes = std::fs::read(out.join(name)).unwrap();
			assert_eq!(bytes.len() as u64, lens[i], "wrong size for {name} in GMA {gma_index}");
			let expected = fnv1a(&data[offset as usize..(offset + lens[i]) as usize]);
			assert_eq!(fnv1a(&bytes), expected, "wrong content for {name} in GMA {gma_index}");
			offset += lens[i];
		}
		if has_evil {
			let bytes = std::fs::read(out.join("badnames/0.unk")).unwrap();
			assert_eq!(bytes, b"badname", "wrong badnames content in GMA {gma_index}");
		}

		let _ = std::fs::remove_file(&gma_path);
		let _ = std::fs::remove_dir_all(&out);
	}

	println!("randomized roundtrip: 60 GMAs, {total_gma_bytes} GMA bytes total");
	let _ = std::fs::remove_dir_all(&root);
}

fn collect_tree(root: &Path) -> Vec<(String, Vec<u8>)> {
	fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
		for entry in std::fs::read_dir(dir).unwrap() {
			let path = entry.unwrap().path();
			if path.is_dir() {
				walk(root, &path, out);
			} else {
				let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
				out.push((rel, std::fs::read(&path).unwrap()));
			}
		}
	}
	let mut out = Vec::new();
	walk(root, root, &mut out);
	out.sort_by(|a, b| a.0.cmp(&b.0));
	out
}

fn multi_chunk_gma() -> Vec<u8> {
	let sizes = [0usize, 1, 3 * 1024, 1024 * 1024 - 1, 1024 * 1024, 1024 * 1024 + 1, 2 * 1024 * 1024 + 123];
	let mut names: Vec<String> = (0..sizes.len())
		.map(|i| match i {
			1 => "../evil.bin".to_string(),
			2 => "dup/name.bin".to_string(),
			_ => format!("dir{}/entry_{i}.bin", i % 3),
		})
		.collect();
	let mut datas: Vec<Vec<u8>> = sizes
		.iter()
		.enumerate()
		.map(|(i, &size)| (0..size).map(|j| ((j as u64 * 31 + i as u64 * 7) % 251) as u8).collect())
		.collect();
	let mut crcs: Vec<u32> = datas.iter().map(|data| crc32fast::hash(data)).collect();
	crcs[5] ^= 1;
	names.push("dup/name.bin".to_string());
	datas.push(b"duplicate".to_vec());
	crcs.push(crc32fast::hash(b"duplicate"));
	let entries: Vec<(&str, &[u8], u32)> = names
		.iter()
		.enumerate()
		.map(|(i, name)| (name.as_str(), datas[i].as_slice(), crcs[i]))
		.collect();
	build_gma_with_crc(&entries)
}

#[test]
fn engines_and_thread_counts_produce_identical_trees() {
	let root = temp_out("engines-equal");
	let _ = std::fs::remove_dir_all(&root);
	std::fs::create_dir_all(&root).unwrap();
	let gma = multi_chunk_gma();
	let gma_path = write_gma("engines-equal", &gma);

	let mut results = Vec::new();
	for threads in [1, 4] {
		let out = root.join(format!("file-{threads}"));
		let summary = extract_gma_file(&test_conf(&out, threads), &gma_path).unwrap();
		results.push((format!("file-{threads}"), summary.to_json(), collect_tree(&out)));

		let out = root.join(format!("stream-{threads}"));
		let summary = extract_gma(&test_conf(&out, threads), &mut Cursor::new(gma.clone())).unwrap();
		results.push((format!("stream-{threads}"), summary.to_json(), collect_tree(&out)));
	}

	let (first_name, first_summary, first_tree) = &results[0];
	assert_eq!(first_tree.len(), 9, "{first_name}: unexpected output file count");
	for (name, summary, tree) in &results[1..] {
		assert_eq!(summary, first_summary, "{name}: summary differs from {first_name}");
		assert_eq!(tree.len(), first_tree.len(), "{name}: output file count differs");
		for ((path_a, bytes_a), (path_b, bytes_b)) in first_tree.iter().zip(tree) {
			assert_eq!(path_a, path_b, "{name}: output path differs");
			assert_eq!(bytes_a, bytes_b, "{name}: content differs for {path_a}");
		}
	}
	assert!(first_summary.contains("\"crc_checked\":7"), "unexpected summary: {first_summary}");
	assert!(first_summary.contains("\"crc_mismatch\":1"), "unexpected summary: {first_summary}");
	let _ = std::fs::remove_dir_all(&root);
	let _ = std::fs::remove_file(&gma_path);
}

#[test]
fn file_single_thread_reports_write_failures_and_strict_crc() {
	let out = temp_out("file-1t-fail");
	std::fs::create_dir_all(out.join("blocker/file.bin")).unwrap();
	let blocked_gma = build_gma_with_crc(&[("blocker/file.bin", b"BBBB", 0), ("after/ok.txt", b"hello", crc32fast::hash(b"hello"))]);
	let blocked_path = write_gma("file-1t-blocked", &blocked_gma);

	let err = extract_gma_file(&test_conf(&out, 1), &blocked_path).unwrap_err();
	assert!(format!("{err}").contains("failed to write"), "unexpected error: {err}");
	assert_eq!(std::fs::read(out.join("after/ok.txt")).unwrap(), b"hello");
	let _ = std::fs::remove_dir_all(&out);
	let _ = std::fs::remove_file(&blocked_path);

	let good = crc32fast::hash(b"hello");
	let gma = build_gma_with_crc(&[("a/ok.txt", b"hello", good), ("bad/crc.txt", b"hello", good ^ 1)]);
	let gma_path = write_gma("file-1t-crc", &gma);

	let out = temp_out("file-1t-crc");
	let summary = extract_gma_file(&test_conf(&out, 1), &gma_path).unwrap();
	assert_eq!((summary.entries, summary.crc_checked, summary.crc_mismatch), (2, 2, 1));
	assert_eq!(std::fs::read(out.join("bad/crc.txt")).unwrap(), b"hello");
	let _ = std::fs::remove_dir_all(&out);

	let out = temp_out("file-1t-strict");
	let conf = ExtractGmaConfig {
		strict: true,
		..test_conf(&out, 1)
	};
	let err = extract_gma_file(&conf, &gma_path).unwrap_err();
	assert!(format!("{err}").replace('\\', "/").contains("bad/crc.txt"), "unexpected error: {err}");
	assert_eq!(std::fs::read(out.join("a/ok.txt")).unwrap(), b"hello");
	assert_eq!(std::fs::read(out.join("bad/crc.txt")).unwrap(), b"hello");
	let _ = std::fs::remove_dir_all(&out);
	let _ = std::fs::remove_file(&gma_path);
}

#[test]
fn file_parallel_reports_lowest_index_truncation() {
	let big = vec![0xABu8; 16 * 1024 * 1024];
	let mut bytes = build_gma_with_crc(&[("a_big.bin", &big, 0), ("b_tiny.bin", b"x", 0)]);
	bytes.truncate(bytes.len() - 2);
	let gma_path = write_gma("parallel-truncation-order-gma", &bytes);
	let out = temp_out("parallel-truncation-order");

	let err = extract_gma_file(&test_conf(&out, 4), &gma_path).unwrap_err();
	let message = format!("{err}");
	assert!(message.contains("a_big.bin"), "unexpected error: {message}");
	assert!(!message.contains("b_tiny.bin"), "unexpected error: {message}");
	let _ = std::fs::remove_dir_all(&out);
	let _ = std::fs::remove_file(&gma_path);
}

#[test]
fn file_engine_reports_truncation_when_output_create_fails() {
	let out = temp_out("file-truncated-blocked");
	std::fs::create_dir_all(out.join("blocked/file.bin")).unwrap();
	let mut gma = build_gma_with_crc(&[("blocked/file.bin", b"0123456789", 0), ("after/ok.txt", b"ok", 0)]);
	gma.truncate(gma.len() - 4);
	let gma_path = write_gma("file-truncated-blocked-gma", &gma);

	let err = extract_gma_file(&test_conf(&out, 1), &gma_path).unwrap_err();
	let message = format!("{err}");
	assert!(
		message.contains("truncated") && message.contains("file.bin"),
		"unexpected error: {message}"
	);
	let _ = std::fs::remove_dir_all(&out);
	let _ = std::fs::remove_file(&gma_path);
}

#[test]
fn file_single_thread_rejects_truncated_multi_chunk_entry() {
	let data = vec![0xABu8; 1024 * 1024 + 64];
	let gma = build_gma_with_crc(&[
		("a/ok.bin", b"ok", crc32fast::hash(b"ok")),
		("big/cut.bin", &data, crc32fast::hash(&data)),
	]);
	let mut bytes = gma;
	bytes.truncate(bytes.len() - 32);
	let gma_path = write_gma("file-1t-truncated", &bytes);
	let out = temp_out("file-1t-truncated");

	let err = extract_gma_file(&test_conf(&out, 1), &gma_path).unwrap_err();
	let message = format!("{err}");
	assert!(
		message.contains("truncated") && message.contains("cut.bin"),
		"unexpected error: {message}"
	);
	assert_eq!(std::fs::read(out.join("a/ok.bin")).unwrap(), b"ok");
	let _ = std::fs::remove_dir_all(&out);
	let _ = std::fs::remove_file(&gma_path);
}

#[test]
fn empty_archive_extracts_with_any_thread_count() {
	let gma = build_gma_from(&[]);
	for threads in [1, 4] {
		let out = temp_out(&format!("empty-file-{threads}"));
		let gma_path = write_gma(&format!("empty-{threads}"), &gma);
		let summary = extract_gma_file(&test_conf(&out, threads), &gma_path).unwrap();
		assert_eq!(
			summary.to_json(),
			"{\"v\":1,\"entries\":0,\"bad_names\":0,\"crc_checked\":0,\"crc_mismatch\":0}",
			"file threads {threads}"
		);
		assert!(std::fs::read_to_string(out.join("addon.json")).unwrap().contains("Test Addon"));
		let _ = std::fs::remove_dir_all(&out);
		let _ = std::fs::remove_file(&gma_path);

		let out = temp_out(&format!("empty-stream-{threads}"));
		let summary = extract_gma(&test_conf(&out, threads), &mut Cursor::new(gma.clone())).unwrap();
		assert_eq!(
			summary.to_json(),
			"{\"v\":1,\"entries\":0,\"bad_names\":0,\"crc_checked\":0,\"crc_mismatch\":0}",
			"stream threads {threads}"
		);
		assert!(std::fs::read_to_string(out.join("addon.json")).unwrap().contains("Test Addon"));
		let _ = std::fs::remove_dir_all(&out);
	}
}

#[test]
fn single_entry_archive_matches_across_thread_counts() {
	let data: Vec<u8> = (0..2 * 1024 * 1024 + 5).map(|i| (i % 251) as u8).collect();
	let gma = build_gma_with_crc(&[("one/big.bin", &data, crc32fast::hash(&data))]);
	let gma_path = write_gma("single-entry-many-threads", &gma);
	let out1 = temp_out("single-entry-many-threads-1");
	let out4 = temp_out("single-entry-many-threads-4");

	let summary1 = extract_gma_file(&test_conf(&out1, 1), &gma_path).unwrap();
	let summary4 = extract_gma_file(&test_conf(&out4, 4), &gma_path).unwrap();
	assert_eq!(summary1.to_json(), summary4.to_json());
	assert_eq!(collect_tree(&out1), collect_tree(&out4));
	let _ = std::fs::remove_dir_all(&out1);
	let _ = std::fs::remove_dir_all(&out4);
	let _ = std::fs::remove_file(&gma_path);
}

struct ChunkedReader<'a> {
	data: Cursor<&'a [u8]>,
	max_chunk: usize,
}

impl Read for ChunkedReader<'_> {
	fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
		let len = buf.len().min(self.max_chunk);
		self.data.read(&mut buf[..len])
	}
}

#[test]
fn path_aliases_are_treated_as_duplicates() {
	let out = temp_out("aliases");
	let gma = build_gma_from(&[("a/b.txt", b"first"), ("a/./b.txt", b"second"), ("a//b.txt", b"third")]);
	let summary = extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap();
	assert_eq!(std::fs::read(out.join("a/b.txt")).unwrap(), b"first");
	assert_eq!(std::fs::read(out.join("badnames/0.unk")).unwrap(), b"second");
	assert_eq!(std::fs::read(out.join("badnames/1.unk")).unwrap(), b"third");
	assert_eq!((summary.entries, summary.bad_names), (3, 2));
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
#[cfg(windows)]
fn windows_aliases_and_invalid_names_go_to_badnames() {
	let out = temp_out("windows-invalid");
	let gma = build_gma_from(&[
		("a/b.txt", b"slash"),
		("a\\b.txt", b"backslash"),
		("CON ", b"device-space"),
		("foo:bar", b"ads"),
		("CON/x", b"device-dir"),
		("foo.", b"trailing-dot"),
		("COM¹", b"superscript"),
		("normal/ok.txt", b"ok"),
	]);
	let summary = extract_gma(&test_conf(&out, 2), &mut Cursor::new(gma)).unwrap();
	assert_eq!(std::fs::read(out.join("a/b.txt")).unwrap(), b"slash");
	assert_eq!(std::fs::read(out.join("badnames/0.unk")).unwrap(), b"backslash");
	assert_eq!(std::fs::read(out.join("badnames/1.unk")).unwrap(), b"device-space");
	assert_eq!(std::fs::read(out.join("badnames/2.unk")).unwrap(), b"ads");
	assert_eq!(std::fs::read(out.join("badnames/3.unk")).unwrap(), b"device-dir");
	assert_eq!(std::fs::read(out.join("badnames/4.unk")).unwrap(), b"trailing-dot");
	assert_eq!(std::fs::read(out.join("badnames/5.unk")).unwrap(), b"superscript");
	assert_eq!(std::fs::read(out.join("normal/ok.txt")).unwrap(), b"ok");
	assert_eq!(summary.bad_names, 6);
	assert!(!out.join("foo").exists());
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn reserved_badnames_folder_is_collision_free() {
	let out = temp_out("badnames-reserved");
	let gma = build_gma_from(&[("badnames/0.unk", b"legit"), ("../evil", b"evil"), ("badnames", b"file")]);
	let summary = extract_gma(&test_conf(&out, 2), &mut Cursor::new(gma)).unwrap();
	assert_eq!(std::fs::read(out.join("badnames/0.unk")).unwrap(), b"legit");
	assert_eq!(std::fs::read(out.join("badnames/1.unk")).unwrap(), b"evil");
	assert_eq!(std::fs::read(out.join("badnames/2.unk")).unwrap(), b"file");
	assert_eq!(summary.bad_names, 3);
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
#[cfg(unix)]
fn posix_backslash_and_slash_names_are_distinct() {
	let out = temp_out("posix-backslash");
	let gma = build_gma_from(&[("a\\b.txt", b"backslash"), ("a/b.txt", b"slash")]);
	let summary = extract_gma(&test_conf(&out, 2), &mut Cursor::new(gma)).unwrap();
	assert_eq!(std::fs::read(out.join("a\\b.txt")).unwrap(), b"backslash");
	assert_eq!(std::fs::read(out.join("a/b.txt")).unwrap(), b"slash");
	assert_eq!((summary.entries, summary.bad_names), (2, 0));
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
#[cfg(windows)]
fn windows_ntfs_distinct_letters_are_not_duplicates() {
	let out = temp_out("windows-distinct-letters");
	let gma = build_gma_from(&[
		("a/ς.txt", b"final-sigma"),
		("a/σ.txt", b"sigma"),
		("b/ſ.txt", b"long-s"),
		("b/s.txt", b"s"),
	]);
	let summary = extract_gma(&test_conf(&out, 2), &mut Cursor::new(gma)).unwrap();
	assert_eq!(std::fs::read(out.join("a/ς.txt")).unwrap(), b"final-sigma");
	assert_eq!(std::fs::read(out.join("a/σ.txt")).unwrap(), b"sigma");
	assert_eq!(std::fs::read(out.join("b/ſ.txt")).unwrap(), b"long-s");
	assert_eq!(std::fs::read(out.join("b/s.txt")).unwrap(), b"s");
	assert_eq!((summary.entries, summary.bad_names), (4, 0));
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn reserved_addon_json_entries_do_not_overwrite_metadata_or_abort() {
	let out = temp_out("addon-json-reserved");
	let gma = build_gma_from(&[
		("addon.json", b"evil"),
		("addon.json/nested.txt", b"nested"),
		("addons.json", b"similar"),
		("lua/ok.lua", b"ok"),
	]);
	let summary = extract_gma(&test_conf(&out, 2), &mut Cursor::new(gma)).unwrap();
	let metadata = std::fs::read_to_string(out.join("addon.json")).unwrap();
	assert!(metadata.contains("Test Addon"), "unexpected addon.json: {metadata}");
	assert!(!metadata.contains("evil"), "addon.json was overwritten: {metadata}");
	assert_eq!(std::fs::read(out.join("badnames/0.unk")).unwrap(), b"evil");
	assert_eq!(std::fs::read(out.join("badnames/1.unk")).unwrap(), b"nested");
	assert_eq!(std::fs::read(out.join("addons.json")).unwrap(), b"similar");
	assert_eq!(std::fs::read(out.join("lua/ok.lua")).unwrap(), b"ok");
	assert_eq!((summary.entries, summary.bad_names), (4, 2));
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn addon_json_strips_utf8_bom_before_parsing() {
	let addon = b"\xEF\xBB\xBF{\"author\":\"someone\",\"title\":\"Custom\"}";
	let gma = build_gma_with_meta("Fallback", addon, &[]);
	let out = temp_out("addon-bom");
	extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap();
	let json = std::fs::read_to_string(out.join("addon.json")).unwrap();
	assert!(json.contains("\"author\": \"someone\""), "unexpected addon.json: {json}");
	assert!(json.contains("\"title\": \"Custom\""), "unexpected addon.json: {json}");
	assert!(!json.contains("description"), "BOM JSON fell back to stub: {json}");
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn invalid_addon_json_still_extracts_as_stub() {
	let gma = build_gma_with_meta("Bad Metadata", b"not json", &[("a.txt", b"hello", 0)]);
	let out = temp_out("addon-invalid-json");
	let summary = extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap();
	assert_eq!(std::fs::read(out.join("a.txt")).unwrap(), b"hello");
	assert_eq!((summary.entries, summary.bad_names), (1, 0));
	let json = std::fs::read_to_string(out.join("addon.json")).unwrap();
	assert!(json.contains("\"title\": \"Bad Metadata\""), "unexpected addon.json: {json}");
	assert!(json.contains("\"description\": \"not json\""), "unexpected addon.json: {json}");
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn addon_json_preserves_large_integers() {
	let digits = "1234567890123456789012345678901234567890";
	let addon = format!("{{\"big\":{digits}}}");
	let gma = build_gma_with_meta("Test Addon", addon.as_bytes(), &[]);
	let out = temp_out("addon-big-int");
	extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap();
	let json = std::fs::read_to_string(out.join("addon.json")).unwrap();
	assert!(json.contains(digits), "large integer was not preserved: {json}");
	assert!(!json.contains("description"), "JSON fell back to stub: {json}");
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn addon_json_accepts_deeply_nested_objects() {
	let depth = 140;
	let addon = format!("{{\"deep\":{}1{}}}", "[".repeat(depth), "]".repeat(depth));
	let gma = build_gma_with_meta("Test Addon", addon.as_bytes(), &[]);
	let out = temp_out("addon-deep");
	extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap();
	let json = std::fs::read_to_string(out.join("addon.json")).unwrap();
	assert!(json.contains("\"deep\""), "nested JSON fell back to stub: {json}");
	assert!(json.contains("\"title\": \"Test Addon\""), "missing title: {json}");
	assert!(!json.contains("description"), "nested JSON fell back to stub: {json}");
	assert_eq!(json.matches('[').count(), depth, "unexpected nesting depth in addon.json: {json}");
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn oversized_entry_name_is_rejected() {
	let long_name = "a".repeat(64 * 1024 + 1);
	let gma = build_gma_from(&[(long_name.as_str(), b"x")]);
	let out = temp_out("oversized-name");
	let err = extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap_err();
	assert!(format!("{err}").contains("exceeds size limit"), "unexpected error: {err}");
}

#[test]
fn version_zero_is_rejected() {
	let gma = b"GMAD\x00".to_vec();
	let out = temp_out("version-zero");
	let err = extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap_err();
	assert!(format!("{err}").contains("unsupported GMA version 0"), "unexpected error: {err}");
}

#[test]
fn strict_first_mismatch_uses_lowest_entry_index() {
	let slow = vec![7u8; 4 * 1024 * 1024];
	let fast = b"fast".to_vec();
	let gma = build_gma_with_crc(&[
		("a_slow.bin", &slow, crc32fast::hash(&slow) ^ 1),
		("b_fast.bin", &fast, crc32fast::hash(&fast) ^ 1),
	]);
	let gma_path = write_gma("deterministic-strict", &gma);
	let out = temp_out("deterministic-strict");
	let conf = ExtractGmaConfig {
		strict: true,
		..test_conf(&out, 4)
	};
	let err = extract_gma_file(&conf, &gma_path).unwrap_err();
	let message = format!("{err}");
	assert!(message.contains("a_slow.bin"), "unexpected error: {message}");
	assert!(message.contains("and 1 more"), "unexpected error: {message}");
	let _ = std::fs::remove_dir_all(&out);
	let _ = std::fs::remove_file(&gma_path);
}

#[test]
fn zero_size_entries_work_with_small_memory_cap() {
	let entries: Vec<String> = (0..200).map(|i| format!("empty/{i}.bin")).collect();
	let refs: Vec<(&str, &[u8], u32)> = entries.iter().map(|name| (name.as_str(), &[][..], 0)).collect();
	let gma = build_gma_with_crc(&refs);
	let out = temp_out("zero-small-cap");
	let conf = ExtractGmaConfig {
		max_io_memory_usage: NonZeroUsize::new(1024).unwrap(),
		..test_conf(&out, 4)
	};
	let summary = extract_gma(&conf, &mut Cursor::new(gma)).unwrap();
	assert_eq!(summary.entries, 200);
	for name in &entries {
		assert_eq!(out.join(name).metadata().unwrap().len(), 0);
	}
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn truncated_large_entry_declared_size_errors() {
	let mut gma = build_gma_from(&[("big/cut.bin", b"x")]);
	let index_size_offset = {
		let mut offset = 4 + 1 + 16 + 1 + "Test Addon\0".len() + "{}\0".len() + "author\0".len() + 4 + 4;
		offset += "big/cut.bin\0".len();
		offset
	};
	gma[index_size_offset..index_size_offset + 8].copy_from_slice(&(256u64 * 1024 * 1024).to_le_bytes());
	let out = temp_out("large-cut");
	let err = extract_gma(&test_conf(&out, 4), &mut Cursor::new(gma)).unwrap_err();
	assert!(format!("{err}").contains("truncated"), "unexpected error: {err}");
}

#[test]
fn huge_declared_entry_does_not_overflow_or_panic() {
	let mut gma = build_gma_from(&[("big/cut.bin", b"x")]);
	let index_size_offset = 4 + 1 + 16 + 1 + "Test Addon\0".len() + "{}\0".len() + "author\0".len() + 4 + 4 + "big/cut.bin\0".len();
	gma[index_size_offset..index_size_offset + 8].copy_from_slice(&u64::MAX.to_le_bytes());
	let out = temp_out("huge-declared");
	let conf = ExtractGmaConfig {
		max_io_memory_usage: NonZeroUsize::new(usize::MAX).unwrap(),
		..test_conf(&out, 4)
	};
	let err = extract_gma(&conf, &mut Cursor::new(gma)).unwrap_err();
	assert!(format!("{err}").contains("truncated"), "unexpected error: {err}");
}

#[test]
fn huge_declared_entry_with_max_memory_cap_does_not_panic() {
	let mut gma = build_gma_from(&[("big/cut.bin", b"x")]);
	let index_size_offset = 4 + 1 + 16 + 1 + "Test Addon\0".len() + "{}\0".len() + "author\0".len() + 4 + 4 + "big/cut.bin\0".len();
	gma[index_size_offset..index_size_offset + 8].copy_from_slice(&0x8000_0000_0000_0000u64.to_le_bytes());
	let out = temp_out("huge-declared-max-cap");
	let conf = ExtractGmaConfig {
		max_io_memory_usage: NonZeroUsize::new(usize::MAX).unwrap(),
		..test_conf(&out, 4)
	};
	let err = extract_gma(&conf, &mut Cursor::new(gma)).unwrap_err();
	assert!(format!("{err}").contains("truncated"), "unexpected error: {err}");
}

struct ShrinkingFillBuf {
	data: Vec<u8>,
	pos: usize,
	last_fill_without_consume: bool,
}

impl Read for ShrinkingFillBuf {
	fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
		let remaining = &self.data[self.pos..];
		let n = remaining.len().min(buf.len());
		buf[..n].copy_from_slice(&remaining[..n]);
		self.pos += n;
		self.last_fill_without_consume = false;
		Ok(n)
	}
}

impl std::io::BufRead for ShrinkingFillBuf {
	fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
		let len = if self.last_fill_without_consume {
			self.data.len().saturating_sub(self.pos).min(1)
		} else {
			self.data.len().saturating_sub(self.pos)
		};
		self.last_fill_without_consume = true;
		Ok(&self.data[self.pos..self.pos + len])
	}

	fn consume(&mut self, amt: usize) {
		self.pos += amt;
		self.last_fill_without_consume = false;
	}
}

#[test]
fn stream_engine_tolerates_shorter_repeated_fill_buf() {
	let data = vec![0x5Au8; 8 * 1024];
	let gma = build_gma_from(&[("a/data.bin", &data)]);
	let out = temp_out("shrinking-fill-buf");
	let mut reader = ShrinkingFillBuf {
		data: gma,
		pos: 0,
		last_fill_without_consume: false,
	};
	let summary = extract_gma(&test_conf(&out, 1), &mut reader).unwrap();
	assert_eq!(std::fs::read(out.join("a/data.bin")).unwrap(), data);
	assert_eq!(summary.entries, 1);
	let _ = std::fs::remove_dir_all(&out);
}

struct InterruptingBufRead {
	data: Vec<u8>,
	pos: usize,
	max_chunk: usize,
	interrupt_at: usize,
	interrupted: bool,
}

impl Read for InterruptingBufRead {
	fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
		let available = self.fill_buf()?;
		let n = available.len().min(buf.len());
		buf[..n].copy_from_slice(&available[..n]);
		self.consume(n);
		Ok(n)
	}
}

impl std::io::BufRead for InterruptingBufRead {
	fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
		if !self.interrupted && self.pos >= self.interrupt_at {
			self.interrupted = true;
			return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "simulated interruption"));
		}
		let end = self.pos.saturating_add(self.max_chunk).min(self.data.len());
		Ok(&self.data[self.pos..end])
	}

	fn consume(&mut self, amt: usize) {
		self.pos += amt;
	}
}

#[test]
fn stream_engine_retries_interrupted_fill_buf() {
	let data = b"interrupt-data";
	let gma = build_gma_from(&[("a/data.bin", data)]);
	let data_start = gma.len() - data.len();
	for (tag, max_chunk, interrupt_at) in [("direct", usize::MAX, data_start), ("coalesced", 3, data_start + 3)] {
		let out = temp_out(&format!("interrupted-fill-buf-{tag}"));
		let mut reader = InterruptingBufRead {
			data: gma.clone(),
			pos: 0,
			max_chunk,
			interrupt_at,
			interrupted: false,
		};
		let summary = extract_gma(&test_conf(&out, 1), &mut reader).unwrap();
		assert_eq!(std::fs::read(out.join("a/data.bin")).unwrap(), data);
		assert_eq!(summary.entries, 1);
		let _ = std::fs::remove_dir_all(&out);
	}
}

#[test]
fn stream_engine_coalesces_partial_reads() {
	let sizes = [1024 * 1024 + 17, 2 * 1024 * 1024 + 3, 7, 0];
	let names = ["chunk/a.bin", "chunk/b.bin", "chunk/c.bin", "chunk/empty.bin"];
	let datas: Vec<Vec<u8>> = sizes
		.iter()
		.enumerate()
		.map(|(i, &size)| (0..size).map(|j| ((j + i * 13) % 251) as u8).collect())
		.collect();
	let crcs: Vec<u32> = datas.iter().map(|data| crc32fast::hash(data)).collect();
	let entries: Vec<(&str, &[u8], u32)> = names.iter().enumerate().map(|(i, name)| (*name, datas[i].as_slice(), crcs[i])).collect();
	let gma = build_gma_with_crc(&entries);
	let root = temp_out("stream-partial");
	let _ = std::fs::remove_dir_all(&root);
	std::fs::create_dir_all(&root).unwrap();
	let gma_path = write_gma("stream-partial", &gma);

	let out_file = root.join("file");
	extract_gma_file(&test_conf(&out_file, 1), &gma_path).unwrap();

	let out_stream = root.join("stream");
	let mut reader = BufReader::with_capacity(
		1 << 20,
		ChunkedReader {
			data: Cursor::new(gma.as_slice()),
			max_chunk: 4093,
		},
	);
	let summary = extract_gma(&test_conf(&out_stream, 1), &mut reader).unwrap();
	assert_eq!((summary.entries, summary.crc_checked, summary.crc_mismatch), (4, 3, 0));
	assert_eq!(collect_tree(&out_file), collect_tree(&out_stream));
	let _ = std::fs::remove_dir_all(&root);
	let _ = std::fs::remove_file(&gma_path);
}

#[test]
fn stdin_parallel_respects_memory_cap_and_inline_streams() {
	let small = vec![1u8; 8 * 1024];
	let at_cap = vec![2u8; 16 * 1024];
	let over_cap = vec![3u8; 16 * 1024 + 1];
	let empty: [u8; 0] = [];
	let gma = build_gma_with_crc(&[
		("s/one.bin", &small, crc32fast::hash(&small)),
		("s/over.bin", &over_cap, crc32fast::hash(&over_cap)),
		("s/at.bin", &at_cap, crc32fast::hash(&at_cap)),
		("s/zero.bin", &empty, 0),
		("s/two.bin", &small, crc32fast::hash(&small)),
	]);
	let out = temp_out("stdin-cap");
	let conf = ExtractGmaConfig {
		max_io_memory_usage: NonZeroUsize::new(16 * 1024).unwrap(),
		..test_conf(&out, 4)
	};

	let summary = extract_gma(&conf, &mut Cursor::new(gma)).unwrap();
	assert_eq!((summary.entries, summary.crc_checked, summary.crc_mismatch), (5, 4, 0));
	for (name, data) in [
		("s/one.bin", &small[..]),
		("s/over.bin", &over_cap[..]),
		("s/at.bin", &at_cap[..]),
		("s/zero.bin", &empty[..]),
		("s/two.bin", &small[..]),
	] {
		assert_eq!(std::fs::read(out.join(name)).unwrap(), data, "{name}");
	}
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn preexisting_target_file_redirects_to_badnames() {
	let out = temp_out("preexisting-target");
	std::fs::create_dir_all(&out).unwrap();
	std::fs::write(out.join("a.txt"), b"old").unwrap();
	let gma = build_gma_from(&[("a.txt", b"new"), ("ok.txt", b"ok")]);
	let summary = extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap();
	assert_eq!(std::fs::read(out.join("a.txt")).unwrap(), b"old");
	assert_eq!(std::fs::read(out.join("badnames/0.unk")).unwrap(), b"new");
	assert_eq!(std::fs::read(out.join("ok.txt")).unwrap(), b"ok");
	assert_eq!((summary.entries, summary.bad_names), (2, 1));
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn input_gma_is_not_overwritten_by_matching_entry_name() {
	let root = temp_out("input-overwrite");
	std::fs::create_dir_all(&root).unwrap();
	let input = root.join("addon.gma");
	let original = build_gma_from(&[("addon.gma", b"replacement")]);
	std::fs::write(&input, &original).unwrap();
	let summary = extract_gma_file(&test_conf(&root, 1), &input).unwrap();
	assert_eq!(std::fs::read(&input).unwrap(), original);
	assert_eq!(std::fs::read(root.join("badnames/0.unk")).unwrap(), b"replacement");
	assert_eq!(summary.bad_names, 1);
	let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn input_gma_named_addon_json_is_not_overwritten() {
	let root = temp_out("input-addon-json");
	std::fs::create_dir_all(&root).unwrap();
	let input = root.join("addon.json");
	let original = build_gma_from(&[("a.txt", b"hello")]);
	std::fs::write(&input, &original).unwrap();
	let err = extract_gma_file(&test_conf(&root, 1), &input).unwrap_err();
	assert!(format!("{err}").contains("input GMA"), "unexpected error: {err}");
	assert_eq!(std::fs::read(&input).unwrap(), original);
	let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn output_directory_links_are_not_followed() {
	let root = temp_out("output-links");
	let out = root.join("out");
	let outside = root.join("outside");
	std::fs::create_dir_all(&out).unwrap();
	std::fs::create_dir_all(&outside).unwrap();
	let link = out.join("escape");
	#[cfg(windows)]
	{
		let status = std::process::Command::new("cmd")
			.args(["/C", "mklink", "/J"])
			.arg(&link)
			.arg(&outside)
			.status()
			.unwrap();
		assert!(status.success(), "could not create junction");
	}
	#[cfg(unix)]
	{
		std::os::unix::fs::symlink(&outside, &link).unwrap();
	}
	let gma = build_gma_from(&[("escape/pwn.txt", b"owned"), ("ok.txt", b"ok")]);
	let summary = extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap();
	assert!(!outside.join("pwn.txt").exists(), "entry escaped through directory link");
	assert_eq!(std::fs::read(out.join("badnames/0.unk")).unwrap(), b"owned");
	assert_eq!(std::fs::read(out.join("ok.txt")).unwrap(), b"ok");
	assert_eq!((summary.entries, summary.bad_names), (2, 1));
	#[cfg(windows)]
	let _ = std::fs::remove_dir(&link);
	#[cfg(unix)]
	let _ = std::fs::remove_file(&link);
	let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn limited_pretty_addon_json_falls_back_to_compact() {
	let depth = 255;
	let mut addon = b"{\"a\":".to_vec();
	addon.extend(vec![b'['; depth]);
	for _ in 0..2000 {
		addon.extend_from_slice(b"0,");
	}
	addon.push(b'0');
	addon.extend(vec![b']'; depth]);
	addon.push(b'}');
	let gma = build_gma_with_meta("Test Addon", &addon, &[]);
	let out = temp_out("addon-json-compact");
	extract_gma(&test_conf(&out, 1), &mut Cursor::new(gma)).unwrap();
	let bytes = std::fs::read(out.join("addon.json")).unwrap();
	assert!(bytes.len() < 64 * 1024, "addon.json expanded to {} bytes", bytes.len());
	let mut deserializer = serde_json::Deserializer::from_slice(&bytes);
	deserializer.disable_recursion_limit();
	let parsed = serde_json::Value::deserialize(&mut deserializer).unwrap();
	deserializer.end().unwrap();
	assert_eq!(parsed["title"], "Test Addon");
	let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn huge_declared_entry_at_isize_max_with_max_memory_cap_does_not_panic() {
	let mut gma = build_gma_from(&[("big/cut.bin", b"x")]);
	let index_size_offset = 4 + 1 + 16 + 1 + "Test Addon\0".len() + "{}\0".len() + "author\0".len() + 4 + 4 + "big/cut.bin\0".len();
	gma[index_size_offset..index_size_offset + 8].copy_from_slice(&(isize::MAX as u64).to_le_bytes());
	let out = temp_out("isize-max");
	let conf = ExtractGmaConfig {
		max_io_memory_usage: NonZeroUsize::new(usize::MAX).unwrap(),
		..test_conf(&out, 4)
	};
	let err = extract_gma(&conf, &mut Cursor::new(gma)).unwrap_err();
	assert!(format!("{err}").contains("truncated"), "unexpected error: {err}");
}

fn report_conf(out: &Path, threads: usize, report: &Path) -> ExtractGmaConfig {
	ExtractGmaConfig {
		report: Some(report.to_path_buf()),
		..test_conf(out, threads)
	}
}

fn read_report(path: &Path) -> serde_json::Value {
	let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("reading report {}: {e}", path.display()));
	serde_json::from_slice(&bytes).unwrap()
}

fn assert_report_keys(value: &serde_json::Value, keys: &[&str]) {
	let object = value.as_object().unwrap();
	assert_eq!(object.len(), keys.len(), "unexpected keys in {value}");
	for key in keys {
		assert!(object.contains_key(*key), "missing key {key} in {value}");
	}
}

#[test]
fn report_records_entries_across_engines_and_thread_counts() {
	let good = crc32fast::hash(b"hello");
	let gma = build_gma_with_crc(&[
		("lua/ok.lua", b"hello", good),
		("data/unrecorded.txt", b"abc", 0),
		("../evil.txt", b"evil", 0),
	]);
	for (tag, use_file, threads) in [("stdin-1", false, 1), ("stdin-2", false, 2), ("file-1", true, 1), ("file-4", true, 4)] {
		let root = temp_out(&format!("report-{tag}"));
		std::fs::create_dir_all(&root).unwrap();
		let out = root.join("out");
		let report_path = root.join("report.json");
		std::fs::write(&report_path, b"stale").unwrap();
		let conf = report_conf(&out, threads, &report_path);
		let summary = if use_file {
			let gma_path = root.join("addon.gma");
			std::fs::write(&gma_path, &gma).unwrap();
			extract_gma_file(&conf, &gma_path).unwrap()
		} else {
			extract_gma(&conf, &mut Cursor::new(gma.clone())).unwrap()
		};
		assert_eq!(
			(summary.entries, summary.bad_names, summary.crc_checked, summary.crc_mismatch),
			(3, 1, 1, 0),
			"case {tag}"
		);

		let report = read_report(&report_path);
		assert_report_keys(&report, &["v", "tool", "entries", "summary"]);
		assert_eq!(report["v"], 2, "case {tag}");
		assert_eq!(report["tool"], "fastgmad", "case {tag}");
		let entries = report["entries"].as_array().unwrap();
		assert_eq!(entries.len(), 3, "case {tag}");

		let ok_entry = &entries[0];
		assert_report_keys(
			ok_entry,
			&[
				"index",
				"path",
				"output",
				"declared_size",
				"written",
				"crc_expected",
				"crc_actual",
				"crc_status",
				"status",
			],
		);
		assert_eq!(ok_entry["index"], 0, "case {tag}");
		assert_eq!(ok_entry["path"], "lua/ok.lua", "case {tag}");
		assert_eq!(ok_entry["output"], "lua/ok.lua", "case {tag}");
		assert_eq!(ok_entry["declared_size"], 5, "case {tag}");
		assert_eq!(ok_entry["written"], 5, "case {tag}");
		assert_eq!(ok_entry["crc_expected"], good, "case {tag}");
		assert_eq!(ok_entry["crc_actual"], good, "case {tag}");
		assert_eq!(ok_entry["crc_status"], "match", "case {tag}");
		assert_eq!(ok_entry["status"], "ok", "case {tag}");

		let unrecorded = &entries[1];
		assert_eq!(unrecorded["index"], 1, "case {tag}");
		assert_eq!(unrecorded["path"], "data/unrecorded.txt", "case {tag}");
		assert_eq!(unrecorded["output"], "data/unrecorded.txt", "case {tag}");
		assert_eq!(unrecorded["declared_size"], 3, "case {tag}");
		assert_eq!(unrecorded["written"], 3, "case {tag}");
		assert!(unrecorded["crc_expected"].is_null(), "case {tag}: {unrecorded}");
		assert_eq!(unrecorded["crc_actual"], crc32fast::hash(b"abc"), "case {tag}");
		assert_eq!(unrecorded["crc_status"], "unrecorded", "case {tag}");
		assert_eq!(unrecorded["status"], "ok", "case {tag}");

		let bad_name = &entries[2];
		assert_eq!(bad_name["index"], 2, "case {tag}");
		assert_eq!(bad_name["path"], "../evil.txt", "case {tag}");
		assert_eq!(bad_name["output"], "badnames/0.unk", "case {tag}");
		assert_eq!(bad_name["declared_size"], 4, "case {tag}");
		assert_eq!(bad_name["written"], 4, "case {tag}");
		assert!(bad_name["crc_expected"].is_null(), "case {tag}: {bad_name}");
		assert_eq!(bad_name["crc_actual"], crc32fast::hash(b"evil"), "case {tag}");
		assert_eq!(bad_name["crc_status"], "unrecorded", "case {tag}");
		assert_eq!(bad_name["status"], "bad_name", "case {tag}");

		assert_report_keys(&report["summary"], &["entries", "bad_names", "crc_checked", "crc_mismatch"]);
		assert_eq!(report["summary"]["entries"], 3, "case {tag}");
		assert_eq!(report["summary"]["bad_names"], 1, "case {tag}");
		assert_eq!(report["summary"]["crc_checked"], 1, "case {tag}");
		assert_eq!(report["summary"]["crc_mismatch"], 0, "case {tag}");
		let _ = std::fs::remove_dir_all(&root);
	}
}

#[test]
fn report_records_crc_mismatch_and_strict_failure_writes_no_report() {
	let good = crc32fast::hash(b"hello");
	let corrupted = build_gma_with_crc(&[("a/bad.txt", b"hello", good ^ 1)]);
	for (tag, use_file, threads) in [("file", true, 1), ("stdin", false, 2)] {
		let root = temp_out(&format!("report-mismatch-{tag}"));
		std::fs::create_dir_all(&root).unwrap();
		let out = root.join("out");
		let report_path = root.join("report.json");
		let conf = report_conf(&out, threads, &report_path);
		let summary = if use_file {
			let gma_path = root.join("addon.gma");
			std::fs::write(&gma_path, &corrupted).unwrap();
			extract_gma_file(&conf, &gma_path).unwrap()
		} else {
			extract_gma(&conf, &mut Cursor::new(corrupted.clone())).unwrap()
		};
		assert_eq!((summary.entries, summary.crc_checked, summary.crc_mismatch), (1, 1, 1), "case {tag}");
		let report = read_report(&report_path);
		let entry = &report["entries"][0];
		assert_eq!(entry["crc_expected"], good ^ 1, "case {tag}");
		assert_eq!(entry["crc_actual"], good, "case {tag}");
		assert_eq!(entry["crc_status"], "mismatch", "case {tag}");
		assert_eq!(entry["status"], "ok", "case {tag}");
		assert_eq!(report["summary"]["crc_checked"], 1, "case {tag}");
		assert_eq!(report["summary"]["crc_mismatch"], 1, "case {tag}");
		let _ = std::fs::remove_dir_all(&root);

		let strict_root = temp_out(&format!("report-strict-{tag}"));
		std::fs::create_dir_all(&strict_root).unwrap();
		let strict_out = strict_root.join("out");
		let strict_report = strict_root.join("report.json");
		let strict_conf = ExtractGmaConfig {
			strict: true,
			..report_conf(&strict_out, threads, &strict_report)
		};
		let err = if use_file {
			let gma_path = strict_root.join("addon.gma");
			std::fs::write(&gma_path, &corrupted).unwrap();
			extract_gma_file(&strict_conf, &gma_path).unwrap_err()
		} else {
			extract_gma(&strict_conf, &mut Cursor::new(corrupted.clone())).unwrap_err()
		};
		assert!(format!("{err}").replace('\\', "/").contains("a/bad.txt"), "case {tag}: {err}");
		assert!(!strict_report.exists(), "case {tag}: strict failure wrote a report");
		let _ = std::fs::remove_dir_all(&strict_root);
	}
}

#[test]
fn failed_extraction_writes_no_report() {
	let root = temp_out("report-truncated");
	std::fs::create_dir_all(&root).unwrap();
	let out = root.join("out");
	let report_path = root.join("report.json");
	let mut truncated = build_gma_from(&[("a/ok.txt", b"hello")]);
	truncated.truncate(truncated.len() - 2);
	let gma_path = root.join("addon.gma");
	std::fs::write(&gma_path, &truncated).unwrap();
	let err = extract_gma_file(&report_conf(&out, 1, &report_path), &gma_path).unwrap_err();
	assert!(format!("{err}").contains("truncated"), "unexpected error: {err}");
	assert!(!report_path.exists(), "truncated extraction wrote a report");
	let _ = std::fs::remove_dir_all(&root);

	let root = temp_out("report-write-failure");
	std::fs::create_dir_all(root.join("out/blocker/file.bin")).unwrap();
	let report_path = root.join("report.json");
	let out = root.join("out");
	let gma = build_gma_from(&[("blocker/file.bin", b"BBBB"), ("after/ok.txt", b"good")]);
	let err = extract_gma(&report_conf(&out, 1, &report_path), &mut Cursor::new(gma)).unwrap_err();
	assert!(format!("{err}").contains("failed to write"), "unexpected error: {err}");
	assert!(!report_path.exists(), "failed write extraction wrote a report");
	let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn report_write_failures_return_error_and_clean_up_temp_files() {
	let gma = build_gma_from(&[("a/ok.txt", b"hello")]);

	let root = temp_out("report-missing-parent");
	std::fs::create_dir_all(&root).unwrap();
	let out = root.join("out");
	let gma_path = root.join("addon.gma");
	std::fs::write(&gma_path, &gma).unwrap();
	let missing = root.join("missing").join("report.json");
	let err = extract_gma_file(&report_conf(&out, 1, &missing), &gma_path).unwrap_err();
	assert!(format!("{err}").contains("extraction report"), "unexpected error: {err}");
	assert!(!missing.exists());
	let _ = std::fs::remove_dir_all(&root);

	let root = temp_out("report-dir-target");
	std::fs::create_dir_all(&root).unwrap();
	let out = root.join("out");
	let gma_path = root.join("addon.gma");
	std::fs::write(&gma_path, &gma).unwrap();
	let report_dir = root.join("report.json");
	std::fs::create_dir_all(&report_dir).unwrap();
	let err = extract_gma_file(&report_conf(&out, 1, &report_dir), &gma_path).unwrap_err();
	assert!(format!("{err}").contains("extraction report"), "unexpected error: {err}");
	assert!(report_dir.is_dir());
	for entry in std::fs::read_dir(&root).unwrap() {
		let path = entry.unwrap().path();
		assert_ne!(
			path.extension().and_then(|ext| ext.to_str()),
			Some("tmp"),
			"leftover temp file: {}",
			path.display()
		);
	}
	let _ = std::fs::remove_dir_all(&root);
}

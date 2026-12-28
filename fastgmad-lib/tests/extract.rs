use fastgmad::extract::{ExtractGmaConfig, extract_gma, extract_gma_file};
use std::{
	io::{BufReader, Cursor, Read, Write},
	num::NonZeroUsize,
	path::{Path, PathBuf},
};

fn push_nul(buf: &mut Vec<u8>, s: &str) {
	buf.extend_from_slice(s.as_bytes());
	buf.push(0);
}

fn build_gma_from(entries: &[(&str, &[u8])]) -> Vec<u8> {
	let with_crc: Vec<(&str, &[u8], u32)> = entries.iter().map(|(name, data)| (*name, *data, 0)).collect();
	build_gma_with_crc(&with_crc)
}

fn build_gma_with_crc(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
	let mut b = Vec::new();
	b.extend_from_slice(b"GMAD");
	b.push(3);
	b.extend_from_slice(&0u64.to_le_bytes());
	b.extend_from_slice(&0u64.to_le_bytes());
	b.push(0);
	push_nul(&mut b, "Test Addon");
	push_nul(&mut b, "{}");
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

	assert!(format!("{err}").contains("a/bad.txt"), "unexpected error: {err}");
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
	assert!(format!("{err}").contains("bad/crc.txt"), "unexpected error: {err}");
	assert_eq!(std::fs::read(out.join("a/ok.txt")).unwrap(), b"hello");
	assert_eq!(std::fs::read(out.join("bad/crc.txt")).unwrap(), b"hello");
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

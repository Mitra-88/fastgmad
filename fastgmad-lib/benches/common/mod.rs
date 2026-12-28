#![allow(dead_code)]

use fastgmad::extract::ExtractGmaConfig;
use std::{
	fs::File,
	io::{BufWriter, Write},
	num::NonZeroUsize,
	path::{Path, PathBuf},
	sync::atomic::{AtomicU64, Ordering},
};

pub const SINGLE_BYTES: usize = 32 * 1024 * 1024;
pub const MULTI_ENTRIES: usize = 512;
pub const MULTI_ENTRY_BYTES: usize = 64 * 1024;
pub const MULTI_THREADS: usize = 4;
pub const MULTI_BYTES: usize = MULTI_ENTRIES * MULTI_ENTRY_BYTES;

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

pub struct BenchFixtures {
	root: PathBuf,
	pub single: PathBuf,
	pub multi: PathBuf,
	pub empty: PathBuf,
	pub multi_bytes: Vec<u8>,
}

impl BenchFixtures {
	pub fn new(tag: &str) -> Self {
		let root = std::env::temp_dir().join(format!(
			"fastgmad-bench-{}-{tag}-{}",
			std::process::id(),
			NEXT_DIR.fetch_add(1, Ordering::Relaxed)
		));
		let _ = std::fs::remove_dir_all(&root);
		std::fs::create_dir_all(root.join("out")).unwrap();

		let single = root.join("single.gma");
		write_single_gma(&single, SINGLE_BYTES);

		let multi = root.join("multi.gma");
		let multi_bytes = build_multi_gma();
		std::fs::write(&multi, &multi_bytes).unwrap();

		let empty = root.join("empty.gma");
		write_empty_gma(&empty);

		Self {
			root,
			single,
			multi,
			empty,
			multi_bytes,
		}
	}

	pub fn out_dir(&self, name: &str) -> PathBuf {
		self.root.join("out").join(name)
	}
}

impl Drop for BenchFixtures {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.root);
	}
}

pub struct OutDir(pub PathBuf);

impl Drop for OutDir {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.0);
	}
}

pub fn conf(out: PathBuf, threads: usize) -> ExtractGmaConfig {
	ExtractGmaConfig {
		out,
		max_io_threads: NonZeroUsize::new(threads).unwrap(),
		..Default::default()
	}
}

fn push_nul(buf: &mut Vec<u8>, value: &[u8]) {
	buf.extend_from_slice(value);
	buf.push(0);
}

fn write_header(buf: &mut Vec<u8>, title: &str, addon_json: &str, author: &str) {
	buf.extend_from_slice(b"GMAD");
	buf.push(3);
	buf.extend_from_slice(&0u64.to_le_bytes());
	buf.extend_from_slice(&0u64.to_le_bytes());
	buf.push(0);
	push_nul(buf, title.as_bytes());
	push_nul(buf, addon_json.as_bytes());
	push_nul(buf, author.as_bytes());
	buf.extend_from_slice(&0u32.to_le_bytes());
}

fn pattern_block(seed: u64) -> Vec<u8> {
	let mut block = vec![0u8; MULTI_ENTRY_BYTES];
	let mut state = seed | 1;
	for chunk in block.as_chunks_mut::<8>().0 {
		state ^= state << 13;
		state ^= state >> 7;
		state ^= state << 17;
		*chunk = state.to_le_bytes();
	}
	block
}

fn build_multi_gma() -> Vec<u8> {
	let mut blocks = Vec::with_capacity(MULTI_ENTRIES);
	let mut crcs = Vec::with_capacity(MULTI_ENTRIES);
	for index in 0..MULTI_ENTRIES {
		let block = pattern_block(0x9E37_79B9_7F4A_7C15 ^ index as u64);
		crcs.push(crc32fast::hash(&block));
		blocks.push(block);
	}

	let mut buf = Vec::with_capacity(MULTI_BYTES + 64 * 1024);
	write_header(&mut buf, "Bench Addon", "{}", "bench");
	for (index, crc) in crcs.iter().enumerate() {
		let name = format!("dir{:02}/file_{index:04}.bin", index % 16);
		buf.extend_from_slice(&(index as u32 + 1).to_le_bytes());
		push_nul(&mut buf, name.as_bytes());
		buf.extend_from_slice(&(MULTI_ENTRY_BYTES as u64).to_le_bytes());
		buf.extend_from_slice(&crc.to_le_bytes());
	}
	buf.extend_from_slice(&0u32.to_le_bytes());
	for block in &blocks {
		buf.extend_from_slice(block);
	}
	buf
}

fn write_single_gma(path: &Path, size: usize) {
	let block = pattern_block(0x1234_5678_9ABC_DEF0);
	let mut hasher = crc32fast::Hasher::new();
	let mut remaining = size;
	while remaining > 0 {
		let chunk = remaining.min(block.len());
		hasher.update(&block[..chunk]);
		remaining -= chunk;
	}

	let mut header = Vec::new();
	write_header(&mut header, "Bench Addon", "{}", "bench");
	header.extend_from_slice(&1u32.to_le_bytes());
	push_nul(&mut header, b"big.bin");
	header.extend_from_slice(&(size as u64).to_le_bytes());
	header.extend_from_slice(&hasher.finalize().to_le_bytes());
	header.extend_from_slice(&0u32.to_le_bytes());

	let mut writer = BufWriter::with_capacity(1 << 20, File::create(path).unwrap());
	writer.write_all(&header).unwrap();
	let mut remaining = size;
	while remaining > 0 {
		let chunk = remaining.min(block.len());
		writer.write_all(&block[..chunk]).unwrap();
		remaining -= chunk;
	}
	writer.flush().unwrap();
}

fn write_empty_gma(path: &Path) {
	let mut buf = Vec::new();
	write_header(&mut buf, "Bench Addon", "{}", "bench");
	buf.extend_from_slice(&0u32.to_le_bytes());
	std::fs::write(path, buf).unwrap();
}

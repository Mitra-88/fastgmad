mod common;

use common::{BenchFixtures, MULTI_THREADS, conf};
use fastgmad::extract::{extract_gma, extract_gma_file};
use std::io::Cursor;

fn main() {
	divan::main();
}

#[divan::bench(sample_count = 20)]
fn file_single_32mib_1thread(bencher: divan::Bencher) {
	let fx = BenchFixtures::new("divan-single");
	let conf = conf(fx.out_dir("out"), 1);
	bencher.bench_local(|| {
		let summary = extract_gma_file(&conf, &fx.single).unwrap();
		divan::black_box(summary);
	});
}

#[divan::bench(sample_count = 20)]
fn file_multi_512x64kib_1thread(bencher: divan::Bencher) {
	let fx = BenchFixtures::new("divan-multi-1");
	let conf = conf(fx.out_dir("out"), 1);
	bencher.bench_local(|| {
		let summary = extract_gma_file(&conf, &fx.multi).unwrap();
		divan::black_box(summary);
	});
}

#[divan::bench(sample_count = 20)]
fn file_multi_512x64kib_4threads(bencher: divan::Bencher) {
	let fx = BenchFixtures::new("divan-multi-4");
	let conf = conf(fx.out_dir("out"), MULTI_THREADS);
	bencher.bench_local(|| {
		let summary = extract_gma_file(&conf, &fx.multi).unwrap();
		divan::black_box(summary);
	});
}

#[divan::bench(sample_count = 20)]
fn stream_multi_512x64kib_1thread(bencher: divan::Bencher) {
	let fx = BenchFixtures::new("divan-stream-1");
	let conf = conf(fx.out_dir("out"), 1);
	bencher.bench_local(|| {
		let mut cursor = Cursor::new(fx.multi_bytes.as_slice());
		let summary = extract_gma(&conf, &mut cursor).unwrap();
		divan::black_box(summary);
	});
}

#[divan::bench(sample_count = 20)]
fn stream_multi_512x64kib_4threads(bencher: divan::Bencher) {
	let fx = BenchFixtures::new("divan-stream-4");
	let conf = conf(fx.out_dir("out"), MULTI_THREADS);
	bencher.bench_local(|| {
		let mut cursor = Cursor::new(fx.multi_bytes.as_slice());
		let summary = extract_gma(&conf, &mut cursor).unwrap();
		divan::black_box(summary);
	});
}

#[divan::bench(sample_count = 100)]
fn file_empty_1thread(bencher: divan::Bencher) {
	let fx = BenchFixtures::new("divan-empty-1");
	let conf = conf(fx.out_dir("out"), 1);
	bencher.bench_local(|| {
		let summary = extract_gma_file(&conf, &fx.empty).unwrap();
		divan::black_box(summary);
	});
}

#[divan::bench(sample_count = 100)]
fn file_empty_4threads(bencher: divan::Bencher) {
	let fx = BenchFixtures::new("divan-empty-4");
	let conf = conf(fx.out_dir("out"), MULTI_THREADS);
	bencher.bench_local(|| {
		let summary = extract_gma_file(&conf, &fx.empty).unwrap();
		divan::black_box(summary);
	});
}

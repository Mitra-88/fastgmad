mod common;

use common::{BenchFixtures, MULTI_BYTES, MULTI_THREADS, OutDir, SINGLE_BYTES, conf};
use criterion::{BatchSize, Criterion, Throughput, criterion_group, criterion_main};
use fastgmad::extract::{extract_gma, extract_gma_file};
use std::io::Cursor;

fn file_benchmarks(c: &mut Criterion) {
	let fx = BenchFixtures::new("criterion");

	let mut group = c.benchmark_group("extract_gma_file");
	group.throughput(Throughput::Bytes(SINGLE_BYTES as u64));
	group.bench_function("single_32mib_1thread", |b| {
		let mut seq = 0u64;
		b.iter_batched(
			|| {
				seq += 1;
				let out = fx.out_dir(&format!("single-{seq}"));
				let conf = conf(out.clone(), 1);
				(out, conf)
			},
			|(out, conf)| {
				extract_gma_file(&conf, &fx.single).unwrap();
				OutDir(out)
			},
			BatchSize::PerIteration,
		);
	});

	group.throughput(Throughput::Bytes(MULTI_BYTES as u64));
	for threads in [1usize, MULTI_THREADS] {
		group.bench_function(format!("multi_512x64kib_{threads}threads"), |b| {
			let mut seq = 0u64;
			b.iter_batched(
				|| {
					seq += 1;
					let out = fx.out_dir(&format!("multi-{threads}-{seq}"));
					let conf = conf(out.clone(), threads);
					(out, conf)
				},
				|(out, conf)| {
					extract_gma_file(&conf, &fx.multi).unwrap();
					OutDir(out)
				},
				BatchSize::PerIteration,
			);
		});
	}
	group.finish();

	let mut group = c.benchmark_group("extract_gma_file_empty");
	for threads in [1usize, MULTI_THREADS] {
		group.bench_function(format!("{threads}threads"), |b| {
			let mut seq = 0u64;
			b.iter_batched(
				|| {
					seq += 1;
					let out = fx.out_dir(&format!("empty-{threads}-{seq}"));
					let conf = conf(out.clone(), threads);
					(out, conf)
				},
				|(out, conf)| {
					extract_gma_file(&conf, &fx.empty).unwrap();
					OutDir(out)
				},
				BatchSize::PerIteration,
			);
		});
	}
	group.finish();
}

fn stream_benchmarks(c: &mut Criterion) {
	let fx = BenchFixtures::new("criterion-stream");

	let mut group = c.benchmark_group("extract_gma_stream");
	group.throughput(Throughput::Bytes(MULTI_BYTES as u64));
	for threads in [1usize, MULTI_THREADS] {
		group.bench_function(format!("multi_512x64kib_{threads}threads"), |b| {
			let mut seq = 0u64;
			b.iter_batched(
				|| {
					seq += 1;
					let out = fx.out_dir(&format!("stream-{threads}-{seq}"));
					let conf = conf(out.clone(), threads);
					(out, conf)
				},
				|(out, conf)| {
					let mut cursor = Cursor::new(fx.multi_bytes.as_slice());
					extract_gma(&conf, &mut cursor).unwrap();
					OutDir(out)
				},
				BatchSize::PerIteration,
			);
		});
	}
	group.finish();
}

criterion_group!(benches, file_benchmarks, stream_benchmarks);
criterion_main!(benches);

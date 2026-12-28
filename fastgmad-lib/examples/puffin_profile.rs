use fastgmad::extract::{ExtractGmaConfig, extract_gma, extract_gma_file};
use profiling::puffin::{self, GlobalFrameView, MergeScope, ScopeCollection, merge_scopes_for_thread};
use std::{fs::File, io::BufReader, num::NonZeroUsize, path::PathBuf, time::Instant};

fn main() {
	let mut args = std::env::args().skip(1).peekable();
	let stdin_mode = args.peek().is_some_and(|arg| arg == "--stdin");
	if stdin_mode {
		args.next();
	}
	let (Some(gma), Some(out)) = (args.next(), args.next()) else {
		eprintln!("usage: puffin_profile [--stdin] <gma-file> <out-dir> [threads]");
		std::process::exit(2);
	};
	let threads: usize = args
		.next()
		.map(|value| value.parse().expect("threads must be a positive integer"))
		.unwrap_or(1);
	let threads = NonZeroUsize::new(threads).expect("threads must be greater than zero");
	let gma = PathBuf::from(gma);
	let out = PathBuf::from(out);
	let _ = std::fs::remove_dir_all(&out);

	let conf = ExtractGmaConfig {
		out: out.clone(),
		max_io_threads: threads,
		..Default::default()
	};

	puffin::set_scopes_on(true);
	let view = GlobalFrameView::default();
	let start = Instant::now();
	let summary = if stdin_mode {
		let file = File::open(&gma).expect("open GMA file");
		let mut reader = BufReader::with_capacity(1 << 20, file);
		extract_gma(&conf, &mut reader).expect("extract failed")
	} else {
		extract_gma_file(&conf, &gma).expect("extract failed")
	};
	let elapsed = start.elapsed();
	puffin::GlobalProfiler::lock().new_frame();

	println!(
		"wall_ms={:.3} entries={} crc_checked={} threads={} mode={} out={}",
		elapsed.as_secs_f64() * 1000.0,
		summary.entries,
		summary.crc_checked,
		threads,
		if stdin_mode { "stream" } else { "file" },
		out.display()
	);

	let view = view.lock();
	let Some(frame) = view.latest_frame() else {
		eprintln!("no puffin frame captured");
		return;
	};
	let unpacked = match frame.unpacked() {
		Ok(unpacked) => unpacked,
		Err(_) => {
			eprintln!("could not unpack puffin frame");
			return;
		}
	};
	let frames = [unpacked];
	for thread_info in frames[0].thread_streams.keys() {
		let merged = merge_scopes_for_thread(view.scope_collection(), &frames, thread_info).expect("merge puffin scopes");
		println!("thread {thread_info:?}");
		for scope in &merged {
			print_scope(view.scope_collection(), scope, 1);
		}
	}
}

fn print_scope(scopes: &ScopeCollection, scope: &MergeScope<'_>, depth: usize) {
	let details = scopes.fetch_by_id(&scope.id);
	let name = match details {
		Some(details) => details.scope_name.as_deref().unwrap_or(&details.function_name),
		None => "<unknown>",
	};
	println!(
		"{indent}{name}: total_ms={:.3} max_ms={:.3} pieces={}",
		scope.total_duration_ns as f64 / 1_000_000.0,
		scope.max_duration_ns as f64 / 1_000_000.0,
		scope.num_pieces,
		indent = "  ".repeat(depth)
	);
	for child in &scope.children {
		print_scope(scopes, child, depth + 1);
	}
}

use std::{
	path::PathBuf,
	process::{Command, Stdio},
};

const HELLO_CRC: u32 = 0x3610_a686;

fn gma_entry(name: &str, data: &[u8], entry_crc: u32) -> Vec<u8> {
	let mut b = b"GMAD".to_vec();
	b.push(3);
	b.extend_from_slice(&[0u8; 16]);
	b.push(0);
	b.extend_from_slice(b"Test\0{}\0author\0");
	b.extend_from_slice(&0u32.to_le_bytes());
	b.extend_from_slice(&1u32.to_le_bytes());
	b.extend_from_slice(name.as_bytes());
	b.push(0);
	b.extend_from_slice(&(data.len() as u64).to_le_bytes());
	b.extend_from_slice(&entry_crc.to_le_bytes());
	b.extend_from_slice(&0u32.to_le_bytes());
	b.extend_from_slice(data);
	b
}

fn gma(entry_crc: u32) -> Vec<u8> {
	gma_entry("lua/a.lua", b"hello", entry_crc)
}

struct Run {
	code: i32,
	stdout: String,
	stderr: String,
	dir: PathBuf,
}

fn run_case(tag: &str, bytes: &[u8], extra: &[&str]) -> Run {
	let dir: PathBuf = std::env::temp_dir().join(format!("fastgmad-bin-test-{}-{tag}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	let gma_path = dir.join("addon.gma");
	std::fs::write(&gma_path, bytes).unwrap();

	let output = Command::new(env!("CARGO_BIN_EXE_fastgmad"))
		.arg("extract")
		.args(extra)
		.arg("-file")
		.arg(&gma_path)
		.arg("-out")
		.arg(dir.join("out"))
		.stdin(Stdio::null())
		.output()
		.unwrap();

	Run {
		code: output.status.code().unwrap(),
		stdout: String::from_utf8(output.stdout).unwrap(),
		stderr: String::from_utf8(output.stderr).unwrap(),
		dir,
	}
}

#[test]
fn success_prints_one_json_line_on_piped_stdout() {
	let run = run_case("ok", &gma(HELLO_CRC), &[]);
	assert_eq!(run.code, 0);
	assert_eq!(
		run.stdout,
		"{\"v\":1,\"entries\":1,\"bad_names\":0,\"crc_checked\":1,\"crc_mismatch\":0}\n"
	);
	let _ = std::fs::remove_dir_all(&run.dir);
}

#[test]
fn crc_mismatch_warns_but_exits_zero() {
	let run = run_case("crc", &gma(HELLO_CRC ^ 1), &[]);
	assert_eq!(run.code, 0);
	assert!(run.stdout.contains("\"crc_mismatch\":1"), "unexpected stdout: {}", run.stdout);
	assert!(run.stderr.contains("CRC mismatch"), "unexpected stderr: {}", run.stderr);
	assert_eq!(std::fs::read(run.dir.join("out/lua/a.lua")).unwrap(), b"hello");
	let _ = std::fs::remove_dir_all(&run.dir);
}

#[test]
fn strict_crc_mismatch_exits_one_and_names_the_file() {
	let run = run_case("strict", &gma(HELLO_CRC ^ 1), &["--strict"]);
	assert_eq!(run.code, 1);
	assert_eq!(run.stdout, "");
	assert!(run.stderr.replace('\\', "/").contains("lua/a.lua"), "unexpected stderr: {}", run.stderr);
	assert_eq!(std::fs::read(run.dir.join("out/lua/a.lua")).unwrap(), b"hello");
	let _ = std::fs::remove_dir_all(&run.dir);
}

#[test]
fn truncated_input_exits_one_with_empty_stdout() {
	let mut bytes = gma(HELLO_CRC);
	bytes.truncate(bytes.len() - 2);
	let run = run_case("truncated", &bytes, &[]);
	assert_eq!(run.code, 1);
	assert_eq!(run.stdout, "");
	let _ = std::fs::remove_dir_all(&run.dir);
}

#[test]
fn no_arguments_exits_two_with_usage_on_stderr() {
	let output = Command::new(env!("CARGO_BIN_EXE_fastgmad")).stdin(Stdio::null()).output().unwrap();
	assert_eq!(output.status.code(), Some(2));
	assert!(output.stdout.is_empty());
	let stderr = String::from_utf8(output.stderr).unwrap();
	assert!(stderr.contains("Fastgmad"));
	assert!(stderr.contains("Usage:"));
	assert!(stderr.contains("--strict"));
}

#[test]
fn help_exits_zero_with_usage_on_stdout() {
	let output = Command::new(env!("CARGO_BIN_EXE_fastgmad"))
		.arg("--help")
		.stdin(Stdio::null())
		.output()
		.unwrap();
	assert_eq!(output.status.code(), Some(0));
	assert!(output.stderr.is_empty());
	let stdout = String::from_utf8(output.stdout).unwrap();
	assert!(stdout.starts_with("Fastgmad "));
	assert!(stdout.contains("Usage:"));
	assert!(stdout.contains("Options:"));
	assert!(stdout.contains("-max-io-threads"));
}

#[test]
fn version_reports_build_details() {
	let output = Command::new(env!("CARGO_BIN_EXE_fastgmad"))
		.arg("--version")
		.stdin(Stdio::null())
		.output()
		.unwrap();
	assert_eq!(output.status.code(), Some(0));
	assert!(output.stderr.is_empty());
	let stdout = String::from_utf8(output.stdout).unwrap();
	assert!(stdout.starts_with("Fastgmad "));
	for label in ["Profile", "Built", "Commit", "Target"] {
		assert!(stdout.contains(label), "missing {label} in: {stdout}");
	}
}

#[test]
fn extract_help_flags_exit_zero_with_usage_on_stdout() {
	for flag in ["-h", "--help"] {
		let output = Command::new(env!("CARGO_BIN_EXE_fastgmad"))
			.args(["extract", flag])
			.stdin(Stdio::null())
			.output()
			.unwrap();
		assert_eq!(output.status.code(), Some(0), "flag {flag}");
		assert!(output.stderr.is_empty(), "flag {flag}");
		let stdout = String::from_utf8(output.stdout).unwrap();
		assert!(stdout.starts_with("Fastgmad "), "flag {flag}: {stdout}");
		assert!(stdout.contains("Usage:"), "flag {flag}: {stdout}");
		assert!(stdout.contains("Options:"), "flag {flag}: {stdout}");
	}
}

#[test]
fn extract_version_flags_exit_zero_with_build_details() {
	for flag in ["-V", "--version"] {
		let output = Command::new(env!("CARGO_BIN_EXE_fastgmad"))
			.args(["extract", flag])
			.stdin(Stdio::null())
			.output()
			.unwrap();
		assert_eq!(output.status.code(), Some(0), "flag {flag}");
		assert!(output.stderr.is_empty(), "flag {flag}");
		let stdout = String::from_utf8(output.stdout).unwrap();
		assert!(stdout.starts_with("Fastgmad "), "flag {flag}: {stdout}");
		for label in ["Profile", "Built", "Commit", "Target"] {
			assert!(stdout.contains(label), "flag {flag}: missing {label} in: {stdout}");
		}
	}
}

#[test]
fn newline_in_bad_entry_name_cannot_forge_log_lines() {
	let run = run_case("newline-name", &gma_entry("../bad\nEforged", b"x", 0), &[]);
	assert_eq!(run.code, 0);
	assert!(run.stdout.contains("\"bad_names\":1"), "unexpected stdout: {}", run.stdout);
	assert_eq!(std::fs::read(run.dir.join("out/badnames/0.unk")).unwrap(), b"x");
	assert!(!run.stderr.contains("\nEforged"), "unprefixed forged line in stderr: {:?}", run.stderr);
	for line in run.stderr.lines().filter(|line| !line.is_empty()) {
		assert!(
			line.starts_with('E') || line.starts_with('W') || line.starts_with("[+"),
			"unprefixed log line: {line:?}"
		);
		assert!(!line.starts_with("Eforged"), "forged error line: {line:?}");
	}
	let _ = std::fs::remove_dir_all(&run.dir);
}

#[test]
fn carriage_return_and_escape_in_entry_name_cannot_forge_lines_or_ansi() {
	let name = "../bad\rEforged\x1b[31m";
	let mut bytes = gma_entry(name, b"hello", 0);
	bytes.truncate(bytes.len() - 2);
	let run = run_case("cr-esc-name", &bytes, &[]);
	assert_eq!(run.code, 1);
	assert!(!run.stderr.contains('\r'), "raw CR in stderr: {:?}", run.stderr);
	assert!(!run.stderr.contains('\x1b'), "raw ESC in stderr: {:?}", run.stderr);
	for line in run.stderr.lines().filter(|line| !line.is_empty()) {
		assert!(
			line.starts_with('E') || line.starts_with('W') || line.starts_with("[+"),
			"unprefixed log line: {line:?}"
		);
		assert!(!line.starts_with("Eforged"), "forged error line: {line:?}");
	}
	let error_lines: Vec<&str> = run.stderr.lines().filter(|line| line.starts_with('E')).collect();
	assert_eq!(error_lines.len(), 1, "unexpected error lines in stderr: {error_lines:?}");
	assert!(error_lines[0].contains("truncated"), "unexpected error line: {:?}", error_lines[0]);
	let _ = std::fs::remove_dir_all(&run.dir);
}

#[test]
fn positional_extra_argument_exits_two() {
	let dir: PathBuf = std::env::temp_dir().join(format!("fastgmad-bin-test-{}-positional-extra", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	let gma_path = dir.join("addon.gma");
	std::fs::write(&gma_path, gma(HELLO_CRC)).unwrap();
	let output = Command::new(env!("CARGO_BIN_EXE_fastgmad"))
		.arg(&gma_path)
		.arg("--strict")
		.stdin(Stdio::null())
		.output()
		.unwrap();
	assert_eq!(output.status.code(), Some(2));
	assert!(output.stdout.is_empty());
	assert!(String::from_utf8(output.stderr).unwrap().contains("Unexpected argument"));
	assert!(!dir.join("addon").exists());
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn positional_output_file_conflict_exits_two() {
	let dir: PathBuf = std::env::temp_dir().join(format!("fastgmad-bin-test-{}-positional-conflict", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	let gma_path = dir.join("addon.gma");
	std::fs::write(&gma_path, gma(HELLO_CRC)).unwrap();
	std::fs::write(dir.join("addon"), b"not a directory").unwrap();
	let output = Command::new(env!("CARGO_BIN_EXE_fastgmad"))
		.arg(&gma_path)
		.stdin(Stdio::null())
		.output()
		.unwrap();
	assert_eq!(output.status.code(), Some(2));
	assert!(output.stdout.is_empty());
	assert!(String::from_utf8(output.stderr).unwrap().contains("Default output path exists as a file"));
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn default_output_path_with_trailing_parent_component_exits_two() {
	let root: PathBuf = std::env::temp_dir().join(format!("fastgmad-bin-test-{}-dot-output", std::process::id()));
	let _ = std::fs::remove_dir_all(&root);
	std::fs::create_dir_all(root.join("dir")).unwrap();
	for name in ["..gma", "...gma"] {
		let input = root.join("dir").join(name);
		std::fs::write(&input, gma(HELLO_CRC)).unwrap();
		let input_arg = input.to_string_lossy().into_owned();
		for args in [vec!["extract".to_string(), "-file".to_string(), input_arg.clone()], vec![input_arg]] {
			let output = Command::new(env!("CARGO_BIN_EXE_fastgmad"))
				.args(&args)
				.stdin(Stdio::null())
				.output()
				.unwrap();
			assert_eq!(output.status.code(), Some(2), "args: {args:?}");
			assert!(output.stdout.is_empty(), "args: {args:?}");
			let stderr = String::from_utf8(output.stderr).unwrap();
			assert!(stderr.contains("-out"), "stderr missing -out hint for {args:?}: {stderr}");
		}
	}
	assert!(!root.join("addon.json").exists());
	assert!(!root.join("dir").join("addon.json").exists());
	let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn dot_gma_direct_argument_uses_default_output_validation() {
	let dir: PathBuf = std::env::temp_dir().join(format!("fastgmad-bin-test-{}-dot-gma-direct", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	std::fs::write(dir.join(".gma"), gma(HELLO_CRC)).unwrap();
	let output = Command::new(env!("CARGO_BIN_EXE_fastgmad"))
		.current_dir(&dir)
		.arg(".gma")
		.stdin(Stdio::null())
		.output()
		.unwrap();
	assert_eq!(output.status.code(), Some(2));
	assert!(output.stdout.is_empty());
	let stderr = String::from_utf8(output.stderr).unwrap();
	assert!(stderr.contains("Default output path is invalid"), "unexpected stderr: {stderr}");
	assert!(stderr.contains("-out"), "unexpected stderr: {stderr}");
	assert!(!stderr.contains("Unknown command"), "unexpected stderr: {stderr}");
	assert!(!dir.join("addon.json").exists());
	assert!(!dir.join("out").exists());
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dot_gma_extracts_with_explicit_output() {
	let dir: PathBuf = std::env::temp_dir().join(format!("fastgmad-bin-test-{}-dot-gma-extract", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	std::fs::write(dir.join(".gma"), gma(HELLO_CRC)).unwrap();
	let output = Command::new(env!("CARGO_BIN_EXE_fastgmad"))
		.current_dir(&dir)
		.args(["extract", "-file", ".gma", "-out", "out"])
		.stdin(Stdio::null())
		.output()
		.unwrap();
	assert_eq!(output.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&output.stderr));
	assert!(String::from_utf8_lossy(&output.stdout).contains("\"entries\":1"));
	assert_eq!(std::fs::read(dir.join("out/lua/a.lua")).unwrap(), b"hello");
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn default_output_path_extracts_next_to_input() {
	let dir: PathBuf = std::env::temp_dir().join(format!("fastgmad-bin-test-{}-default-out", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	std::fs::write(dir.join("addon.gma"), gma(HELLO_CRC)).unwrap();
	let output = Command::new(env!("CARGO_BIN_EXE_fastgmad"))
		.current_dir(&dir)
		.args(["extract", "-file", "addon.gma"])
		.stdin(Stdio::null())
		.output()
		.unwrap();
	assert_eq!(output.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&output.stderr));
	assert!(String::from_utf8_lossy(&output.stdout).contains("\"entries\":1"));
	assert_eq!(std::fs::read(dir.join("addon/lua/a.lua")).unwrap(), b"hello");
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn option_token_after_out_is_rejected() {
	let dir: PathBuf = std::env::temp_dir().join(format!("fastgmad-bin-test-{}-option-value", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	std::fs::write(dir.join("addon.gma"), gma(HELLO_CRC)).unwrap();
	for token in ["--strict", "--protocol"] {
		let output = Command::new(env!("CARGO_BIN_EXE_fastgmad"))
			.current_dir(&dir)
			.args(["extract", "-out", token, "-file", "addon.gma"])
			.stdin(Stdio::null())
			.output()
			.unwrap();
		assert_eq!(output.status.code(), Some(2));
		assert!(output.stdout.is_empty());
		assert!(String::from_utf8(output.stderr).unwrap().contains("Expected a value after -out"));
		assert!(!dir.join(token).exists());
	}
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn line_separator_in_valid_entry_name_stays_in_one_error_line() {
	let run = run_case(
		"unicode-line-separator",
		&gma_entry("a\u{2028}b.txt", b"hello", HELLO_CRC ^ 1),
		&["--strict"],
	);
	assert_eq!(run.code, 1);
	let error_lines: Vec<&str> = run.stderr.lines().filter(|line| line.starts_with('E')).collect();
	assert_eq!(error_lines.len(), 1, "unexpected error lines: {error_lines:?}");
	assert!(error_lines[0].contains("CRC mismatch"), "unexpected error line: {:?}", error_lines[0]);
	assert!(error_lines[0].contains("a\\u{2028}b.txt"), "unexpected error line: {:?}", error_lines[0]);
	let _ = std::fs::remove_dir_all(&run.dir);
}

#[test]
fn conflicting_file_and_stdin_exits_two() {
	let dir: PathBuf = std::env::temp_dir().join(format!("fastgmad-bin-test-{}-input-conflict", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	let gma_path = dir.join("addon.gma");
	std::fs::write(&gma_path, gma(HELLO_CRC)).unwrap();
	for extra in [
		vec!["-file", gma_path.to_str().unwrap(), "-stdin"],
		vec!["-stdin", "-file", gma_path.to_str().unwrap()],
	] {
		let output = Command::new(env!("CARGO_BIN_EXE_fastgmad"))
			.arg("extract")
			.args(&extra)
			.arg("-out")
			.arg(dir.join("out"))
			.stdin(Stdio::null())
			.output()
			.unwrap();
		assert_eq!(output.status.code(), Some(2));
		assert!(output.stdout.is_empty());
		assert!(String::from_utf8(output.stderr).unwrap().contains("Specify only one"));
	}
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn protocol_prints_handshake_json() {
	let expected = format!("{{\"v\":1,\"report_v\":2,\"version\":\"{}\"}}\n", env!("CARGO_PKG_VERSION"));
	for extra in [vec![], vec!["junk"]] {
		let output = Command::new(env!("CARGO_BIN_EXE_fastgmad"))
			.arg("--protocol")
			.args(&extra)
			.stdin(Stdio::null())
			.output()
			.unwrap();
		assert_eq!(output.status.code(), Some(0), "extra {extra:?}");
		assert!(output.stderr.is_empty(), "extra {extra:?}");
		assert_eq!(String::from_utf8(output.stdout).unwrap(), expected, "extra {extra:?}");
	}
}

#[test]
fn extract_report_writes_schema_v2_and_keeps_summary_line() {
	let tag = "report-ok";
	let dir: PathBuf = std::env::temp_dir().join(format!("fastgmad-bin-test-{}-{tag}", std::process::id()));
	let report_path = dir.join("report.json");
	let run = run_case(tag, &gma(HELLO_CRC), &["--report", report_path.to_str().unwrap()]);
	assert_eq!(run.code, 0, "stderr: {}", run.stderr);
	assert_eq!(
		run.stdout,
		"{\"v\":1,\"entries\":1,\"bad_names\":0,\"crc_checked\":1,\"crc_mismatch\":0}\n"
	);
	let report: serde_json::Value = serde_json::from_slice(&std::fs::read(&report_path).unwrap()).unwrap();
	assert_eq!(report["v"], 2);
	assert_eq!(report["tool"], "fastgmad");
	let entries = report["entries"].as_array().unwrap();
	assert_eq!(entries.len(), 1);
	assert_eq!(entries[0]["index"], 0);
	assert_eq!(entries[0]["path"], "lua/a.lua");
	assert_eq!(entries[0]["output"], "lua/a.lua");
	assert_eq!(entries[0]["declared_size"], 5);
	assert_eq!(entries[0]["written"], 5);
	assert_eq!(entries[0]["crc_expected"], HELLO_CRC);
	assert_eq!(entries[0]["crc_actual"], HELLO_CRC);
	assert_eq!(entries[0]["crc_status"], "match");
	assert_eq!(entries[0]["status"], "ok");
	assert_eq!(report["summary"]["entries"], 1);
	assert_eq!(report["summary"]["bad_names"], 0);
	assert_eq!(report["summary"]["crc_checked"], 1);
	assert_eq!(report["summary"]["crc_mismatch"], 0);
	let _ = std::fs::remove_dir_all(&run.dir);
}

#[test]
fn extract_report_write_failure_exits_one_without_summary() {
	let dir: PathBuf = std::env::temp_dir().join(format!("fastgmad-bin-test-{}-report-fail", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	let gma_path = dir.join("addon.gma");
	std::fs::write(&gma_path, gma(HELLO_CRC)).unwrap();
	let report_path = dir.join("report.json");
	std::fs::create_dir_all(&report_path).unwrap();
	let output = Command::new(env!("CARGO_BIN_EXE_fastgmad"))
		.args(["extract", "-file"])
		.arg(&gma_path)
		.arg("-out")
		.arg(dir.join("out"))
		.arg("--report")
		.arg(&report_path)
		.stdin(Stdio::null())
		.output()
		.unwrap();
	assert_eq!(output.status.code(), Some(1), "stderr: {}", String::from_utf8_lossy(&output.stderr));
	assert!(output.stdout.is_empty(), "stdout: {}", String::from_utf8_lossy(&output.stdout));
	let stderr = String::from_utf8(output.stderr).unwrap();
	assert!(stderr.contains("extraction report"), "unexpected stderr: {stderr}");
	assert!(report_path.is_dir());
	for entry in std::fs::read_dir(&dir).unwrap() {
		let path = entry.unwrap().path();
		assert_ne!(
			path.extension().and_then(|ext| ext.to_str()),
			Some("tmp"),
			"leftover temp file: {}",
			path.display()
		);
	}
	let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn failed_extraction_writes_no_report() {
	let tag = "report-fail-extract";
	let dir: PathBuf = std::env::temp_dir().join(format!("fastgmad-bin-test-{}-{tag}", std::process::id()));
	let report_path = dir.join("report.json");
	let mut bytes = gma(HELLO_CRC);
	bytes.truncate(bytes.len() - 2);
	let run = run_case(tag, &bytes, &["--report", report_path.to_str().unwrap()]);
	assert_eq!(run.code, 1);
	assert!(run.stdout.is_empty(), "stdout: {}", run.stdout);
	assert!(!report_path.exists(), "failed extraction wrote report");
	let _ = std::fs::remove_dir_all(&run.dir);
}

#[test]
fn report_missing_value_exits_two_with_usage() {
	let dir: PathBuf = std::env::temp_dir().join(format!("fastgmad-bin-test-{}-report-missing", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	std::fs::create_dir_all(&dir).unwrap();
	let gma_path = dir.join("addon.gma");
	std::fs::write(&gma_path, gma(HELLO_CRC)).unwrap();
	let gma_arg = gma_path.to_str().unwrap().to_string();
	let out = dir.join("out");
	let out_arg = out.to_str().unwrap().to_string();
	for extra in [vec!["--report".to_string()], vec!["--report".to_string(), "--strict".to_string()]] {
		let mut args = vec![
			"extract".to_string(),
			"-file".to_string(),
			gma_arg.clone(),
			"-out".to_string(),
			out_arg.clone(),
		];
		args.extend(extra);
		let output = Command::new(env!("CARGO_BIN_EXE_fastgmad"))
			.args(&args)
			.stdin(Stdio::null())
			.output()
			.unwrap();
		assert_eq!(output.status.code(), Some(2), "args {args:?}");
		assert!(output.stdout.is_empty(), "args {args:?}");
		let stderr = String::from_utf8(output.stderr).unwrap();
		assert!(stderr.contains("Expected a value after --report"), "unexpected stderr: {stderr}");
		assert!(stderr.contains("Usage:"), "unexpected stderr: {stderr}");
		assert!(!dir.join("--strict").exists());
	}

	let output = Command::new(env!("CARGO_BIN_EXE_fastgmad"))
		.arg(&gma_path)
		.args(["--report", "report.json"])
		.stdin(Stdio::null())
		.output()
		.unwrap();
	assert_eq!(output.status.code(), Some(2));
	assert!(output.stdout.is_empty());
	let stderr = String::from_utf8(output.stderr).unwrap();
	assert!(stderr.contains("Unexpected argument"), "unexpected stderr: {stderr}");
	assert!(!dir.join("report.json").exists());

	let output = Command::new(env!("CARGO_BIN_EXE_fastgmad"))
		.args(["--report", "report.json"])
		.stdin(Stdio::null())
		.output()
		.unwrap();
	assert_eq!(output.status.code(), Some(2));
	assert!(output.stdout.is_empty());
	let stderr = String::from_utf8(output.stderr).unwrap();
	assert!(stderr.contains("Usage:"), "unexpected stderr: {stderr}");
	assert!(!dir.join("report.json").exists());
	let _ = std::fs::remove_dir_all(&dir);
}

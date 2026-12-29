use vergen_gitcl::{Build, Emitter, Gitcl};

fn main() {
	println!("cargo:rerun-if-changed=build.rs");
	println!("cargo:rerun-if-changed=src/usage.txt");
	println!("cargo:rerun-if-env-changed=PROFILE");
	println!("cargo:rerun-if-env-changed=TARGET");

	let profile = match std::env::var("PROFILE").as_deref() {
		Ok("release") => "release",
		_ => "dev",
	};
	println!("cargo:rustc-env=FASTGMAD_BUILD_PROFILE={profile}");
	let target = std::env::var("TARGET").unwrap_or_else(|_| "unknown".to_string());
	println!("cargo:rustc-env=FASTGMAD_BUILD_TARGET={target}");

	let build = Build::builder().build_timestamp(true).build();
	let gitcl = Gitcl::builder().sha(false).dirty(true).build();
	Emitter::default()
		.add_instructions(&build)
		.expect("failed to add build instructions")
		.add_instructions(&gitcl)
		.expect("failed to add git instructions")
		.emit()
		.expect("failed to emit build metadata");

	let manifest_dir = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is not set"));
	let usage = std::fs::read_to_string(manifest_dir.join("src/usage.txt")).expect("failed to read usage.txt");
	let usage = usage.trim_end();
	let readme_path = manifest_dir
		.parent()
		.expect("fastgmad-bin has no workspace parent directory")
		.join("README.md");
	let readme = match std::fs::read_to_string(&readme_path) {
		Ok(readme) => readme,
		Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
			println!("cargo:warning=README.md not found; skipping usage block update");
			return;
		}
		Err(error) => panic!("failed to read README.md: {error}"),
	};

	const BEGIN: &str = "<!--BEGINUSAGE><!-->";
	const END: &str = "<!--ENDUSAGE><!-->";

	let usage_start = readme.find(BEGIN).expect("BEGIN marker not found in README") + BEGIN.len();
	let usage_end = readme[usage_start..]
		.find(END)
		.map(|i| usage_start + i)
		.expect("END marker not found after BEGIN in README");

	let updated = format!("{}\n```\n{usage}\n```\n{}", &readme[..usage_start], &readme[usage_end..]);
	let temp_path = readme_path.with_file_name(format!(".README.md.tmp-{}", std::process::id()));
	std::fs::write(&temp_path, updated).expect("failed to write temporary README.md");
	std::fs::rename(&temp_path, &readme_path).expect("failed to replace README.md");
}

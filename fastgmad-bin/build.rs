use std::path::Path;
use vergen_gitcl::{Build, Emitter, Gitcl};

fn main() {
	println!("cargo:rerun-if-changed=build.rs");
	println!("cargo:rerun-if-changed=src");
	println!("cargo:rerun-if-changed=src/usage.txt");
	println!("cargo:rerun-if-changed=../fastgmad-lib/src");
	println!("cargo:rerun-if-changed=../fastgmad-lib/Cargo.toml");
	println!("cargo:rerun-if-changed=../Cargo.toml");
	println!("cargo:rerun-if-changed=../Cargo.lock");
	if Path::new("../README.md").exists() {
		println!("cargo:rerun-if-changed=../README.md");
	}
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
}

use clap::Parser;

#[derive(Parser)]
#[command(name = "flamegraph_run", about = "Profiles a command with the flamegraph library API")]
struct Cli {
	#[command(flatten)]
	options: flamegraph::Options,
	#[arg(last = true, required = true, value_name = "COMMAND")]
	command: Vec<String>,
}

fn main() {
	let cli = Cli::parse();
	if let Err(err) = cli.options.check() {
		eprintln!("{err:?}");
		std::process::exit(1);
	}
	let result = flamegraph::generate_flamegraph_for_workload(flamegraph::Workload::Command(cli.command), cli.options);
	if let Err(err) = result {
		eprintln!("{err:?}");
		std::process::exit(1);
	}
}

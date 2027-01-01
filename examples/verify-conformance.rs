use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use webflare_studio::renderer::verify_conformance_dir;

/// Verify a complete Studio conformance export and print its canonical digest.
#[derive(Parser)]
struct Args {
    dir: PathBuf,
    expected_digest: Option<String>,
}

fn main() -> ExitCode {
    let args = Args::parse();
    match verify_conformance_dir(&args.dir, args.expected_digest.as_deref()) {
        Ok(digest) => {
            println!("{digest}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

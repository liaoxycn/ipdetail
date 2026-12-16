mod cli;
mod data;
mod journal;
mod server;

use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let program = args
        .first()
        .and_then(|value| Path::new(value).file_name())
        .and_then(|value| value.to_str())
        .unwrap_or("ipdetail")
        .to_string();
    let result = if program == "fwlog" {
        cli::run_fwlog(args.get(1..).unwrap_or(&[]))
    } else if program == "ipdetail-dashboard" {
        cli::run_dashboard_service(args.get(1..).unwrap_or(&[]))
    } else if args.get(1).map(String::as_str) == Some("serve") {
        cli::run_dashboard_service(args.get(2..).unwrap_or(&[]))
    } else if args.get(1).map(String::as_str) == Some("validate-data") {
        cli::run_validate_data(args.get(2..).unwrap_or(&[]))
    } else {
        cli::run_ipdetail(args.get(1..).unwrap_or(&[]))
    };
    if let Err(error) = result {
        eprintln!("{program}: {error}");
        std::process::exit(1);
    }
}

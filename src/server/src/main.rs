mod app;
mod cli;
#[cfg(target_os = "linux")]
mod cli_updates;
mod composition;
#[cfg(test)]
mod core_tests;
mod logging;
#[cfg(test)]
mod realtime_tests;
mod restart;
mod router;
mod startup;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    cli::run()
}

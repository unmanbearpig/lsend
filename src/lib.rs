pub mod cli;
mod commands;
pub mod error;
mod identity;
pub mod output;
mod peer;
mod target;
mod util;

use cli::{Cli, Command};
use error::Result;
use output::Emitter;

pub async fn run(cli: Cli, output: Emitter) -> Result<()> {
    let context = cli.context()?;
    match cli.command {
        Command::Discover(args) => commands::discover::run(context, args, output).await,
        Command::Send(args) => commands::send::run_files(context, args, output).await,
        Command::Text(args) => commands::send::run_text(context, args, output).await,
        Command::Receive(args) => commands::receive::run(context, args, output).await,
    }
}

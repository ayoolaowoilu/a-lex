use anyhow::{Context, anyhow};
use clap::{CommandFactory, Parser, Subcommand, error::ErrorKind};
use reqwest::Client;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env,
    io::IsTerminal,
    path::{Path as FsPath, PathBuf},
};

mod cli;
mod cli_config;
mod cli_remote;
mod local_build;
mod local_web;
mod offline_utils;
mod project_generation;
mod terminal;
mod toolchain;

use cli::*;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let arguments = env::args().skip(1).collect::<Vec<_>>();
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) if error.kind() == ErrorKind::DisplayHelp => {
            if is_root_help_invocation(&arguments) {
                print_cli_banner();
            }
            error.print()?;
            return Ok(());
        }
        Err(error) => error.exit(),
    };
    if cli.web {
        if cli.command.is_some() {
            anyhow::bail!("`--web` cannot be combined with a CLI command");
        }
        return local_web::open_web().await;
    }
    let Some(command) = cli.command else {
        print_cli_banner();
        Cli::command().print_help()?;
        println!();
        return Ok(());
    };
    cli_remote::execute(command).await
}

fn is_root_help_invocation(arguments: &[String]) -> bool {
    matches!(arguments, [argument] if argument == "--help" || argument == "-h")
}

#[cfg(test)]
mod tests {
    use super::is_root_help_invocation;

    #[test]
    fn only_root_help_requests_show_the_logo() {
        assert!(is_root_help_invocation(&["--help".into()]));
        assert!(is_root_help_invocation(&["-h".into()]));
        assert!(!is_root_help_invocation(&[]));
        assert!(!is_root_help_invocation(&["build".into(), "--help".into()]));
        assert!(!is_root_help_invocation(&["--web".into(), "--help".into()]));
    }
}

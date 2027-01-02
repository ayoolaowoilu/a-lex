use anyhow::{Context, anyhow};
use clap::{CommandFactory, Parser, Subcommand, ValueEnum, error::ErrorKind};
use reqwest::Client;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env,
    io::IsTerminal,
    path::{Path as FsPath, PathBuf},
};

mod android_emulator;
mod cli;
mod cli_config;
mod cli_remote;
mod cli_update;
mod local_build;
mod local_ios;
mod local_web;
mod offline_utils;
mod project_generation;
mod terminal;
mod toolchain;

use cli::*;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let arguments = env::args().skip(1).collect::<Vec<_>>();
    if cli_update::is_update_agent(&arguments) {
        cli_update::run_background_agent().await;
        return Ok(());
    }
    cli_update::start_background_check();
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            ) =>
        {
            if is_root_banner_invocation(&arguments) {
                print_cli_banner();
            }
            error.print()?;
            return Ok(());
        }
        Err(error) => error.exit(),
    };
    let action = if cli.web {
        "web"
    } else {
        cli.command
            .as_ref()
            .map(CommandLine::name)
            .unwrap_or("help")
    };
    terminal::begin_session(action);
    let result = if cli.web {
        if cli.command.is_some() {
            Err(anyhow!("`--web` cannot be combined with a CLI command"))
        } else {
            print_cli_banner();
            local_web::open_web().await
        }
    } else if let Some(command) = cli.command {
        cli_remote::execute(command).await
    } else {
        print_cli_banner();
        Cli::command().print_help()?;
        println!();
        Ok(())
    };
    match &result {
        Ok(()) => terminal::record_event(&format!("Command completed: alex {action}")),
        Err(error) => terminal::record_event(&format!("Command failed: alex {action}: {error:#}")),
    }
    result
}

fn is_root_banner_invocation(arguments: &[String]) -> bool {
    matches!(
        arguments,
        [argument]
            if matches!(argument.as_str(), "--help" | "-h" | "--version" | "-V")
    )
}

#[cfg(test)]
mod tests {
    use super::is_root_banner_invocation;

    #[test]
    fn only_root_help_requests_show_the_logo() {
        assert!(is_root_banner_invocation(&["--help".into()]));
        assert!(is_root_banner_invocation(&["-h".into()]));
        assert!(is_root_banner_invocation(&["--version".into()]));
        assert!(is_root_banner_invocation(&["-V".into()]));
        assert!(!is_root_banner_invocation(&[]));
        assert!(!is_root_banner_invocation(&[
            "build".into(),
            "--help".into()
        ]));
        assert!(!is_root_banner_invocation(&[
            "--web".into(),
            "--help".into()
        ]));
    }
}

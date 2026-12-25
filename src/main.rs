use anyhow::{Context, anyhow};
use clap::{CommandFactory, Parser, Subcommand};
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
    let cli = Cli::parse();
    if cli.web {
        if cli.command.is_some() {
            anyhow::bail!("`--web` cannot be combined with a CLI command");
        }
        return local_web::open_web().await;
    }
    let Some(command) = cli.command else {
        Cli::command().print_help()?;
        println!();
        return Ok(());
    };
    print_cli_banner();
    cli_remote::execute(command).await
}

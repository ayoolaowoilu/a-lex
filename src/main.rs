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
mod cli_remote;
mod local_build;
mod offline_utils;
mod project_generation;
mod toolchain;

use cli::*;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    let cli = Cli::parse();
    let Some(command) = cli.command else {
        Cli::command().print_help()?;
        println!();
        return Ok(());
    };
    print_cli_banner();
    cli_remote::execute(command).await
}

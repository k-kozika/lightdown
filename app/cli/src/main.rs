use std::{
    io::{self, Write},
    path::PathBuf,
};

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use iroh::EndpointId;
use iroh_blobs::Hash;
use lightdown_app::{Identity, Node};

#[derive(Parser)]
#[command(
    name = "lightdown",
    version,
    about = "Share and download files over iroh"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Share a directory recursively until Ctrl+C. Anyone with the ID can download.
    Share {
        /// Watch regular files, skipping hidden entries and symbolic links.
        dir: PathBuf,
    },
    /// Print the saved publisher ID without creating one.
    Id,
    /// List a publisher's hashes and file names.
    List { peer: EndpointId },
    /// Download one file by hash and verify its contents.
    Get {
        peer: EndpointId,
        hash: Hash,
        /// Save to a new file. Existing files are never overwritten.
        #[arg(short, long, value_name = "FILE")]
        output: PathBuf,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Id => println!("{}", Identity::local()?.id()?),
        Command::Share { dir } => {
            ensure!(dir.is_dir(), "{} is not a directory", dir.display());
            let node = Node::persistent().await?;
            let sharing = tokio::select! {
                result = node.share_dir(&dir) => result.with_context(|| format!("sharing {}", dir.display()))?,
                stop = tokio::signal::ctrl_c() => return Ok(stop?),
            };
            println!("{}", sharing.id());
            eprintln!(
                "Sharing {} with anyone who has this ID. Press Ctrl+C to stop.",
                dir.display()
            );
            sharing.run(tokio::signal::ctrl_c()).await?;
        }
        Command::List { peer } => {
            let node = Node::ephemeral().await?;
            let files = node.list(peer).await;
            node.close().await;
            let mut stdout = io::stdout().lock();
            for file in files? {
                writeln!(stdout, "{}\t{}", file.hash, file.name.escape_debug())?;
            }
        }
        Command::Get { peer, hash, output } => {
            let node = Node::ephemeral().await?;
            let result = tokio::select! {
                result = node.get(peer, hash, &output) => result,
                stop = tokio::signal::ctrl_c() => {
                    stop?;
                    anyhow::bail!("download interrupted");
                }
            };
            node.close().await;
            result?;
        }
    }
    Ok(())
}

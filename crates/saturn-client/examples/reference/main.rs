//! Minimal standalone client for a paired daemon, optionally via a Hub.
mod commands;

use anyhow::Result;
use saturn_client::Pairing;
use std::{env, io};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let endpoint = env::var("SATURN_URL").unwrap_or_else(|_| "ws://127.0.0.1:7317".into());
    let pairing = Pairing::new(&endpoint, &env::var("SATURN_TOKEN")?, None)?;
    let client = pairing.workspace("terminal", true)?;
    client.connect().await?;
    let machine = match env::var("SATURN_HUB_ENV") {
        Ok(name) => client.via(&name),
        Err(env::VarError::NotPresent) => client.direct(),
        Err(error) => return Err(error.into()),
    };
    client.wait_ready(&machine).await?;
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let result = commands::run(&client, &machine, &args, &mut io::stdout()).await;
    client.close();
    result
}

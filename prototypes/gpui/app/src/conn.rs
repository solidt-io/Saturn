use std::{env, thread};

use anyhow::{Context as _, Result};
use async_channel::{Receiver, Sender, unbounded};
use saturn_base::{
    config::{load_config, resolve_machines},
    paths,
    protocol::MachineInfo,
    token::read_token,
};
use saturn_cli::client::{ClientState, SaturnClient};
use saturn_sdk::{
    gpui::{App, Entity, SharedString, prelude::*},
    store::{Change, EVENTS, Link, Machine, Request, Store},
};

/// A store fed by the saturnd on this machine, or the one `SATURN_URL` names, and by every machine in config.toml.
pub fn store(cx: &mut App) -> Result<Entity<Store>> {
    let p = paths::paths();
    let cfg = load_config(&p.config)?;
    let (url, token) = match env::var("SATURN_URL") {
        Ok(url) => (url, env::var("SATURN_TOKEN").ok()),
        Err(_) => (format!("ws://127.0.0.1:{}", cfg.port), read_token(&p)),
    };
    let mut infos = vec![MachineInfo {
        name: String::new(),
        url: url.clone(),
        token,
        icon: None,
        error: None,
    }];
    infos.extend(resolve_machines(&cfg.machines).into_iter().filter(|m| m.url != url));

    let (tx, rx) = unbounded();
    let mut machines = Vec::new();
    let mut links = Vec::new();
    for m in infos {
        let (requests, inbox) = unbounded();
        let name = if m.name.is_empty() { "saturnd" } else { &m.name };
        machines.push(Machine::new(m.name.clone(), name.to_owned(), requests));
        links.push((m, inbox));
    }
    thread::Builder::new().name("saturnd".into()).spawn(move || run(links, tx))?;
    Ok(feed(cx.new(|_| Store::new(machines)), rx, cx))
}

/// Applies what has arrived in one go, so a burst of streamed text is drawn once.
pub fn feed(store: Entity<Store>, rx: Receiver<Change>, cx: &mut App) -> Entity<Store> {
    let weak = store.downgrade();
    cx.spawn(async move |cx| {
        while let Ok(first) = rx.recv().await {
            let applied = weak.update(cx, |s, cx| {
                first(s, cx);
                while let Ok(next) = rx.try_recv() {
                    next(s, cx);
                }
            });
            if applied.is_err() {
                break;
            }
        }
    })
    .detach();
    store
}

fn run(links: Vec<(MachineInfo, Receiver<Request>)>, tx: Sender<Change>) {
    let started = tokio::runtime::Builder::new_current_thread().enable_all().build();
    let rt = match started.context("could not start the connection thread") {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("{e:#}");
            return;
        }
    };
    rt.block_on(async {
        let mut tasks = tokio::task::JoinSet::new();
        for (m, inbox) in links {
            tasks.spawn(serve(m, inbox, tx.clone()));
        }
        tasks.join_all().await;
    });
}

async fn serve(m: MachineInfo, inbox: Receiver<Request>, tx: Sender<Change>) {
    let key: SharedString = m.name.clone().into();
    let link = {
        let (key, tx) = (key.clone(), tx.clone());
        move |link: Link, problem: Option<String>| {
            let key = key.clone();
            let _ = tx.try_send(Box::new(move |s, cx| s.link(&key, link, problem, cx)));
        }
    };
    let Some(token) = m.token else {
        link(Link::Closed, Some(m.error.unwrap_or_else(|| "It has no token.".into())));
        return;
    };
    let client = match SaturnClient::new(&m.url, Some(&token), true) {
        Ok(c) => c,
        Err(e) => {
            link(Link::Closed, Some(format!("{}: {e}", m.url)));
            return;
        }
    };
    let why = format!("No answer from {}, or it does not accept the token.", m.url);
    let _ = client.on_state(move |s| match s {
        ClientState::Connecting => link(Link::Connecting, None),
        ClientState::Open => link(Link::Open, None),
        ClientState::Closed => link(Link::Closed, Some(why.clone())),
    });
    for name in EVENTS {
        let (key, tx) = (key.clone(), tx.clone());
        let _ = client.on(name, move |data| {
            if let Some(change) = Store::event(&key, name, data) {
                let _ = tx.try_send(change);
            }
        });
    }
    // The client tries again by itself, and on_state has told the store.
    let _ = client.connect().await;
    while let Ok(r) = inbox.recv().await {
        let (tx, answer) = (tx.clone(), r.answer);
        client.call_then(&r.method, r.params, move |result| {
            let _ = tx.try_send(answer(result));
        });
    }
    client.close();
}

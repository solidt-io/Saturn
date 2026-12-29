use super::*;
use crate::state::sequence;

fn size(cols: u16, rows: u16) -> ClientResult<()> {
    if cols == 0 || rows == 0 {
        return Err(ClientError::Invalid("terminal dimensions"));
    }
    Ok(())
}

fn attached(route: &Route, id: &str) -> ClientResult<()> {
    route.require("pty")?;
    if !route
        .view
        .terminals
        .get(id)
        .is_some_and(|t| t.attached && !t.exited)
    {
        return Err(ClientError::Stale);
    }
    Ok(())
}

struct Attaching<'a> {
    client: &'a Workspace,
    stamp: &'a Stamp,
    id: &'a str,
    ticket: u64,
}

impl Drop for Attaching<'_> {
    fn drop(&mut self) {
        if let Ok(route) = self.client.0.lock().route(self.stamp)
            && route
                .attaching
                .get(self.id)
                .is_some_and(|(ticket, _)| *ticket == self.ticket)
        {
            route.attaching.remove(self.id);
        }
    }
}

impl Workspace {
    pub fn terminal(&self, target: &Target) -> Option<Terminal> {
        self.0
            .lock()
            .routes
            .get(&target.machine)?
            .view
            .terminals
            .get(&target.session)
            .cloned()
    }

    pub async fn attach(&self, target: &Target, cols: u16, rows: u16) -> ClientResult<Terminal> {
        size(cols, rows)?;
        if let Some(terminal) = self.terminal(target)
            && terminal.attached
        {
            if terminal.cols != cols || terminal.rows != rows {
                self.resize(target, cols, rows).await?;
            }
            return self.terminal(target).ok_or(ClientError::Stale);
        }
        let stamp = self.0.lock().stamp(&target.machine)?;
        self.attach_to(&stamp, &target.session, cols, rows, false)
            .await
    }

    pub(super) async fn attach_to(
        &self,
        stamp: &Stamp,
        id: &str,
        cols: u16,
        rows: u16,
        resume: bool,
    ) -> ClientResult<Terminal> {
        let ticket = sequence();
        let _pending = Attaching {
            client: self,
            stamp,
            id,
            ticket,
        };
        let session = id.to_string();
        let result = self
            .exchange(
                stamp,
                "pty.attach",
                json!({"id":id,"cols":cols,"rows":rows}),
                false,
                |route| {
                    route.require("pty")?;
                    let session = route.session(id)?;
                    if session.view != "terminal" {
                        return Err(ClientError::Unsupported("session is in chat view"));
                    }
                    let exited = session.status == "exited";
                    if route.attaching.contains_key(id)
                        || route.view.terminals.get(id).is_some_and(|t| t.attached)
                    {
                        return Err(ClientError::Busy);
                    }
                    if resume && !route.view.terminals.contains_key(id) {
                        return Err(ClientError::Stale);
                    }
                    if route.view.terminals.len() >= 64 && !route.view.terminals.contains_key(id) {
                        return Err(ClientError::Busy);
                    }
                    let term = route.view.terminals.entry(id.to_owned()).or_default();
                    term.cols = cols;
                    term.rows = rows;
                    term.exited = exited;
                    route
                        .attaching
                        .insert(id.into(), (ticket, Terminal::default()));
                    Ok(())
                },
                move |memory, stamp, value| {
                    let route = memory.route(stamp)?;
                    let scrollback = value["scrollback"]
                        .as_str()
                        .ok_or(ClientError::Invalid("pty.attach scrollback"))?;
                    if !route
                        .attaching
                        .get(&session)
                        .is_some_and(|(v, _)| *v == ticket)
                    {
                        return Err(ClientError::Stale);
                    }
                    let (_, early) = route.attaching.remove(&session).ok_or(ClientError::Stale)?;
                    let term = route
                        .view
                        .terminals
                        .get_mut(&session)
                        .ok_or(ClientError::Stale)?;
                    term.scrollback.clear();
                    term.truncated = early.truncated;
                    term.append(scrollback);
                    term.append(&early.scrollback);
                    term.attached = !term.exited;
                    Ok(term.clone())
                },
            )
            .await;
        if matches!(result, Err(ClientError::Rejected(_)))
            && !resume
            && let Ok(route) = self.0.lock().route(stamp)
            && route.attaching.get(id).is_some_and(|(v, _)| *v == ticket)
        {
            route.view.terminals.remove(id);
        }
        result
    }

    /// Enqueue keystrokes exactly once on an attached connection. Never send
    /// keystrokes from a disconnected view to a replacement connection.
    pub async fn input(&self, target: &Target, data: &str) -> ClientResult<()> {
        let stamp = self.0.lock().stamp(&target.machine)?;
        self.write(
            &stamp,
            "pty.input",
            json!({"id":target.session,"data":data}),
            |route| attached(route, &target.session),
        )
        .await?;
        Ok(())
    }

    pub async fn resize(&self, target: &Target, cols: u16, rows: u16) -> ClientResult<()> {
        size(cols, rows)?;
        let stamp = self.0.lock().stamp(&target.machine)?;
        let id = target.session.clone();
        self.exchange(
            &stamp,
            "pty.resize",
            json!({"id":id,"cols":cols,"rows":rows}),
            true,
            |route| attached(route, &target.session),
            move |memory, stamp, _| {
                let route = memory.route(stamp)?;
                let terminal = route
                    .view
                    .terminals
                    .get_mut(&id)
                    .ok_or(ClientError::Stale)?;
                terminal.cols = cols;
                terminal.rows = rows;
                Ok(())
            },
        )
        .await
    }

    /// Release only this socket's subscription. Disconnect already has the
    /// same effect on the server. Nothing here stops the underlying process.
    pub async fn detach(&self, target: &Target) -> ClientResult<()> {
        let stamp = {
            let mut memory = self.0.lock();
            let route = memory
                .routes
                .get_mut(&target.machine)
                .ok_or(ClientError::Offline)?;
            route.attaching.remove(&target.session);
            if route.view.terminals.remove(&target.session).is_none() {
                return Ok(());
            }
            memory.stamp(&target.machine).ok()
        };
        self.0.notify();
        if let Some(stamp) = stamp {
            self.write(
                &stamp,
                "pty.detach",
                json!({"id":target.session}),
                |route| {
                    if route.view.terminals.contains_key(&target.session) {
                        return Err(ClientError::Stale);
                    }
                    Ok(())
                },
            )
            .await?;
        }
        Ok(())
    }
}

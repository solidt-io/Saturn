use super::*;
use crate::view::files;

/// One request owns one queue head, even across a reconnect or a reused
/// session id. A late chunk cannot commit the next message in the queue.
#[derive(Default)]
struct Ticket {
    token: OnceLock<String>,
    cancelled: AtomicBool,
}

impl Ticket {
    fn cancel(&self, s: &mut State, machine: &str) {
        if let Some(token) = self.token.get()
            && !self.cancelled.swap(true, Ordering::AcqRel)
        {
            s.request(
                machine,
                "upload.cancel",
                json!({"upload":token}),
                |_, _, _| {},
            );
        }
    }
}

struct Prepared {
    specs: Vec<Value>,
    files: Vec<(std::fs::File, u64)>,
    images: Vec<Value>,
    total: u64,
}

impl Prepared {
    fn read(items: &[Attachment], sample: bool) -> Result<Self, String> {
        let mut batch = Self {
            specs: vec![],
            files: vec![],
            images: vec![],
            total: 0,
        };
        let mut payload = 0;
        for item in items {
            let name = item.name();
            let upload = match item {
                Attachment::Png { bytes, .. } => codec::upload(bytes),
                Attachment::File(_) if sample => {
                    return Err("File uploads need a connected Saturn daemon.".into());
                }
                _ if item.is_image() => {
                    codec::read(item.path().unwrap()).and_then(|bytes| codec::upload(&bytes))
                }
                Attachment::File(_) | Attachment::Saved {..} => {
                    let (file, size) = codec::open(item.path().unwrap()).map_err(|e| format!("{name} · {e}"))?;
                    if size > (1 << 30) - batch.total {
                        return Err("Attach at most 1 GiB of files at a time.".into());
                    }
                    batch.total += size;
                    batch.specs.push(json!({"name":name,"size":size}));
                    batch.files.push((file, size));
                    continue;
                }
            }
            .map_err(|e| format!("{name} · {e}"))?;
            // saturn-client has a 16 MiB JSON frame limit. Leave room for
            // the prompt and metadata, never silently drop one of the files.
            payload += upload.data.len();
            if payload > 15 << 20 {
                return Err(
                    "These images exceed Saturn's message size limit. Send fewer at once.".into(),
                );
            }
            batch
                .images
                .push(json!({"mediaType":upload.media_type,"data":upload.data}));
        }
        Ok(batch)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Preparing,
    Staging,
    Delivering,
}

pub(crate) struct Transfer {
    ticket: Arc<Ticket>,
    target: Target,
    task: Option<Job<Prepared>>,
    stage: Stage,
    total: u64,
    sent: u64,
    request: Option<Request>,
}

impl Transfer {
    pub(crate) fn progress(&self) -> Option<String> {
        match self.stage {
            Stage::Preparing => Some("Preparing images…".into()),
            Stage::Staging => Some(format!(
                "Uploading {}%",
                self.sent * 100 / self.total.max(1)
            )),
            Stage::Delivering => None,
        }
    }
}

type Done = Box<dyn FnOnce(&mut State, crate::client::Reply, &mut Tx)>;

struct Request {
    machine: String,
    method: &'static str,
    params: Value,
    done: Option<Done>,
}

#[derive(Clone)]
enum Target {
    Queue { id: String, created: i64 },
    Dialog,
}

impl Target {
    fn slot<'a>(&self, s: &'a mut State) -> Option<&'a mut Option<Transfer>> {
        match self {
            Self::Dialog => Some(&mut files::draft_mut(s)?.transfer),
            Self::Queue { id, .. } => Some(&mut s.chat.threads.get_mut(id)?.transfer),
        }
    }

    fn eligible(&self, s: &State, machine: &str) -> bool {
        match self {
            Self::Dialog => files::valid(s, machine),
            Self::Queue { id, created } => {
                s.machine(id) == machine
                    && s.sessions.iter().any(|row| {
                        row.id == *id
                            && row.view == SessionView::Chat
                            && !row.archived
                            && row.created_at == *created
                    })
                    && s.chat.threads.get(id).is_some_and(|t| {
                        t.sending && !t.paused && !t.queue.is_empty() && t.machine == machine
                    })
            }
        }
    }

    fn stop(&self, s: &mut State, message: String, paused: bool) {
        match self {
            Self::Dialog => files::error(s, message),
            Self::Queue { id, .. } => {
                if let Some(thread) = s.chat.threads.get_mut(id) {
                    thread.sending = false;
                    thread.paused |= paused;
                    thread.held = !paused;
                    thread.warning = Some(message);
                }
            }
        }
    }

    fn cancel(&self, s: &mut State) {
        let Some(slot) = self.slot(s) else { return };
        if slot.as_ref().is_none_or(|t| t.stage == Stage::Delivering) {
            return;
        }
        let Some(transfer) = slot.take() else { return };
        if let Some(request) = transfer.request {
            transfer.ticket.cancel(s, &request.machine);
        }
        self.stop(
            s,
            "Upload canceled. Your draft is ready to edit or retry.".into(),
            true,
        );
    }
}

pub(in crate::chat) fn cancel(s: &mut State) {
    if let Some(target) = current(s)
        .and_then(|t| t.transfer.as_ref())
        .map(|upload| upload.target.clone())
    {
        target.cancel(s);
    }
}

pub(crate) fn cancel_compose(s: &mut State) {
    Target::Dialog.cancel(s);
}

/// The window owns the queue. Worker results are collected here before
/// releasing any file bytes or prompt to the original destination.
pub(in crate::chat) fn tick(s: &mut State) -> bool {
    let mut done = Vec::new();
    if let Some(result) = files::draft(s)
        .and_then(|d| d.transfer.as_ref())
        .and_then(|t| t.task.as_ref())
        .and_then(Job::take)
    {
        done.push((Target::Dialog, Some(result)));
    }
    for thread in s.chat.threads.values() {
        let Some(transfer) = &thread.transfer else {
            continue;
        };
        if transfer.stage == Stage::Delivering {
            continue;
        }
        let data = transfer.task.as_ref().and_then(Job::take);
        if thread.paused || data.is_some() {
            done.push((
                transfer.target.clone(),
                if thread.paused { None } else { data },
            ));
        }
    }
    let dirty = !done.is_empty();
    for (target, result) in done {
        match result {
            Some(data) => prepared(s, target, data),
            None => target.cancel(s),
        }
    }
    dirty
}

pub(in crate::chat) fn submit(s: &mut State, id: &str) {
    let Some(row) = s
        .sessions
        .iter()
        .find(|row| row.id == id && !row.archived && row.view == SessionView::Chat)
    else {
        return;
    };
    let target = Target::Queue {
        id: id.into(),
        created: row.created_at,
    };
    let machine = s.machine(id).to_owned();
    let accepts_images = s.active.as_deref() != Some(id) || models::supports_images(s);
    let Some(thread) = s.chat.threads.get_mut(id) else {
        return;
    };
    if thread.machine != machine || !thread.ready || thread.sending || thread.held || thread.paused
    {
        return;
    }
    let Some(message) = thread.queue.front() else {
        return;
    };
    let mut params=json!({"id":id,"text":message.text});
    if let Some(expected)=&message.expected {
        if let Err(e)=expected.check(row) {
            target.stop(s,e.to_string(),false);
            return;
        }
        if s.chat.checked_targets.contains(&machine) {
            params["expectedTarget"]=json!(expected);
        }
    }
    let request = Request {
        machine,
        method: if message.plan {
            "chat.plan"
        } else {
            "chat.send"
        },
        params,
        done: None,
    };
    thread.sending = true;
    thread.turn_finished = false;
    thread.warning = None;
    let items = message.attachments.clone();
    if !accepts_images && items.iter().any(Attachment::is_image) {
        target.stop(s, "Choose a model with image support first.".into(), false);
        return;
    }
    start(s, target, request, items);
}

pub(crate) fn compose(
    s: &mut State,
    machine: &str,
    method: &'static str,
    params: Value,
    done: impl FnOnce(&mut State, crate::client::Reply, &mut Tx) + 'static,
) {
    let items = files::draft(s).map(|d| d.items.clone()).unwrap_or_default();
    if items.is_empty() {
        s.request(machine, method, params, done);
        return;
    }
    let request = Request {
        machine: machine.into(),
        method,
        params,
        done: Some(Box::new(done)),
    };
    start(s, Target::Dialog, request, items);
}

fn start(s: &mut State, target: Target, request: Request, items: Vec<Attachment>) {
    let sample = s.sample;
    let wake = s.chat.pictures.wake.clone();
    let Some(slot) = target.slot(s) else { return };
    let transfer = slot.insert(Transfer {
        ticket: Arc::default(),
        target: target.clone(),
        task: None,
        stage: Stage::Preparing,
        total: 0,
        sent: 0,
        request: Some(request),
    });
    let result = if !sample && items.iter().any(Attachment::is_image) {
        match Job::spawn(wake, move || Prepared::read(&items, false)) {
            Ok(task) => {
                transfer.task = Some(task);
                return;
            }
            Err(error) => Err(error),
        }
    } else {
        Prepared::read(&items, sample)
    };
    prepared(s, target, result);
}

struct Sender {
    target: Target,
    machine: String,
    ticket: Arc<Ticket>,
    images: Vec<Value>,
    files: Vec<(std::fs::File, u64)>,
    index: usize,
    offset: u64,
    sent: u64,
}

fn prepared(s: &mut State, target: Target, result: Result<Prepared, String>) {
    let Some(transfer) = target.slot(s).and_then(Option::as_mut) else {
        return;
    };
    transfer.task = None;
    let Some(request) = &transfer.request else {
        return;
    };
    let mut send = Sender {
        target,
        machine: request.machine.clone(),
        ticket: transfer.ticket.clone(),
        images: vec![],
        files: vec![],
        index: 0,
        offset: 0,
        sent: 0,
    };
    let data = match result {
        Ok(data) => data,
        Err(error) => return send.fail(s, error),
    };
    transfer.total = data.total;
    transfer.stage = Stage::Staging;
    send.files = data.files;
    send.images = data.images;
    if !send.active(s) {
        return;
    }
    if data.specs.is_empty() {
        send.next(s);
    } else {
        s.request(
            &send.machine.clone(),
            "upload.begin",
            json!({"files":data.specs}),
            move |s, result, _| match result {
                Ok(Value::String(token)) if !token.is_empty() => {
                    let _ = send.ticket.token.set(token);
                    send.next(s);
                }
                Ok(_) => send.fail(s, "The daemon returned an invalid upload token.".into()),
                Err(error) => send.fail(s, error),
            },
        );
    }
}

impl Sender {
    fn owns(&self, s: &mut State) -> bool {
        self.target
            .slot(s)
            .and_then(|slot| slot.as_ref())
            .is_some_and(|t| Arc::ptr_eq(&self.ticket, &t.ticket))
    }

    fn active(&self, s: &mut State) -> bool {
        let own = self.owns(s);
        let valid = own && self.target.eligible(s, &self.machine);
        if !valid {
            if own {
                self.target.cancel(s);
            }
            self.ticket.cancel(s, &self.machine);
        }
        valid
    }

    fn next(mut self, s: &mut State) {
        if !self.active(s) {
            return;
        }
        if let Some(transfer) = self.target.slot(s).and_then(Option::as_mut) {
            transfer.sent = self.sent;
        }
        while let Some((file, expected)) = self.files.get_mut(self.index) {
            let mut buf = vec![0; 2 * 1024 * 1024];
            let size = match file.read(&mut buf) {
                Ok(0) if self.offset == *expected => {
                    self.index += 1;
                    self.offset = 0;
                    continue;
                }
                Ok(size) if size > 0 && self.offset + size as u64 <= *expected => size,
                Ok(_) => {
                    return self.fail(
                        s,
                        "A file changed size during upload. Check the file before retrying.".into(),
                    );
                }
                Err(error) => return self.fail(s, error.to_string()),
            };
            let chunk = json!({"upload":self.ticket.token.get(),"index":self.index,"offset":self.offset,"data":encode_b64(&buf[..size])});
            self.offset += size as u64;
            self.sent += size as u64;
            s.request(
                &self.machine.clone(),
                "upload.chunk",
                chunk,
                move |s, result, _| match result {
                    Ok(_) => self.next(s),
                    Err(error) => self.fail(s, error),
                },
            );
            return;
        }
        if !self.images.is_empty()
            && matches!(&self.target,Target::Queue{id,..} if s.active.as_ref()==Some(id))
            && !models::supports_images(s)
        {
            return self.fail(s, "Choose a model with image support first.".into());
        }
        let Some(transfer) = self.target.slot(s).and_then(Option::as_mut) else {
            return;
        };
        let Some(mut req) = transfer.request.take() else {
            return;
        };
        transfer.stage = Stage::Delivering;
        if !self.images.is_empty() {
            req.params["images"] = Value::Array(std::mem::take(&mut self.images));
        }
        if let Some(token) = self.ticket.token.get() {
            req.params["upload"] = Value::String(token.clone());
        }
        s.request(
            &self.machine.clone(),
            req.method,
            req.params,
            move |s, result, tx| {
                if !self.owns(s) {
                    return;
                }
                if let Some(done) = req.done {
                    if result.is_err() {
                        self.ticket.cancel(s, &self.machine);
                    }
                    self.target.slot(s).unwrap().take();
                    done(s, result, tx);
                    return;
                }
                match result {
                    Ok(_) => self.finish(s, tx),
                    Err(error) => self.fail(s, error),
                }
            },
        );
    }

    fn fail(self, s: &mut State, message: String) {
        self.ticket.cancel(s, &self.machine);
        if self.owns(s) {
            let sent = self
                .target
                .slot(s)
                .and_then(Option::take)
                .is_some_and(|t| t.stage == Stage::Delivering);
            let info = if sent {
                "Delivery was not confirmed. Check the conversation before retrying."
            } else {
                "Upload stopped. The draft is still available."
            };
            self.target.stop(s, format!("{info} {message}"), false);
        }
    }

    fn finish(self, s: &mut State, tx: &mut Tx) {
        let Target::Queue { id, .. } = self.target else {
            return;
        };
        if let Some(thread) = s.chat.threads.get_mut(&id) {
            thread.sending = false;
            thread.transfer = None;
            thread.queue.pop_front();
            if thread.queue.is_empty() {
                thread.paused = false;
            }
            if s.active.as_ref() == Some(&id) {
                scroll_to_end(tx);
            }
            if thread.turn_finished || s.sample {
                flush(s, &id);
            }
        }
    }
}

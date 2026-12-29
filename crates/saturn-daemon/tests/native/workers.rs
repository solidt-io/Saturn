use super::*;
use futures_util::future::try_join_all;

fn target(worker: &Daemon, limit: usize, followups: bool) -> Value {
    json!({"machine":worker.home.name,"projectId":worker.project,"agent":"fake","model":"m","limit":limit,"followups":followups})
}

impl Daemon {
    async fn configure(&self, parent: &Value, targets: &[Value]) -> Result<()> {
        self.call(
            "workers.configure",
            json!({"parent":parent,"targets":targets}),
        )
        .await?;
        Ok(())
    }

    async fn result(&self, parent: &Value, job: &Value) -> Result<Value> {
        Ok(self
            .call(
                "workers.result",
                json!({"parent":parent,"job":job["job"],"wait":8}),
            )
            .await?["task"]
            .clone())
    }
}

#[tokio::test]
async fn worker_concurrency_respects_capacity_followup_grants_and_revocation_while_waiting()
-> Result<()> {
    let host = Daemon::new("host").await?;
    let one = Daemon::new("one").await?;
    let two = Daemon::new("two").await?;
    host.hub(true).await?;
    host.link(&one).await?;
    host.link(&two).await?;
    let parent = host.chat("lead").await?;
    host.answer(&parent, "echo: lead").await?;
    let scope = json!({"parent":parent});
    let brief = json!({"parent":parent,"prompt":"review this"});
    host.denied("workers.start", brief.clone(), "No workers")
        .await?;
    let first = target(&one, 1, false);
    let second = target(&two, 1, false);
    host.configure(&parent, &[first.clone(), second.clone()])
        .await?;
    let delay = one.home.path().join("delay");
    fs::write(&delay, "")?;
    let (a, b) = tokio::try_join!(
        host.call("workers.start", brief.clone()),
        host.call("workers.start", brief.clone())
    )?;
    assert_ne!(a["machine"], b["machine"]);
    let (a, b) = if a["machine"] == "one" {
        (a, b)
    } else {
        (b, a)
    };
    assert_eq!(a["machine"], "one");
    assert_eq!(b["machine"], "two");
    assert_eq!(one.call("workers.capacity", json!({})).await?["active"], 1);
    let boot = host
        .call("workers.result", json!({"parent":parent,"job":a["job"]}))
        .await?;
    assert_eq!(boot["task"]["status"], "running");
    fs::remove_file(delay)?;
    for (job, worker) in [(&a, &one), (&b, &two)] {
        let session = worker.session(&job["session"]).await?;
        let path = Path::new(string(&session["cwd"]));
        assert_ne!(path, worker.home.repo);
        assert!(path.starts_with(worker.home.path().join("data/worktrees")));
        assert_eq!(session["access"], "ask");
        assert_eq!(
            host.result(&parent, job).await?["result"],
            "echo: review this"
        );
    }
    let reply = json!({"parent":parent,"job":a["job"],"prompt":"follow up"});
    host.denied("workers.send", reply.clone(), "disabled")
        .await?;
    let enabled = [target(&one, 1, true), target(&two, 1, true)];
    host.configure(&parent, &enabled).await?;
    host.denied(
        "workers.send",
        json!({"parent":parent,"job":a["session"],"prompt":"bad"}),
        "Unknown worker job",
    )
    .await?;
    assert_eq!(host.call("workers.send", reply.clone()).await?, true);
    assert_eq!(host.result(&parent, &a).await?["result"], "echo: follow up");
    assert_eq!(
        rows(&host.call("workers.jobs", scope.clone()).await?).len(),
        2
    );
    host.denied(
        "workers.configure",
        json!({"parent":parent,"targets":[target(&one,0,false)]}),
        "limit",
    )
    .await?;
    host.configure(&parent, &[first.clone(), second.clone()])
        .await?;
    let waiting = host
        .call(
            "workers.start",
            json!({"parent":parent,"machine":"one","prompt":"tool"}),
        )
        .await?;
    assert_eq!(waiting["machine"], "one");
    one.approval(&waiting["session"]).await?;
    host.configure(&parent, &enabled).await?;
    host.denied(
        "workers.send",
        json!({"parent":parent,"job":waiting["job"],"prompt":"more"}),
        "busy",
    )
    .await?;
    host.denied("workers.send", reply.clone(), "capacity")
        .await?;
    host.denied(
        "workers.start",
        json!({"parent":parent,"machine":"one","prompt":"review this"}),
        "capacity",
    )
    .await?;
    let other = host
        .call("workers.start", json!({"parent":parent,"prompt":"tool"}))
        .await?;
    assert_eq!(other["machine"], "two");
    two.approval(&other["session"]).await?;
    host.denied("workers.start", brief.clone(), "capacity")
        .await?;
    host.configure(&parent, &[first.clone(), target(&two, 2, false)])
        .await?;
    let spare = host.call("workers.start", brief.clone()).await?;
    assert_eq!(spare["machine"], "two");
    assert_eq!(
        host.result(&parent, &spare).await?["result"],
        "echo: review this"
    );
    let jobs = host.call("workers.jobs", scope.clone()).await?;
    assert_eq!(rows(&jobs).len(), 5);
    assert!(
        rows(&jobs)
            .contains(&json!({"job":spare["job"],"machine":"two","session":spare["session"]}))
    );

    // Each machine already has one approval outstanding. Concurrent launches
    // must use exactly three and seven free slots without overcommitting.
    host.configure(&parent, &[target(&one, 4, false), target(&two, 8, false)])
        .await?;
    let batch = try_join_all((0..10).map(|n| {
        host.call(
            "workers.start",
            json!({"parent":parent,"prompt":format!("tool batch {n}")}),
        )
    }))
    .await?;
    assert_eq!(batch.iter().filter(|j| j["machine"] == "one").count(), 3);
    assert_eq!(batch.iter().filter(|j| j["machine"] == "two").count(), 7);
    let ids = batch
        .iter()
        .map(|j| string(&j["session"]))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), 10);
    host.denied("workers.start", brief.clone(), "capacity")
        .await?;
    let blocked = host.call(
        "workers.start",
        json!({"parent":parent,"prompt":"review this","wait":8}),
    );
    let release = async {
        sleep(Duration::from_millis(200)).await;
        one.approve(&waiting["session"], "deny").await
    };
    let (resumed, ()) = tokio::try_join!(blocked, release)?;
    assert_eq!(resumed["machine"], "one");
    assert_eq!(
        host.result(&parent, &resumed).await?["result"],
        "echo: review this"
    );
    let stranger = host.chat("unrelated").await?;
    assert_eq!(
        host.call("workers.jobs", json!({"parent":stranger}))
            .await?,
        json!([])
    );
    for method in ["workers.result", "workers.send"] {
        assert!(
            host.call(
                method,
                json!({"parent":stranger,"job":a["job"],"prompt":"more"})
            )
            .await
            .is_err()
        );
    }
    let pending = host.denied(
        "workers.start",
        json!({"parent":parent,"machine":"two","prompt":"review this","wait":8}),
        "access changed",
    );
    let revoke = async {
        sleep(Duration::from_millis(200)).await;
        host.configure(&parent, &[]).await
    };
    tokio::try_join!(pending, revoke)?;
    assert_eq!(host.call("workers.jobs", scope.clone()).await?, json!([]));
    assert!(host.call("workers.send", reply).await.is_err());
    host.denied("workers.start", brief, "No approved").await?;
    assert!(
        host.call("workers.result", json!({"parent":parent,"job":a["job"]}))
            .await
            .is_err()
    );
    host.configure(&parent, &[first, second]).await?;
    host.hub(false).await?;
    host.hub(true).await?;
    assert_eq!(host.call("workers.list", scope).await?, json!([]));
    host.stop().await?;
    one.stop().await?;
    two.stop().await
}

#[tokio::test]
async fn worker_queue_recovery_pins_the_requested_commit_and_does_not_repeat_uncertain_claims()
-> Result<()> {
    let mut host = Daemon::new("hub").await?;
    let worker = Daemon::new("one").await?;
    host.hub(true).await?;
    host.link(&worker).await?;
    let parent = host.chat("lead").await?;
    let other = host.chat("unrelated").await?;
    let scope = json!({"parent":parent});
    let approved = target(&worker, 32, false);
    let mut blocked = approved.clone();
    blocked["minFreeMiB"] = json!(16_777_216);
    host.configure(&parent, &[blocked]).await?;
    host.denied(
        "workers.start",
        json!({"parent":parent,"prompt":"review this"}),
        "capacity",
    )
    .await?;
    host.home
        .git(&["commit", "--allow-empty", "-qm", "shared revision"])
        .await?;
    let base = host.home.git(&["rev-parse", "HEAD"]).await?;
    host.denied(
        "workers.start",
        json!({"parent":parent,"prompt":"review this","sameCommit":true}),
        "requested commit",
    )
    .await?;
    let pending = host
        .call(
            "workers.enqueue",
            json!({"parent":parent,"prompt":"durable test","sameCommit":true}),
        )
        .await?;
    assert_eq!(pending["base"], base);
    worker
        .home
        .git(&["fetch", host.home.repo.to_str().unwrap(), "HEAD"])
        .await?;
    host.home
        .git(&["commit", "--allow-empty", "-qm", "newer revision"])
        .await?;
    let uncertain = host
        .call(
            "workers.enqueue",
            json!({"parent":parent,"prompt":"interrupted test"}),
        )
        .await?;
    let cancel = host
        .call(
            "workers.enqueue",
            json!({"parent":parent,"prompt":"cancel me"}),
        )
        .await?;
    host.denied(
        "workers.cancel",
        json!({"parent":other,"job":cancel["job"]}),
        "missing",
    )
    .await?;
    host.call(
        "workers.cancel",
        json!({"parent":parent,"job":cancel["job"]}),
    )
    .await?;
    assert_eq!(
        rows(&host.call("workers.pending", scope.clone()).await?).len(),
        2
    );
    assert_eq!(
        host.call("workers.pending", json!({"parent":other}))
            .await?,
        json!([])
    );
    host.shutdown().await?;
    {
        // Simulate process loss after a committed claim and before receipt.
        let db = rusqlite::Connection::open_with_flags(
            host.home.path().join("state/saturn.db"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
        )?;
        let changed = db.execute(
            "UPDATE worker_queue SET state='launching',prompt='',machine='one' WHERE job=?",
            [string(&uncertain["job"])],
        )?;
        assert_eq!(changed, 1);
    }
    host.reopen().await?;
    host.online("one").await?;
    let queue = host.call("workers.queue", scope.clone()).await?;
    assert_eq!(rows(&queue).len(), 2);
    assert_eq!(queue[0]["state"], "paused");
    assert_eq!(queue[1]["state"], "check");
    assert_eq!(queue[1]["prompt"], "");
    assert_eq!(
        queue[0]["previous"],
        json!([{"machine":"one","projectId":worker.project,"agent":"fake","model":"m"}])
    );
    assert_eq!(
        host.call("workers.pending", scope.clone()).await?,
        json!([])
    );
    let resume = json!({"parent":parent,"job":pending["job"]});
    host.denied("workers.resume", resume.clone(), "access")
        .await?;
    let mut changed = approved.clone();
    changed["model"] = json!("different");
    host.configure(&parent, &[changed]).await?;
    host.denied("workers.resume", resume.clone(), "original")
        .await?;
    host.configure(&parent, &[approved]).await?;
    assert!(
        host.call(
            "workers.resume",
            json!({"parent":parent,"job":uncertain["job"]})
        )
        .await
        .is_err()
    );
    assert_eq!(
        host.call("workers.queue", scope.clone()).await?[0]["state"],
        "paused"
    );
    host.call("workers.resume", resume).await?;
    let entries = host
        .wait("workers.queue", scope.clone(), |entries| {
            entries[0]["state"] == "launched"
        })
        .await?;
    assert_eq!(entries[0]["prompt"], "");
    assert_eq!(entries[0]["machine"], "one");
    assert_eq!(entries[0]["base"], base);
    assert_eq!(entries[1]["state"], "check");
    let launched = worker.session(&entries[0]["session"]).await?;
    let path = Path::new(string(&launched["cwd"]));
    assert_eq!(
        worker.home.git_at(path, &["rev-parse", "HEAD"]).await?,
        base
    );
    let result = host.result(&parent, &pending).await?;
    assert_eq!(result["result"], "echo: durable test");
    assert_eq!(result["checkout"], json!({"commit":base,"dirty":false}));
    fs::write(path.join("private-filename"), "local-only")?;
    let dirty = host.result(&parent, &pending).await?;
    assert_eq!(dirty["checkout"], json!({"commit":base,"dirty":true}));
    assert!(!dirty.to_string().contains("private-filename"));
    let sessions = worker.call("sessions.list", json!({})).await?;
    assert_eq!(
        rows(&sessions)
            .iter()
            .filter(|s| s["title"] == "durable test")
            .count(),
        1
    );
    assert!(
        !rows(&sessions)
            .iter()
            .any(|s| s["title"] == "interrupted test")
    );
    host.call(
        "workers.dismiss",
        json!({"parent":parent,"job":uncertain["job"]}),
    )
    .await?;
    assert_eq!(rows(&host.call("workers.queue", scope).await?).len(), 1);
    host.stop().await?;
    worker.stop().await
}

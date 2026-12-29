use super::*;
use rune_ui::{Env, Runtime};

fn runtime() -> Runtime<State> {
    let state = State::from_options(crate::Options {
        bundled: true,
        ..Default::default()
    });
    let mut rt = Runtime::new(
        state,
        render,
        (1290., 960.),
        Env {
            system_dark: true,
            scale: 1.,
        },
    );
    rt.update(|s, _| {
        s.memory = None;
        s.sample = false;
        s.page = "usage".into();
        s.machines = vec![crate::Machine {
            key: String::new(),
            name: "Fixture".into(),
            online: true,
        }];
    });
    rt
}

#[test]
fn events_win_over_delayed_reads_and_plan_and_activity_failures_are_independent() {
    let mut rt = runtime();
    rt.update(|s, tx| {
        load(s, false, tx);
        let older = s.pending.remove(&(s.sequence - 1)).unwrap();
        let activity = s.pending.remove(&s.sequence).unwrap();
        let mut sample = sample::hosts(s.usage.now, s.usage.now - DAY, s.usage.now - HOUR);
        let fresh = sample.remove("").unwrap();
        changed(s, "", json!(fresh.report));
        older(s, Err("stale probe error".into()), tx);
        activity(s, Err("History unavailable".into()), tx);
        let host = &s.usage.hosts[""];
        assert!(host.report.is_some() && host.error.is_none());
        assert_eq!(host.activity_error.as_deref(), Some("History unavailable"));
        assert_eq!(s.usage.summary.reports.len(), 1);
        assert!(s.usage.summary.models.is_empty());
        assert_eq!(s.usage.pending, 0);

        load(s, true, tx);
        let superseded = s.pending.remove(&s.sequence).unwrap();
        period(s, Period::Month, tx);
        superseded(s, Ok(json!([])), tx);
        assert_eq!(s.usage.pending, 2);
        let report = s.pending.remove(&(s.sequence - 1)).unwrap();
        let activity = s.pending.remove(&s.sequence).unwrap();
        report(s, Err("Credentials expired".into()), tx);
        activity(s, Ok(json!(fresh.spend)), tx);
        let host = &s.usage.hosts[""];
        assert_eq!(host.error.as_deref(), Some("Credentials expired"));
        assert!(host.activity_error.is_none());
        assert!(s.usage.summary.reports.is_empty());
        assert!(!s.usage.summary.models.is_empty());
        assert_eq!(s.usage.pending, 0);
    });
}

#[test]
fn an_unreadable_or_superseded_price_table_cannot_authorize_overwriting_saved_rates() {
    let mut rt = runtime();
    rt.update(|s, tx| {
        fetch_prices(s);
        let delayed = s.pending.remove(&s.sequence).unwrap();
        fetch_prices(s);
        let current = s.pending.remove(&s.sequence).unwrap();
        prices(s);
        assert!(s.usage.inputs.is_none());
        current(
            s,
            Ok(json!({"usage_prices":[{"agent":"x","model":"test","rates":[2,0,-1,1]}]})),
            tx,
        );
        delayed(s, Ok(json!({})), tx);
        prices(s);
        assert!(s.usage.inputs.is_none() && s.usage.price_load_error.is_some());
        fetch_prices(s);
        let response = s.pending.remove(&s.sequence).unwrap();
        response(
            s,
            Ok(json!({"usage_prices":[{"agent":"x","model":"test","rates":[2,0,1,1]}]})),
            tx,
        );
        prices(s);
        assert!(s.usage.inputs.is_some() && s.usage.price_load_error.is_none());
        assert_eq!(
            s.usage.prices[&Model("x".into(), "test".into())],
            [2., 0., 1., 1.]
        );
    });
}

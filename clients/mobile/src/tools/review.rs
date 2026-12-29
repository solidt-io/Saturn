use super::*;

fn reference(target: &Value) -> Value {
    json!({"forge":target["forge"],"repo":target["repo"],"number":target["number"]})
}

impl State {
    pub fn pull_request(&mut self, row: Value) {
        self.tools.selection = row;
        self.tools.screen = Screen::Pull;
        self.tools.tab = 0;
        self.tools.patch_file = 0;
        self.tools.limit = 80;
        self.tools.query = TextEdit::new("");
        self.tools.detail = Value::Null;
        self.tools.candidates = Value::Null;
        self.tools.extras = Value::Null;
        self.fetch_pull();
    }

    pub(super) fn fetch_pull(&mut self) {
        let key = reference(&self.tools.selection);
        self.route_job(
            false,
            move |w, m| async move {
                let (detail, patch) = tokio::join!(
                    w.request(&m, "forge.detail", key.clone()),
                    w.request(&m, "forge.patch", key)
                );
                Ok((detail?, patch))
            },
            |s, (detail, patch)| {
                s.tools.detail = detail;
                match patch {
                    Ok(patch) => s.tools.extras = patch,
                    Err(e) => {
                        s.tools.extras = Value::Null;
                        s.tools.error = Some(e.to_string());
                    }
                }
                if s.tools.tab == 4 {
                    s.candidates();
                }
            },
        );
    }

    pub fn candidates(&mut self) {
        self.request_tool(
            false,
            "forge.reviewerCandidates",
            reference(&self.tools.selection),
            |s, list| s.tools.candidates = list,
        );
    }

    pub(super) fn approve_pull(&mut self, expected: String) {
        if expected.is_empty()
            || self.tools.detail["head"] != expected
            || self.tools.selection["kind"] != "review"
        {
            return;
        }
        let key = reference(&self.tools.selection);
        self.route_job(
            true,
            move |w, m| async move {
                let latest = w.request(&m, "forge.detail", key.clone()).await?;
                if latest["head"] != expected {
                    return Err(ClientError::Rejected(
                        "The pull request changed. Refresh and review the new commit first.".into(),
                    ));
                }
                w.request(&m, "forge.approve", key).await
            },
            |s, _| {
                s.fetch_pull();
                s.tools.message = Some("Approved.".into());
            },
        );
    }

    pub(super) fn change_review(&mut self, team: bool, login: String, request: bool) {
        let mut args = reference(&self.tools.selection);
        args["reviewers"] = json!([{"team":team,"login":login}]);
        args["requested"] = json!(request);
        self.request_tool(true, "forge.setReviewers", args, |s, _| {
            s.fetch_pull();
            s.tools.message = Some("Reviewers updated.".into());
        });
    }
}

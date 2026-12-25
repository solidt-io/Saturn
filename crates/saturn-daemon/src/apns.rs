//! Direct APNs delivery. The provider key stays on the paired daemon.
use crate::{
    push::{Kind, Note},
    util::now,
    webpush::b64,
};
use anyhow::{Context, Result, ensure};
use p256::{
    ecdsa::{Signature, SigningKey, signature::Signer},
    pkcs8::DecodePrivateKey,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::sync::Mutex;

struct Provider {
    key: SigningKey,
    team: String,
    kid: String,
    topic: String,
    host: String,
    bearer: Mutex<Option<(i64, String)>>,
}

#[derive(Default)]
pub struct Apple {
    provider: Option<Provider>,
    routes: Mutex<VecDeque<(String, i64, Value)>>,
}

fn valid_token(token: &str) -> bool {
    (32..=512).contains(&token.len())
        && token.len() % 2 == 0
        && token.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Provider {
    fn load() -> Result<Self> {
        let team = std::env::var("SATURN_APNS_TEAM_ID")?;
        let kid = std::env::var("SATURN_APNS_KEY_ID")?;
        for id in [&team, &kid] {
            ensure!(
                id.len() == 10
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()),
                "invalid Apple team or key id"
            );
        }
        let topic =
            std::env::var("SATURN_APNS_TOPIC").unwrap_or_else(|_| "dev.saturn.mobile".into());
        ensure!(
            !topic.is_empty()
                && topic
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')),
            "invalid APNs topic"
        );
        let host = match std::env::var("SATURN_APNS_ENV").as_deref() {
            Ok("production") => "https://api.push.apple.com",
            Ok("sandbox") => "https://api.sandbox.push.apple.com",
            _ => anyhow::bail!("set SATURN_APNS_ENV to sandbox or production"),
        };
        let pem = std::fs::read_to_string(std::env::var("SATURN_APNS_KEY_FILE")?)?;
        let key = SigningKey::from_pkcs8_pem(&pem)
            .map_err(|_| anyhow::anyhow!("invalid APNs provider key"))?;
        Ok(Self {
            key,
            team,
            kid,
            topic,
            host: host.into(),
            bearer: Mutex::default(),
        })
    }

    fn token(&self, seconds: i64) -> String {
        let mut cache = self.bearer.lock().unwrap();
        if let Some((at, jwt)) = &*cache
            && (0..3000).contains(&(seconds - *at))
        {
            return jwt.clone();
        }
        let header = b64(json!({"alg":"ES256","kid":self.kid}).to_string().as_bytes());
        let claims = b64(json!({"iss":self.team,"iat":seconds})
            .to_string()
            .as_bytes());
        let signed = format!("{header}.{claims}");
        let sig: Signature = self.key.sign(signed.as_bytes());
        let token = format!("{signed}.{}", b64(&sig.to_bytes()));
        *cache = Some((seconds, token.clone()));
        token
    }
}

impl Apple {
    pub fn open() -> Self {
        if std::env::var_os("SATURN_APNS_KEY_FILE").is_none() {
            return Self::default();
        }
        let provider = Provider::load()
            .map_err(|e| eprintln!("saturnd: APNs disabled: {e}"))
            .ok();
        Self {
            provider,
            ..Default::default()
        }
    }

    pub fn validate(&self, token: &str) -> Result<()> {
        ensure!(valid_token(token), "Invalid APNs device token");
        ensure!(
            self.provider.is_some(),
            "Configure APNs on the paired Saturn daemon first"
        );
        Ok(())
    }

    pub fn resolve(&self, id: &str) -> Option<Value> {
        self.routes
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(r, t, _)| r == id && now() - *t < 86_400_000)
            .map(|(_, _, v)| v.clone())
    }

    fn payload(&self, n: &Note) -> Value {
        let text = match n.kind {
            Kind::Approval => "A chat is waiting for you.",
            Kind::Done => "A chat finished a turn.",
            Kind::Test => "Notifications from this machine work.",
            Kind::Dismiss => return Value::Null,
        };
        let mut data = json!({"aps":{"alert":{"title":"Saturn","body":text},"sound":"default"}});
        if n.kind != Kind::Test {
            let route = uuid::Uuid::new_v4().to_string();
            let mut list = self.routes.lock().unwrap();
            list.push_back((
                route.clone(),
                now(),
                json!({"environment":n.environment,"session":n.session}),
            ));
            if list.len() > 2048 {
                list.pop_front();
            }
            data["body"] = json!({"saturnRoute":route});
        }
        data
    }

    /// False means Apple explicitly invalidated this registration.
    pub async fn send(&self, client: &reqwest::Client, token: &str, n: &Note) -> Result<bool> {
        self.validate(token)?;
        if n.kind == Kind::Dismiss {
            return Ok(true);
        }
        let p = self.provider.as_ref().context("APNs unavailable")?;
        let seconds = now() / 1000;
        let collapse = b64(&Sha256::digest(serde_json::to_vec(&(
            &n.environment,
            &n.session,
        ))?));
        let res = client
            .post(format!("{}/3/device/{token}", p.host))
            .version(reqwest::Version::HTTP_2)
            .bearer_auth(p.token(seconds))
            .header("apns-topic", &p.topic)
            .header("apns-collapse-id", collapse)
            .header("apns-push-type", "alert")
            .header("apns-priority", "10")
            .header("apns-expiration", (seconds + 86400).to_string())
            .json(&self.payload(n))
            .send()
            .await
            .map_err(|e| e.without_url())?;
        if res.status().as_u16() == 410 {
            return Ok(false);
        }
        ensure!(
            res.status().is_success(),
            "APNs rejected notification ({})",
            res.status()
        );
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_random_route_can_reach_the_private_chat() {
        let a = Apple::default();
        let mut n = Note {
            kind: Kind::Approval,
            session: "secret-id".into(),
            title: "secret-title".into(),
            body: "secret-command".into(),
            environment: Some("secret-host".into()),
        };
        let data = a.payload(&n);
        assert!(!data.to_string().contains("secret"));
        let id = data["body"]["saturnRoute"].as_str().unwrap();
        assert_eq!(
            a.resolve(id),
            Some(json!({"environment":"secret-host","session":"secret-id"}))
        );
        assert_eq!(a.resolve("unknown"), None);
        n.kind = Kind::Dismiss;
        assert!(a.payload(&n).is_null());
        n.kind = Kind::Test;
        assert!(a.payload(&n).get("body").is_none());
    }
    #[tokio::test]
    async fn uses_http2_with_generic_alerts_and_retires_gone_tokens() {
        use axum::{
            Json, Router,
            extract::Path,
            http::{HeaderMap, StatusCode, Version},
            routing::post,
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = format!("http://{}", listener.local_addr().unwrap());
        let provider = Provider {
            key: SigningKey::from(&crate::webpush::random_key()),
            team: "ABCDEFGHIJ".into(),
            kid: "0123456789".into(),
            topic: "dev.saturn.mobile".into(),
            host,
            bearer: Mutex::default(),
        };
        let apple = Apple {
            provider: Some(provider),
            ..Default::default()
        };
        let app = Router::new().route(
            "/3/device/{token}",
            post(
                |Path(token): Path<String>,
                 version: Version,
                 headers: HeaderMap,
                 Json(data): Json<Value>| async move {
                    assert_eq!(version, Version::HTTP_2);
                    assert_eq!(headers["apns-topic"], "dev.saturn.mobile");
                    assert_eq!(headers["apns-push-type"], "alert");
                    assert!(
                        headers["authorization"]
                            .to_str()
                            .unwrap()
                            .starts_with("Bearer ")
                    );
                    assert!(headers["apns-collapse-id"].len() <= 64);
                    assert!(!data.to_string().contains("secret"));
                    assert!(data["body"]["saturnRoute"].is_string());
                    if token.starts_with("ff") {
                        StatusCode::GONE
                    } else {
                        StatusCode::OK
                    }
                },
            ),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let http = reqwest::Client::builder()
            .http2_prior_knowledge()
            .no_proxy()
            .build()
            .unwrap();
        let note = Note {
            kind: Kind::Done,
            session: "secret".into(),
            body: "secret".into(),
            title: "secret".into(),
            environment: None,
        };
        assert!(apple.send(&http, &"aa".repeat(32), &note).await.unwrap());
        assert!(!apple.send(&http, &"ff".repeat(32), &note).await.unwrap());
        server.abort();
    }

    #[test]
    fn validates_device_tokens_and_reuses_provider_tokens() {
        assert!(!valid_token("../../another-path"));
        assert!(valid_token(&"aa".repeat(32)));
        let p = Provider {
            key: SigningKey::from(&crate::webpush::random_key()),
            team: "ABCDEFGHIJ".into(),
            kid: "0123456789".into(),
            topic: "dev.saturn.mobile".into(),
            host: String::new(),
            bearer: Mutex::default(),
        };
        let token = p.token(10);
        assert_eq!(token.split('.').count(), 3);
        assert_eq!(token, p.token(2900));
        assert_ne!(token, p.token(3010));
    }
}

//! Interoperability with a private Web Push recipient. No distributor or
//! credentials from outside this test are involved.
use super::http::Server;
use super::*;
use aes_gcm::{
    Aes128Gcm, Nonce,
    aead::{Aead, KeyInit},
};
use axum::{
    Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode, Uri},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use hkdf::Hkdf;
use p256::{
    PublicKey, SecretKey,
    ecdsa::{Signature, VerifyingKey, signature::Verifier},
    elliptic_curve::sec1::ToEncodedPoint,
};
use saturn_daemon::webpush;
use sha2::Sha256;

struct Post {
    path: String,
    headers: HeaderMap,
    body: Bytes,
}

async fn distributor(
    State(send): State<mpsc::UnboundedSender<Post>>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> StatusCode {
    if uri.path() == "/gone" {
        return StatusCode::GONE;
    }
    let _ = send.send(Post {
        path: uri.path().to_owned(),
        headers,
        body,
    });
    StatusCode::CREATED
}

pub(super) struct Phone {
    service: Server,
    receiver: mpsc::UnboundedReceiver<Post>,
    key: SecretKey,
    auth: [u8; 16],
    sender: String,
}

impl Phone {
    pub(super) async fn new(d: &Daemon) -> Result<Self> {
        let (send, receiver) = mpsc::unbounded_channel();
        let service = Server::serve(Router::new().fallback(distributor).with_state(send)).await?;
        let registered = d.call("push.key", json!({})).await?;
        let sender = string(&registered["key"]).to_owned();
        assert_eq!(sender.len(), 87);
        Ok(Self {
            service,
            receiver,
            key: webpush::random_key(),
            auth: rand::random(),
            sender,
        })
    }

    pub(super) fn registration(&self, path: &str) -> Value {
        json!({"endpoint":format!("{}/{path}",self.service.url),"p256dh":webpush::public_b64(&self.key),"auth":B64.encode(self.auth),"name":"fixture phone"})
    }

    pub(super) async fn next(&mut self, path: &str, kind: &str) -> Result<Value> {
        let post = timeout(LIMIT, self.receiver.recv())
            .await
            .with_context(|| format!("waiting for push {kind}"))?
            .unwrap();
        assert_eq!(post.path, format!("/{path}"));
        assert_eq!(post.headers["content-encoding"], "aes128gcm");
        assert_eq!(
            post.headers["urgency"],
            if kind == "done" { "normal" } else { "high" }
        );
        let token = post.headers["authorization"]
            .to_str()?
            .strip_prefix("vapid t=")
            .unwrap();
        let (jwt, public) = token.split_once(", k=").unwrap();
        assert_eq!(public, self.sender);
        let (signed, encoded) = jwt.rsplit_once('.').unwrap();
        let verify = VerifyingKey::from_sec1_bytes(&B64.decode(public)?)?;
        verify.verify(
            signed.as_bytes(),
            &Signature::from_slice(&B64.decode(encoded)?)?,
        )?;
        let claims: Value =
            serde_json::from_slice(&B64.decode(signed.split_once('.').unwrap().1)?)?;
        assert_eq!(claims["aud"], self.service.url);
        assert!(claims["exp"].as_i64().unwrap() > chrono::Utc::now().timestamp());
        let message = self.receive(&post.body)?;
        assert_eq!(message["kind"], kind);
        Ok(message)
    }

    pub(super) async fn quiet(&mut self) -> Result<()> {
        ensure!(
            timeout(Duration::from_millis(200), self.receiver.recv())
                .await
                .is_err(),
            "unexpected duplicate or legacy relay notification"
        );
        Ok(())
    }

    // One RFC 8291 record for this phone, using the test's own ephemeral
    // subscription. The SDK's public key and signature are verified above.
    fn receive(&self, record: &[u8]) -> Result<Value> {
        ensure!(record.len() > 21 && record.len() > 21 + usize::from(record[20]));
        let salt = &record[..16];
        let (application_key, ciphertext) = record[21..].split_at(usize::from(record[20]));
        let sender = PublicKey::from_sec1_bytes(application_key)?;
        let shared = p256::ecdh::diffie_hellman(self.key.to_nonzero_scalar(), sender.as_affine());
        let subscriber = self.key.public_key().to_encoded_point(false);
        let info = [
            b"WebPush: info\0".as_slice(),
            subscriber.as_bytes(),
            application_key,
        ]
        .concat();
        let mut input = [0; 32];
        Hkdf::<Sha256>::new(Some(&self.auth), shared.raw_secret_bytes())
            .expand(&info, &mut input)
            .unwrap();
        let material = Hkdf::<Sha256>::new(Some(salt), &input);
        let mut key = [0; 16];
        let mut nonce = [0; 12];
        material
            .expand(b"Content-Encoding: aes128gcm\0", &mut key)
            .unwrap();
        material
            .expand(b"Content-Encoding: nonce\0", &mut nonce)
            .unwrap();
        let plaintext = Aes128Gcm::new_from_slice(&key)?
            .decrypt(&Nonce::from(nonce), ciphertext)
            .map_err(|_| anyhow::anyhow!("could not authenticate test push"))?;
        let content = plaintext
            .strip_suffix(&[2])
            .context("missing final record delimiter")?;
        Ok(serde_json::from_slice(content)?)
    }
}

#[tokio::test]
async fn authenticated_web_push_registers_redacts_and_removes_expired_subscriptions() -> Result<()>
{
    let d = Daemon::new("notifications").await?;
    let mut phone = Phone::new(&d).await?;
    let mut subscription = phone.registration("phone");
    let endpoint = subscription["endpoint"].clone();
    let mut invalid = subscription.clone();
    invalid["p256dh"] = json!("invalid");
    assert!(d.call("push.register", invalid).await.is_err());
    d.call("push.register", subscription.clone()).await?;
    d.call("push.test", json!({"endpoint":endpoint})).await?;
    assert_eq!(phone.next("phone", "test").await?["title"], "Saturn");
    let id = d.chat("hello").await?;
    let title = d.session(&id).await?["title"].clone();
    assert_eq!(
        phone.next("phone", "done").await?,
        json!({"kind":"done","session":id,"title":title,"body":"echo: hello"})
    );
    d.send(&id, "use a tool").await?;
    let pending = phone.next("phone", "approval").await?;
    assert_eq!(pending["session"], id);
    assert!(string(&pending["body"]).contains("Waiting for you."));
    d.approve(&id, "allow").await?;
    assert_eq!(phone.next("phone", "dismiss").await?["session"], id);
    assert_eq!(phone.next("phone", "done").await?["body"], "ran it");
    subscription["previews"] = json!(false);
    d.call("push.register", subscription).await?;
    d.send(&id, "private content").await?;
    assert_eq!(
        phone.next("phone", "done").await?,
        json!({"kind":"done","session":id,"title":"Saturn","body":"A chat finished a turn."})
    );
    let gone = phone.registration("gone");
    d.call("push.register", gone.clone()).await?;
    for expected in ["gone", "not registered"] {
        d.denied("push.test", json!({"endpoint":gone["endpoint"]}), expected)
            .await?;
    }
    d.call("push.unregister", json!({"endpoint":endpoint}))
        .await?;
    d.denied("push.test", json!({"endpoint":endpoint}), "not registered")
        .await?;
    d.stop().await
}

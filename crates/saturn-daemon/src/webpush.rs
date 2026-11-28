//! Web Push as UnifiedPush distributors take it: the message encrypted for the phone (RFC 8291) and signed for
//! the push server with VAPID (RFC 8292), so the server only ever sees ciphertext.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes128Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use hkdf::Hkdf;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::{PublicKey, SecretKey};
use sha2::Sha256;

/// One record holds the whole message; the receiver only checks that the record fits.
const RECORD: u32 = 4096;

pub fn b64(bytes: &[u8]) -> String {
    B64.encode(bytes)
}

fn unb64(s: &str) -> anyhow::Result<Vec<u8>> {
    Ok(B64.decode(s.trim_end_matches('='))?)
}

pub fn random_key() -> SecretKey {
    loop {
        if let Ok(k) = SecretKey::from_slice(&rand::random::<[u8; 32]>()) {
            return k;
        }
    }
}

pub fn public_b64(key: &SecretKey) -> String {
    b64(key.public_key().to_encoded_point(false).as_bytes())
}

pub fn key_from_b64(s: &str) -> anyhow::Result<SecretKey> {
    Ok(SecretKey::from_slice(&unb64(s)?)?)
}

fn expand(prk: &Hkdf<Sha256>, info: &[u8], out: &mut [u8]) {
    prk.expand(info, out).expect("HKDF output fits");
}

/// The aes128gcm body for a subscription's p256dh key and auth secret.
pub fn encrypt(p256dh: &str, auth: &str, plain: &[u8]) -> anyhow::Result<Vec<u8>> {
    encrypt_with(&random_key(), rand::random(), p256dh, auth, plain)
}

fn encrypt_with(
    sender: &SecretKey,
    salt: [u8; 16],
    p256dh: &str,
    auth: &str,
    plain: &[u8],
) -> anyhow::Result<Vec<u8>> {
    let ua_bytes = unb64(p256dh)?;
    let ua = PublicKey::from_sec1_bytes(&ua_bytes)?;
    let auth = unb64(auth)?;
    let as_point = sender.public_key().to_encoded_point(false);
    let as_bytes = as_point.as_bytes();
    if plain.len() + 17 > RECORD as usize {
        anyhow::bail!("push message is too long");
    }

    let shared = p256::ecdh::diffie_hellman(sender.to_nonzero_scalar(), ua.as_affine());
    let prk_key = Hkdf::<Sha256>::new(Some(&auth), shared.raw_secret_bytes());
    let mut info = b"WebPush: info\0".to_vec();
    info.extend_from_slice(&ua_bytes);
    info.extend_from_slice(as_bytes);
    let mut ikm = [0u8; 32];
    expand(&prk_key, &info, &mut ikm);

    let prk = Hkdf::<Sha256>::new(Some(&salt), &ikm);
    let mut cek = [0u8; 16];
    expand(&prk, b"Content-Encoding: aes128gcm\0", &mut cek);
    let mut nonce = [0u8; 12];
    expand(&prk, b"Content-Encoding: nonce\0", &mut nonce);

    let mut record = plain.to_vec();
    record.push(2);
    let sealed = Aes128Gcm::new_from_slice(&cek)?
        .encrypt(Nonce::from_slice(&nonce), record.as_slice())
        .map_err(|_| anyhow::anyhow!("could not encrypt the push message"))?;

    let mut out = salt.to_vec();
    out.extend_from_slice(&RECORD.to_be_bytes());
    out.push(as_bytes.len() as u8);
    out.extend_from_slice(as_bytes);
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// The Authorization header that tells the push server which saturnd sends, valid for twelve hours.
pub fn vapid(key: &SecretKey, endpoint: &str, now: i64) -> anyhow::Result<String> {
    let u = url::Url::parse(endpoint)?;
    let aud = u.origin().ascii_serialization();
    let header = b64(br#"{"typ":"JWT","alg":"ES256"}"#);
    let claims = b64(serde_json::json!({
        "aud": aud,
        "exp": now + 12 * 3600,
        "sub": "https://github.com/solidt-io/Saturn",
    })
    .to_string()
    .as_bytes());
    let signed = format!("{header}.{claims}");
    let sig: Signature = SigningKey::from(key).sign(signed.as_bytes());
    Ok(format!(
        "vapid t={signed}.{}, k={}",
        b64(&sig.to_bytes()),
        public_b64(key)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::VerifyingKey;
    use p256::ecdsa::signature::Verifier;

    #[test]
    fn matches_the_rfc_8291_example() {
        let sender = key_from_b64("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw").unwrap();
        let salt: [u8; 16] = unb64("DGv6ra1nlYgDCS1FRnbzlw").unwrap().try_into().unwrap();
        let body = encrypt_with(
            &sender,
            salt,
            "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
            "BTBZMqHH6r4Tts7J_aSIgg",
            b"When I grow up, I want to be a watermelon",
        )
        .unwrap();
        assert_eq!(
            b64(&body),
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
        );
    }

    #[test]
    fn vapid_tokens_verify_with_the_public_key() {
        let key = random_key();
        let h = vapid(&key, "https://ntfy.example.net/upAbc?up=1", 1000).unwrap();
        let (t, k) = h
            .strip_prefix("vapid t=")
            .unwrap()
            .split_once(", k=")
            .unwrap();
        assert_eq!(k, public_b64(&key));
        let (signed, sig) = t.rsplit_once('.').unwrap();
        let claims: serde_json::Value =
            serde_json::from_slice(&unb64(signed.split('.').nth(1).unwrap()).unwrap()).unwrap();
        assert_eq!(claims["aud"], "https://ntfy.example.net");
        assert_eq!(claims["exp"], 1000 + 12 * 3600);
        let sig = Signature::from_slice(&unb64(sig).unwrap()).unwrap();
        VerifyingKey::from(key.public_key())
            .verify(signed.as_bytes(), &sig)
            .unwrap();
    }
}

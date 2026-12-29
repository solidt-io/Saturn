//! A Spaces member can POST to exactly two resources at one fixed origin.
//! This client has no machine-token transport, daemon discovery or RPC path.
use serde_json::Value;
use std::sync::Arc;
use url::{Host, Url};
use zeroize::Zeroizing;

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
mod web;

pub(crate) const MAX_REPLY: usize = 32 * 1024 * 1024;
const ACCESS_DENIED: &str = "Access denied. Check your member key.";
const CONFLICT: &str = "Unable to apply the change. Check the fields and latest revision.";
const ORIGIN: &str = "Enter an HTTPS origin or a loopback address, without credentials or a path.";
const NETWORK: &str = "Could not reach the Spaces server. Check your address and connection.";
const OVERSIZED: &str = "The response exceeds the 32 MiB limit.";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Resource {
    Issues,
    Docs,
}

impl Resource {
    pub fn path(self) -> &'static str {
        match self {
            Self::Issues => "/hub/issues",
            Self::Docs => "/hub/docs",
        }
    }
}

/// Normalize before retaining an address or appending the resource. Do not
/// accept paths that the URL parser would quietly collapse to the root.
pub fn origin(address: &str) -> Result<String, String> {
    let bad = || ORIGIN.to_owned();
    let address = address.trim();
    let (_, authority) = address.split_once("://").ok_or_else(bad)?;
    let host = authority.strip_suffix('/').unwrap_or(authority);
    if host.is_empty()
        || host.contains(['/', '\\', '@', '?', '#', '%'])
        || address.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(bad());
    }
    let url = Url::parse(address).map_err(|_| bad())?;
    let local = match url.host().ok_or_else(bad)? {
        Host::Domain(name) => name == "localhost",
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => ip.is_loopback(),
    };
    if url.scheme() != "https" && !(url.scheme() == "http" && local)
        || url.path() != "/"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(bad());
    }
    Ok(url.origin().ascii_serialization())
}

/// Intentionally neither Debug nor Serialize. Clones share a single key
/// and it is zeroed on the last drop, including after an in-flight call.
#[derive(Clone)]
pub struct Member {
    origin: String,
    key: Arc<Zeroizing<String>>,
}

impl Member {
    pub fn new(address: &str, secret: &str) -> Result<Self, String> {
        let origin = origin(address)?;
        let key = secret.trim();
        if !key.strip_prefix("sat_").is_some_and(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        }) {
            return Err("Enter a Spaces member key.".into());
        }
        Ok(Self {
            origin,
            key: Arc::new(Zeroizing::new(key.into())),
        })
    }

    pub fn server(&self) -> &str {
        &self.origin
    }

    /// The callback runs on a worker on desktop and a local future in the
    /// browser. A request is never replayed after an uncertain response.
    pub fn request(
        &self,
        resource: Resource,
        params: Value,
        done: impl FnOnce(Result<Value, String>) + Send + 'static,
    ) -> Result<(), String> {
        let member = self.clone();
        let body = params.to_string();
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::Builder::new()
            .name("spaces-member".into())
            .spawn(move || done(native::post(&member, resource, body)))
            .map_err(|_| "Could not start the network worker.".to_owned())?;
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            done(web::post(&member, resource, body).await);
        });
        Ok(())
    }
}

fn status(code: u16) -> Result<(), String> {
    match code {
        200..=299 => Ok(()),
        401 | 403 => Err(ACCESS_DENIED.into()),
        409 => Err(CONFLICT.into()),
        300..=399 => Err("Connection refused. Use the final server address.".into()),
        _ => Err(format!("Spaces returned HTTP {code}.")),
    }
}

fn decode(bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() > MAX_REPLY {
        return Err(OVERSIZED.into());
    }
    let value = serde_json::from_slice::<Value>(bytes).map_err(|_| "Invalid Spaces response.")?;
    if !value.is_object() {
        return Err("Invalid Spaces response.".into());
    }
    Ok(value)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;

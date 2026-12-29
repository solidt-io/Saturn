use super::*;
use reqwest::{blocking::Client, header, redirect::Policy};
use std::{io::Read, sync::OnceLock, time::Duration};

fn client() -> Result<&'static Client, String> {
    static HTTP: OnceLock<Result<Client, String>> = OnceLock::new();
    HTTP.get_or_init(|| {
        Client::builder()
            .timeout(Duration::from_secs(15))
            .connect_timeout(Duration::from_secs(8))
            .no_proxy()
            .referer(false)
            .redirect(Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .map_err(|_| NETWORK.into())
    })
    .as_ref()
    .map_err(Clone::clone)
}

pub(super) fn post(member: &Member, resource: Resource, body: String) -> Result<Value, String> {
    let network = |_| NETWORK.to_owned();
    let request = client()?
        .post(format!("{}{}", member.server(), resource.path()))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .bearer_auth(member.key.as_str())
        .body(body);
    let response = request.send().map_err(network)?;
    status(response.status().as_u16())?;
    if response
        .content_length()
        .is_some_and(|len| len > MAX_REPLY as u64)
    {
        return Err(OVERSIZED.into());
    }
    let mut bytes = vec![];
    response
        .take(MAX_REPLY as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| NETWORK.to_owned())?;
    decode(&bytes)
}

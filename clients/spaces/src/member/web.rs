use super::*;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AbortSignal, Headers, ReadableStreamDefaultReader, ReferrerPolicy, RequestCache,
    RequestCredentials, RequestInit, RequestMode, RequestRedirect, Response,
};

fn network(_: JsValue) -> String {
    NETWORK.into()
}

pub(super) async fn post(
    member: &Member,
    resource: Resource,
    body: String,
) -> Result<Value, String> {
    let win = web_sys::window().ok_or(NETWORK)?;
    // The members API must stay on the page's origin even if a future
    // caller constructs a Member using a user-supplied server address.
    if win.location().origin().map_err(network)? != member.server() {
        return Err("Join the server hosting this page.".into());
    }
    let headers = Headers::new().map_err(network)?;
    headers
        .set("Content-Type", "application/json")
        .map_err(network)?;
    headers
        .set("Authorization", &format!("Bearer {}", member.key.as_str()))
        .map_err(network)?;
    let init = RequestInit::new();
    init.set_method("POST");
    init.set_headers_headers(&headers);
    init.set_redirect(RequestRedirect::Error);
    init.set_credentials(RequestCredentials::Omit);
    init.set_mode(RequestMode::SameOrigin);
    init.set_referrer_policy(ReferrerPolicy::NoReferrer);
    init.set_cache(RequestCache::NoStore);
    init.set_body_opt_str(Some(&body));
    init.set_signal(Some(&AbortSignal::timeout_with_u32(15_000)));
    let response: Response = JsFuture::from(win.fetch_with_str_and_init(resource.path(), &init))
        .await
        .map_err(network)?
        .dyn_into()
        .map_err(network)?;
    status(response.status())?;
    let reader = response
        .body()
        .ok_or(NETWORK)?
        .get_reader()
        .dyn_into::<ReadableStreamDefaultReader>()
        .map_err(|_| NETWORK)?;
    let mut bytes = vec![];
    loop {
        let chunk = JsFuture::from(reader.read()).await.map_err(network)?;
        let get = |field: &str| js_sys::Reflect::get(&chunk, &field.into()).map_err(network);
        if get("done")?.as_bool().ok_or(NETWORK)? {
            break;
        }
        let piece = get("value")?
            .dyn_into::<js_sys::Uint8Array>()
            .map_err(network)?;
        let offset = bytes.len();
        if piece.length() as usize > MAX_REPLY - offset {
            let _ = JsFuture::from(reader.cancel()).await;
            return Err(OVERSIZED.into());
        }
        bytes.resize(offset + piece.length() as usize, 0);
        piece.copy_to(&mut bytes[offset..]);
    }
    decode(&bytes)
}

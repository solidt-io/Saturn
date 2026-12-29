//! Only compile-time, explicitly enumerated client assets are addressable.
//! ETags apply to public assets only. Hub replies stay no-store.
use axum::{
    Router,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};

struct Asset {
    path: &'static str,
    mime: &'static str,
    tag: &'static str,
    bytes: &'static [u8],
    gzip: &'static [u8],
}

const WEB: &[Asset] = include!(concat!(env!("OUT_DIR"), "/web.rs"));

fn permits_gzip(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|line| line.split(','))
        .any(|coding| {
            let mut fields = coding.trim().split(';');
            fields
                .next()
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("gzip"))
                && fields.all(|option| {
                    option.trim().split_once('=').is_some_and(|(key, value)| {
                        key.trim().eq_ignore_ascii_case("q")
                            && value.trim().parse::<f32>().is_ok_and(|q| q > 0. && q <= 1.)
                    })
                })
        })
}

impl Asset {
    fn serve(&'static self, request: &HeaderMap) -> Response {
        let fresh = request
            .get(header::IF_NONE_MATCH)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|list| {
                list.split(',')
                    .any(|value| matches!(value.trim(), "*") || value.trim() == self.tag)
            });
        let gzip = !self.gzip.is_empty() && permits_gzip(request);
        let mut response = if fresh {
            StatusCode::NOT_MODIFIED.into_response()
        } else if gzip {
            self.gzip.into_response()
        } else {
            self.bytes.into_response()
        };
        let headers = response.headers_mut();
        headers.insert(header::CONTENT_TYPE, self.mime.parse().unwrap());
        headers.insert(header::CACHE_CONTROL, "no-cache".parse().unwrap());
        headers.insert(header::ETAG, self.tag.parse().unwrap());
        if !self.gzip.is_empty() {
            headers.insert(header::VARY, "Accept-Encoding".parse().unwrap());
        }
        if gzip {
            headers.insert(header::CONTENT_ENCODING, "gzip".parse().unwrap());
        }
        if self.path == "/index.html" && option_env!("SATURN_SPACES_RUNE_UI").is_some() {
            headers.insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
            headers.insert(header::CONTENT_SECURITY_POLICY, concat!(
                "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; ",
                "style-src 'self' 'unsafe-inline'; connect-src 'self'; worker-src 'self' blob:; ",
                "img-src 'self' blob: data:; font-src 'self' blob: data:; ",
                "frame-ancestors 'none'; base-uri 'none'; form-action 'none'"
            ).parse().unwrap());
        }
        response
    }
}

pub(super) fn add(mut router: Router) -> Router {
    if WEB.is_empty() {
        eprintln!(
            "API only. Set SATURN_SPACES_RUNE_UI or SATURN_SPACES_UI at build time to include the web client."
        );
    }
    for asset in WEB {
        let route = get(move |headers: HeaderMap| async move { asset.serve(&headers) });
        if asset.path == "/index.html" {
            router = router.route("/", route.clone());
        }
        router = router.route(asset.path, route);
    }
    router
}

#[cfg(test)]
mod tests {
    use super::*;
    static MODULE: Asset = Asset {
        path: "/spaces_bg.wasm",
        mime: "application/wasm",
        tag: "W/\"abc\"",
        bytes: b"raw",
        gzip: b"compressed",
    };

    #[test]
    fn public_assets_negotiate_encoding_and_revalidate() {
        let mut request = HeaderMap::new();
        for (encoding, expected) in [
            ("gzip", true),
            ("br, GZIP; q=0.8", true),
            ("gzip;q=0", false),
            ("gzip;q=0.0, br", false),
            ("identity", false),
            ("xgzip", false),
        ] {
            request.insert(header::ACCEPT_ENCODING, encoding.parse().unwrap());
            let response = MODULE.serve(&request);
            assert_eq!(
                response.headers().contains_key(header::CONTENT_ENCODING),
                expected
            );
            assert_eq!(response.headers()[header::VARY], "Accept-Encoding");
            assert_eq!(response.headers()[header::CONTENT_TYPE], "application/wasm");
        }
        request.insert(
            header::IF_NONE_MATCH,
            "W/\"other\", W/\"abc\"".parse().unwrap(),
        );
        assert_eq!(MODULE.serve(&request).status(), StatusCode::NOT_MODIFIED);
    }
}

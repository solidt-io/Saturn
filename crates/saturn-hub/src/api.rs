//! Member requests have no route to the machine RPC dispatcher or private libraries.
use crate::{docs, issues};
use axum::{
    Json, Router,
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::post,
};
use std::sync::{Arc, Mutex};

pub type SharedHub = Arc<Mutex<issues::Hub>>;

pub fn router(hub: SharedHub) -> Router {
    Router::new()
        .route(
            "/hub/issues",
            post(|State(hub), headers, Json(req)| {
                member(hub, headers, move |hub, actor| hub.board(req, Some(actor)))
            }),
        )
        .route(
            "/hub/docs",
            post(|State(hub), headers, Json(req): Json<docs::Request>| {
                member(hub, headers, move |hub, actor| {
                    hub.documents(None, req, Some(actor))
                })
            }),
        )
        .with_state(hub)
        .layer(middleware::from_fn(headers))
}

async fn member<T: serde::Serialize>(
    hub: SharedHub,
    headers: HeaderMap,
    op: impl FnOnce(&mut issues::Hub, &str) -> anyhow::Result<T> + Send + 'static,
) -> Response {
    tokio::task::spawn_blocking(move || {
        let Some(token) = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
        else {
            return StatusCode::UNAUTHORIZED.into_response();
        };
        let mut hub = hub.lock().unwrap();
        let Ok(Some(actor)) = hub.member(token) else {
            return StatusCode::UNAUTHORIZED.into_response();
        };
        match op(&mut hub, &actor) {
            Ok(data) => Json(data).into_response(),
            Err(_) => (
                StatusCode::CONFLICT,
                "Check the fields or refresh to see changes.",
            )
                .into_response(),
        }
    })
    .await
    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

// The downloadable client runs from a file URL. It supplies explicit bearer
// credentials. Browser clients use the same origin as the server.
async fn headers(req: Request, next: Next) -> Response {
    let origin = req
        .headers()
        .get(header::ORIGIN)
        .filter(|o| *o == "null" || *o == "file://")
        .cloned();
    let mut response = if origin.is_some() && req.method() == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else {
        next.run(req).await
    };
    let h = response.headers_mut();
    h.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    h.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    h.insert(header::X_FRAME_OPTIONS, "DENY".parse().unwrap());
    h.insert(header::VARY, "Origin".parse().unwrap());
    if let Some(origin) = origin {
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        h.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            "POST".parse().unwrap(),
        );
        h.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            "Authorization, Content-Type".parse().unwrap(),
        );
    }
    response
}

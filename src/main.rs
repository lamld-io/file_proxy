use axum::{
    body::Body,
    extract::{OriginalUri, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use reqwest::Client;
use std::{env, net::SocketAddr, path::PathBuf, sync::Arc};
use tokio::fs;
use uuid::Uuid;

#[derive(Clone)]
struct AppState {
    client: Client,
    base_url: String,
    temp_dir: Arc<PathBuf>,
}

#[tokio::main]
async fn main() {
    let temp_dir = PathBuf::from("tmp_downloads");
    if let Err(err) = fs::create_dir_all(&temp_dir).await {
        eprintln!("Cannot create temp directory: {err}");
        return;
    }

    let base_url = env::var("BASE_URL").unwrap_or_else(|_| "https://203.113.174.119:30908".to_string());

    let client = match Client::builder().danger_accept_invalid_certs(true).build() {
        Ok(client) => client,
        Err(err) => {
            eprintln!("Cannot build HTTP client: {err}");
            return;
        }
    };

    let state = AppState {
        client,
        base_url,
        temp_dir: Arc::new(temp_dir),
    };

    let app = Router::new()
        .route("/{*path}", get(proxy_file))
        .with_state(state);

    let port = env::var("PORT")
        .ok()
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(3000);
    let addr = SocketAddr::from(([0, 0, 0, 0], port));

    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(listener) => listener,
        Err(err) => {
            eprintln!("Failed to bind {addr}: {err}");
            eprintln!("Try another port, for example: PORT=3001 cargo run");
            return;
        }
    };

    println!("Server running on http://{addr}");

    if let Err(err) = axum::serve(listener, app).await {
        eprintln!("Server error: {err}");
    }
}

async fn proxy_file(OriginalUri(uri): OriginalUri, State(state): State<AppState>) -> Response {
    let path_only = uri.path().trim_start_matches('/');
    if path_only.is_empty() {
        return (StatusCode::BAD_REQUEST, "Missing file path").into_response();
    }

    let path_and_query = uri
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or(uri.path());
    let upstream_url = format!("{}{}", state.base_url.trim_end_matches('/'), path_and_query);

    let upstream_resp = match state.client.get(&upstream_url).send().await {
        Ok(resp) => resp,
        Err(err) => {
            return (
                StatusCode::BAD_GATEWAY,
                format!("Cannot download file from upstream: {err}"),
            )
                .into_response();
        }
    };

    if !upstream_resp.status().is_success() {
        return (
            StatusCode::BAD_GATEWAY,
            format!("Upstream returned status {}", upstream_resp.status()),
        )
            .into_response();
    }

    let content_type = upstream_resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "application/octet-stream".to_string());

    let bytes = match upstream_resp.bytes().await {
        Ok(data) => data,
        Err(err) => {
            return (
                StatusCode::BAD_GATEWAY,
                format!("Cannot read downloaded file: {err}"),
            )
                .into_response();
        }
    };

    let temp_file_path = state
        .temp_dir
        .join(format!("{}-{}", Uuid::new_v4(), sanitize_filename(path_only)));

    if let Err(err) = fs::write(&temp_file_path, &bytes).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Cannot save temp file: {err}"),
        )
            .into_response();
    }

    let file_data = match fs::read(&temp_file_path).await {
        Ok(data) => data,
        Err(err) => {
            let _ = fs::remove_file(&temp_file_path).await;
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Cannot read temp file: {err}"),
            )
                .into_response();
        }
    };

    if let Err(err) = fs::remove_file(&temp_file_path).await {
        eprintln!("Cannot delete temp file {}: {err}", temp_file_path.display());
    }

    let mut headers = HeaderMap::new();
    if let Ok(v) = HeaderValue::from_str(&content_type) {
        headers.insert(axum::http::header::CONTENT_TYPE, v);
    }

    (StatusCode::OK, headers, Body::from(file_data)).into_response()
}

fn sanitize_filename(path: &str) -> String {
    path.replace(['/', '\\'], "_")
}

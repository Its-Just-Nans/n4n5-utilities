//! Server
use std::io;
use std::{net::SocketAddr, path::PathBuf};
use std::{net::UdpSocket, sync::Arc};

use axum::response::Html;
use axum::{
    Router,
    extract::DefaultBodyLimit,
    http::{HeaderValue, Method},
    routing::{get, post},
};
use tokio::fs::create_dir_all;
use tower_http::cors::{Any, CorsLayer};

use crate::ocr::ocr;

/// Upload dir
const UPLOAD_DIR: &str = "data";
/// Port for server
const PORT: u16 = 8000;

/// Server state
#[derive(Clone)]
pub(crate) struct AppState {
    /// Upload dir
    pub(crate) upload_dir: PathBuf,
    /// out file
    pub(crate) out_file: Option<PathBuf>,
}

/// main share function
/// # Errors
/// Return error if the server fails
pub async fn cli_main() -> std::io::Result<()> {
    let state = Arc::new(AppState {
        upload_dir: PathBuf::from(UPLOAD_DIR),
        out_file: Some(PathBuf::from("ocr_out.txt")),
    });
    if !state.upload_dir.exists()
        && let Err(e) = create_dir_all(&state.upload_dir).await
    {
        return Err(io::Error::other(format!(
            "Cannot create upload directory {}: {e}",
            state.upload_dir.display()
        )));
    }

    let allowed = [HeaderValue::from_static("https://n4n5.dev")];

    let cors = CorsLayer::new()
        .allow_origin(allowed)
        .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
        .allow_headers(Any);

    let app = Router::new()
        .route("/", get(index))
        .route("/ocr", post(ocr))
        .layer(DefaultBodyLimit::max(128 * 1024 * 1024)) // 128Mib
        .layer(cors)
        .with_state(state);

    let addr = format!("0.0.0.0:{PORT}");

    println!("==================================================");
    println!(" OCR Server");
    println!("==================================================");
    println!("Localhost : http://localhost:{PORT}");
    println!("Loopback  : http://127.0.0.1:{PORT}");
    println!("LAN       : http://{}:{PORT}", local_ip()?);
    println!("==================================================");

    let listener = tokio::net::TcpListener::bind(addr).await?;

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}

/// Get the local ip
/// # Errors
/// Return errors if cannot connect
pub(crate) fn local_ip() -> std::io::Result<String> {
    let sock = UdpSocket::bind("0.0.0.0:0")?;
    sock.connect("8.8.8.8:80")?;
    let ip = sock.local_addr()?.ip().to_string();
    Ok(ip)
}

/// INDEX template
pub(crate) fn fill_template(content: &str) -> String {
    format!(
        r#"
<!DOCTYPE html>
<html>
    <head>
    <meta charset="utf-8">
    <title>Upload Server</title>
    <meta name="viewport" content="width=device-width, initial-scale=1.0">
    <style>
        body {{ font-family: Arial; background:#f3f3f3; margin:40px; }}
        .container {{ max-width:700px; margin:auto; background:white; padding:20px; border-radius:10px; }}
        .drop {{ border:3px dashed #888; padding:40px; text-align:center; margin:20px 0; }}
    </style>
    </head>
    <body>
        <div class="container">
            <h2>📁 OCR Server - uses HTTP (without S)</h2>
            <form action="/ocr" method="post" enctype="multipart/form-data">
                <div class="drop">
                    <input type="file" name="file" multiple>
                </div>
                <button type="submit">Upload</button>
            </form>
            {content}
        </div>
    </body>
    </html>
"#
    )
}

/// Show the index
pub(crate) async fn index() -> Html<String> {
    Html(fill_template(""))
}

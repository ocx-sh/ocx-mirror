// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Loopback HTTP server shared by the cargo source tests.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use ocx_mirror_test_support::install_crypto_provider;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

/// Every request head the server received, in order.
pub type Recorder = Arc<Mutex<Vec<String>>>;

pub fn http(status: &str, extra_headers: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 {status}\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out
}

pub fn ok(body: &str) -> Vec<u8> {
    http("200 OK", "", body.as_bytes())
}

/// Serve `respond(path)` to every request, recording each request head.
pub async fn serve_with(respond: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static) -> (Url, Recorder) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let recorder: Recorder = Arc::default();
    let seen = recorder.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let mut head = [0u8; 4096];
            let read = socket.read(&mut head).await.unwrap_or(0);
            let request = String::from_utf8_lossy(&head[..read]).into_owned();
            let path = request.split_whitespace().nth(1).unwrap_or("").to_owned();
            let response = respond(&path);
            seen.lock().unwrap().push(request);
            // The client may hang up early on an oversize declaration.
            let _ = socket.write_all(&response).await;
            let _ = socket.shutdown().await;
        }
    });
    (Url::parse(&format!("http://{addr}")).unwrap(), recorder)
}

/// Loopback server answering `routes` by request path; anything else is 404.
pub async fn serve(routes: Vec<(&'static str, Vec<u8>)>) -> Url {
    let routes: HashMap<&'static str, Vec<u8>> = routes.into_iter().collect();
    serve_with(move |path| {
        routes
            .get(path)
            .cloned()
            .unwrap_or_else(|| http("404 Not Found", "", b""))
    })
    .await
    .0
}

/// Loopback server answering every request with `raw` verbatim.
pub async fn serve_raw(raw: Vec<u8>) -> Url {
    serve_with(move |_| raw.clone()).await.0
}

/// A redirect-refusing client, as the floored client is.
pub fn client() -> reqwest::Client {
    install_crypto_provider();
    ocx_mirror_http::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

use super::*;
use crate::cargo::test_server::{client, serve_raw};

async fn get(raw: Vec<u8>) -> reqwest::Response {
    let base = serve_raw(raw).await;
    client().get(base).send().await.unwrap()
}

#[tokio::test]
async fn within_the_cap_is_returned() {
    let mut response = get(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n0123456789".to_vec()).await;
    assert_eq!(read(&mut response, "x", 16).await.unwrap(), b"0123456789");
}

#[tokio::test]
async fn declared_overflow_is_too_large() {
    let mut response = get(b"HTTP/1.1 200 OK\r\nContent-Length: 40\r\nConnection: close\r\n\r\n".to_vec()).await;
    assert!(matches!(
        read(&mut response, "x", 16).await,
        Err(BodyError::TooLarge(_))
    ));
}

#[tokio::test]
async fn streamed_overflow_is_still_too_large() {
    let mut raw = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec();
    raw.extend_from_slice(&[b'a'; 40]);
    let mut response = get(raw).await;
    assert!(matches!(
        read(&mut response, "x", 16).await,
        Err(BodyError::TooLarge(_))
    ));
}

#[tokio::test]
async fn a_cut_body_is_a_failure_not_too_large() {
    let mut response = get(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nabc".to_vec()).await;
    assert!(matches!(read(&mut response, "x", 16).await, Err(BodyError::Failed(_))));
}

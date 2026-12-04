// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The capped body read shared by discovery and the `.crate` fetch, with an
//! over-cap refusal told apart from a read failure.

/// Why a capped read gave nothing.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum BodyError {
    /// The body is, or declares itself, over the cap.
    TooLarge(String),
    /// A chunk could not be read (connection cut, timeout).
    Failed(String),
}

/// Read `response` through `ocx_mirror_http::read_capped`, which reports an
/// over-cap body (declared or streamed) as its own error variant.
pub(super) async fn read(response: &mut reqwest::Response, label: &str, cap: usize) -> Result<Vec<u8>, BodyError> {
    ocx_mirror_http::read_capped(response, label, cap)
        .await
        .map_err(|error| match error {
            ocx_mirror_http::HttpError::TooLarge(message) => BodyError::TooLarge(message),
            other => BodyError::Failed(other.to_string()),
        })
}

#[cfg(test)]
#[path = "body/tests.rs"]
mod tests;

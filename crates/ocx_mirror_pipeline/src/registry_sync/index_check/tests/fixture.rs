// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! A catalog signed at test time with a throwaway P-256 key, the way
//! `ocx index sign --key` signs one. No key is committed or written to disk:
//! every test generates its own and it dies with the test.

use std::sync::Arc;

use chrono::{DateTime, SecondsFormat, Utc};
use ocx_sign::detached::{INDEX_CATALOG_PREDICATE_TYPE, SigningEndpoints, sign_statement};
use ocx_sign::sign::key_backend::PemKeyBackend;
use ocx_sign::sign::key_signer::KeySigner;
use ocx_trust::key_ref::KeyBackendKind;
use sigstore::crypto::SigningScheme;

/// The registry the signed predicate names, and the one the test sources are on.
pub const REGISTRY: &str = "localhost:5001";

/// The digest `package()` lists in every fixture catalog.
pub const ROOT_DIGEST: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";

/// A freshly generated signing key.
pub struct Key {
    backend: Arc<PemKeyBackend>,
    public_pem: String,
}

impl Key {
    pub fn generate() -> Self {
        // Not a secret: the password protects a key that exists for one test.
        let password = b"throwaway";
        let pair = SigningScheme::ECDSA_P256_SHA256_ASN1
            .create_signer()
            .and_then(|signer| signer.to_sigstore_keypair())
            .expect("a P-256 key pair generates");
        let private = pair
            .private_key_to_encrypted_pem(password)
            .expect("the private key encrypts");
        let public_pem = pair.public_key_to_pem().expect("the public key encodes");
        let backend = PemKeyBackend::from_encrypted_pem(private.as_bytes(), password, KeyBackendKind::File)
            .expect("the key loads back");
        Self {
            backend: Arc::new(backend),
            public_pem,
        }
    }

    /// This key as a one-entry `index_publishers` list.
    pub fn publishers(&self) -> serde_json::Value {
        serde_json::json!([{ "kind": "key", "key_pem": self.public_pem }])
    }

    /// The detached signature bundle over `catalog` for `registry`.
    pub async fn sign(&self, catalog: &[u8], registry: &str) -> Vec<u8> {
        let fulcio = url::Url::parse("https://fulcio.example").expect("a url");
        let rekor = url::Url::parse("https://rekor.example").expect("a url");
        let endpoints = SigningEndpoints {
            fulcio_url: &fulcio,
            rekor_url: &rekor,
            token: None,
            trusted_hosts: &[],
        };
        sign_statement(
            catalog,
            "c/index.json",
            INDEX_CATALOG_PREDICATE_TYPE,
            &serde_json::json!({ "registry": registry }),
            &KeySigner::new(self.backend.clone(), None),
            &endpoints,
        )
        .await
        .expect("a key signer signs")
        .bundle
    }
}

/// A catalog listing one package, expiring at `expires`.
pub fn catalog(expires: DateTime<Utc>) -> Vec<u8> {
    format!(
        r#"{{"format_version":1,"packages":{{"ns/pkg":"{ROOT_DIGEST}"}},"expires_at":"{}"}}"#,
        expires.to_rfc3339_opts(SecondsFormat::Secs, true)
    )
    .into_bytes()
}

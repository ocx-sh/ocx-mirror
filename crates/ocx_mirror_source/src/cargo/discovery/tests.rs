// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Discovery rows of the cargo design test map: discovery x2 and `dl`.

use super::*;
use crate::cargo::test_server::{client, http, ok, serve};

const CKSUM: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn line(vers: &str, cksum: &str) -> String {
    format!(r#"{{"name":"foo","vers":"{vers}","cksum":"{cksum}","features":{{}},"yanked":false}}"#)
}

const CONFIG: &str = r#"{"dl":"https://dl.example/{crate}/{version}/{sha256-checksum}"}"#;

async fn discover(config: Vec<u8>, index_file: Vec<u8>) -> Result<Vec<CrateVersion>, CargoSourceError> {
    let index = serve(vec![("/config.json", config), ("/3/f/foo", index_file)]).await;
    list_versions(&client(), &index, &CrateName::try_from("foo").unwrap()).await
}

#[test]
fn prefix_rule_covers_each_name_length() {
    assert_eq!(prefix("a"), "1");
    assert_eq!(prefix("ab"), "2");
    assert_eq!(prefix("abc"), "3/a");
    assert_eq!(prefix("abcd"), "ab/cd");
    assert_eq!(prefix("ripgrep"), "ri/pg");
}

#[tokio::test]
async fn discovery_refuses_malformed_index_data_with_malformed() {
    let bad_files = [
        "not json at all".to_owned(),
        line("1.0.0", CKSUM).replace(r#""name":"foo""#, r#""name":"bar""#),
        line("one.two", CKSUM),
        line("1.0.0", &CKSUM[..63]),
        format!("{}\n{}", line("1.0.0", CKSUM), line("1.0.0", CKSUM)),
        // One good line does not excuse a bad one after it.
        format!("{}\ngarbage", line("1.0.0", CKSUM)),
    ];
    for file in bad_files {
        let result = discover(ok(CONFIG), ok(&file)).await;
        assert!(
            matches!(result, Err(CargoSourceError::Malformed(_))),
            "{file}: {result:?}"
        );
    }
}

#[tokio::test]
async fn discovery_accepts_a_wrong_case_name_and_drops_yanked_and_merges_features2() {
    let file = [
        r#"{"name":"FOO","vers":"1.0.0","cksum":"CKSUM","features":{"a":["x"]},"features2":{"a":["dep:y"],"b":[]}}"#
            .replace("CKSUM", CKSUM),
        line("1.1.0", CKSUM).replace(r#""yanked":false"#, r#""yanked":true"#),
        line("2.0.0-rc.1", CKSUM),
    ]
    .join("\n");
    let versions = discover(ok(CONFIG), ok(&file)).await.unwrap();
    let listed: Vec<String> = versions.iter().map(|v| v.version.to_string()).collect();
    assert_eq!(listed, ["1.0.0", "2.0.0-rc.1"]);
    assert_eq!(versions[0].features["a"], ["x", "dep:y"]);
    assert!(versions[0].features.contains_key("b"));
    assert_eq!(versions[0].cksum, CKSUM);
}

#[tokio::test]
async fn discovery_classifies_transport_outcomes() {
    let good_file = ok(&line("1.0.0", CKSUM));

    let config_missing = discover(http("404 Not Found", "", b""), good_file.clone()).await;
    assert!(
        matches!(config_missing, Err(CargoSourceError::NotFound(_))),
        "{config_missing:?}"
    );

    let no_dl = discover(ok(r#"{"api":"x"}"#), good_file.clone()).await;
    assert!(matches!(no_dl, Err(CargoSourceError::Malformed(_))), "{no_dl:?}");

    let file_missing = discover(ok(CONFIG), http("404 Not Found", "", b"")).await;
    assert!(
        matches!(file_missing, Err(CargoSourceError::NotFound(_))),
        "{file_missing:?}"
    );

    for status in ["503 Service Unavailable", "401 Unauthorized"] {
        let result = discover(ok(CONFIG), http(status, "", b"")).await;
        assert!(
            matches!(result, Err(CargoSourceError::Unavailable(_))),
            "{status}: {result:?}"
        );
    }

    let oversize = discover(ok(CONFIG), http("200 OK", "", &vec![b'x'; 9 * 1024 * 1024])).await;
    assert!(
        matches!(oversize, Err(CargoSourceError::IndexTooLarge(_))),
        "{oversize:?}"
    );

    let redirect = discover(
        ok(CONFIG),
        http("302 Found", "Location: https://evil.example/foo\r\n", b""),
    )
    .await;
    assert_eq!(
        redirect,
        Err(CargoSourceError::Redirect {
            host: "evil.example".to_owned()
        })
    );
}

fn render(dl: &str) -> Result<Url, CargoSourceError> {
    render_dl(
        dl,
        &CrateName::try_from("Foo").unwrap(),
        &semver::Version::parse("1.2.3").unwrap(),
        CKSUM,
    )
}

#[test]
fn dl_template_substitutes_every_marker() {
    let url = render("https://h.example/{prefix}/{lowerprefix}/{crate}/{version}/{sha256-checksum}").unwrap();
    assert_eq!(url.as_str(), format!("https://h.example/3/F/3/f/Foo/1.2.3/{CKSUM}"));
}

#[test]
fn dl_without_markers_appends_the_cargo_default_path() {
    for dl in ["https://h.example/api/v1/crates", "https://h.example/api/v1/crates/"] {
        assert_eq!(
            render(dl).unwrap().as_str(),
            "https://h.example/api/v1/crates/Foo/1.2.3/download"
        );
    }
}

#[test]
fn dl_refuses_http_and_userinfo() {
    for dl in [
        "http://h.example/{crate}",
        "https://u@h.example/{crate}",
        "https://u:p@h.example/{crate}",
        "ftp://h/x",
    ] {
        assert!(matches!(render(dl), Err(CargoSourceError::Malformed(_))), "{dl}");
    }
}

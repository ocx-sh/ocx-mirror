// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! Exit-code classification for `source.type: cargo` failures.
//!
//! Beside [`MirrorError`] so the source crate never names it
//! (adr_bazel_crate_split.md § C1).

use ocx_mirror_source::cargo::CargoSourceError;

use super::MirrorError;

/// "Absent or malformed" is data (`CargoError`, 65); "unknown" is availability
/// (`SourceError`, 69), the `PypiError` / `SourceError` split.
pub fn classify_error(err: &CargoSourceError) -> MirrorError {
    let msg = err.to_string();
    match err {
        CargoSourceError::Invalid { .. }
        | CargoSourceError::NotFound(_)
        | CargoSourceError::Malformed(_)
        // 65 here; `prepare` overrides a mismatch to 1 (C7 of `adr_cargo_source_kind.md`: the plan trusted a digest the bytes no longer match).
        | CargoSourceError::ChecksumMismatch(_)
        | CargoSourceError::CrateTooLarge(_) => MirrorError::CargoError(msg),
        CargoSourceError::IndexTooLarge(_) | CargoSourceError::Redirect { .. } | CargoSourceError::Unavailable(_) => {
            MirrorError::SourceError(msg)
        }
    }
}

#[cfg(test)]
mod tests {
    use ocx_exit::ExitCode;

    use super::*;

    #[test]
    fn every_variant_maps_to_its_c7_exit_code() {
        let data = [
            CargoSourceError::Invalid {
                what: "crate name",
                value: "-x".into(),
                reason: "bad",
            },
            CargoSourceError::NotFound("index".into()),
            CargoSourceError::Malformed("bad line".into()),
            CargoSourceError::ChecksumMismatch("cksum".into()),
            CargoSourceError::CrateTooLarge("50 MiB".into()),
        ];
        for e in data {
            let m = classify_error(&e);
            assert!(matches!(m, MirrorError::CargoError(_)), "{e:?}");
            assert_eq!(m.kind_exit_code(), ExitCode::DataError, "{e:?}");
        }
        let unavailable = [
            CargoSourceError::IndexTooLarge("8 MiB".into()),
            CargoSourceError::Redirect { host: "evil".into() },
            CargoSourceError::Unavailable("503".into()),
        ];
        for e in unavailable {
            let m = classify_error(&e);
            assert!(matches!(m, MirrorError::SourceError(_)), "{e:?}");
            assert_eq!(m.kind_exit_code(), ExitCode::Unavailable, "{e:?}");
        }
    }

    #[test]
    fn message_carries_the_source_text() {
        let m = classify_error(&CargoSourceError::Redirect {
            host: "evil.example".into(),
        });
        assert!(m.to_string().contains("evil.example"), "{m}");
    }
}

// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The shared log relay (`adr_build_legs.md`, "Shared parts of C5").

use super::*;

#[test]
fn stdout_carriage_return_cannot_start_a_workflow_command() {
    assert_eq!(prefix_line("cargo", b"a\r::add-mask::x"), "cargo| a::add-mask::x");
}

#[test]
fn stderr_escape_byte_is_removed() {
    assert_eq!(prefix_line("cargo", b"\x1b[31mred"), "cargo| [31mred");
}

#[test]
fn every_control_class_is_removed() {
    let raw = "a\u{0}b\u{7}c\u{7f}d\u{80}e\u{9f}f\tg".as_bytes();
    assert_eq!(sanitize_line(raw), "abcdefg");
}

#[test]
fn invalid_utf8_is_replaced_lossily() {
    assert_eq!(sanitize_line(b"a\xffb"), "a\u{fffd}b");
}

#[test]
fn printable_non_ascii_survives() {
    assert_eq!(sanitize_line("größe ✓".as_bytes()), "größe ✓");
}

#[test]
fn tail_keeps_last_forty_lines_oldest_first() {
    let mut tail = TailBuffer::new();
    for i in 0..45 {
        tail.push(prefix_line("build", format!("line {i}").as_bytes()));
    }
    let rendered = tail.render();
    let lines: Vec<&str> = rendered.split('\n').collect();
    assert_eq!(lines.len(), TAIL_LINES);
    assert_eq!(lines[0], "build| line 5");
    assert_eq!(lines[39], "build| line 44");
}

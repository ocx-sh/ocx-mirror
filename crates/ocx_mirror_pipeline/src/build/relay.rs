// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The OCX Authors

//! The log relay shared by every build kind (`adr_build_legs.md`, "Shared
//! parts of C5"): a child's stdout and stderr are streamed line by line, filtered so
//! no relayed line can start a CI workflow command (CWE-117), prefixed
//! `<tool>| `, with the last [`TAIL_LINES`] lines kept for the error.

use std::collections::VecDeque;

/// Lines kept for the failure message.
pub const TAIL_LINES: usize = 40;

/// Replace invalid UTF-8 lossily, then remove `\r`, every other C0 control,
/// DEL and C1 (U+0080-U+009F). `raw` is one line without its `\n`.
pub fn sanitize_line(raw: &[u8]) -> String {
    // `char::is_control` is the Unicode `Cc` class: C0, DEL and C1.
    String::from_utf8_lossy(raw)
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

/// `<tool>| <sanitised line>`, the form both relayed and tailed.
pub fn prefix_line(tool: &str, raw: &[u8]) -> String {
    format!("{tool}| {}", sanitize_line(raw))
}

/// The last [`TAIL_LINES`] already-prefixed lines.
#[derive(Debug, Clone, Default)]
pub struct TailBuffer {
    lines: VecDeque<String>,
}

impl TailBuffer {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, line: String) {
        if self.lines.len() == TAIL_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }

    /// The kept lines, oldest first, joined by `\n`.
    pub fn render(&self) -> String {
        self.lines.iter().map(String::as_str).collect::<Vec<_>>().join("\n")
    }
}

#[cfg(test)]
#[path = "relay/tests.rs"]
mod tests;

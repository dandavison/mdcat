// Copyright Sebastian Wiesner <sebastian@swsnr.de>

// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Output sinks for rendered lines, optionally carrying OSC 1717 source-line metadata.

use std::io::{self, Write};

/// A writer that accepts optional 1-based source line numbers for rendered rows.
pub(crate) trait LineSink: Write {
    /// Set the 1-based source line for subsequent rendered content, or `None` for
    /// decorative rows (blank spacing, table rules, code-block padding) that carry no record.
    fn set_source_line(&mut self, line: Option<u32>);
}

/// Zero-overhead sink for plain rendering without line metadata.
pub(crate) struct PlainSink<'a, W: Write>(pub &'a mut W);

impl<W: Write> Write for PlainSink<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl<W: Write> LineSink for PlainSink<'_, W> {
    fn set_source_line(&mut self, _line: Option<u32>) {}
}

/// Sink that prefixes each non-blank content row with an OSC 1717 V1 context record.
pub(crate) struct Osc1717Sink<'a, W: Write> {
    inner: &'a mut W,
    file_path: &'a str,
    current_line: Option<u32>,
    row_line: Option<u32>,
    line_buf: Vec<u8>,
}

impl<'a, W: Write> Osc1717Sink<'a, W> {
    pub fn new(inner: &'a mut W, file_path: &'a str) -> Self {
        Self {
            inner,
            file_path,
            current_line: None,
            row_line: None,
            line_buf: Vec::new(),
        }
    }

    /// Emit the OSC 1717 V1 handshake on its own line.
    pub fn write_handshake(&mut self) -> io::Result<()> {
        self.inner.write_all(b"\x1b]1717;1\x1b\\\n")
    }

    fn flush_line(&mut self, trailing_newline: bool) -> io::Result<()> {
        if let Some(line) = self.row_line.take() {
            write!(self.inner, "\x1b]1717;1;c;{line};;{}\x1b\\", self.file_path)?;
        }
        self.inner.write_all(&self.line_buf)?;
        self.line_buf.clear();
        if trailing_newline {
            self.inner.write_all(b"\n")?;
        }
        Ok(())
    }

    /// Flush any trailing partial line without a newline.
    pub fn finish(&mut self) -> io::Result<()> {
        if !self.line_buf.is_empty() {
            self.flush_line(false)?;
        }
        Ok(())
    }
}

impl<W: Write> Write for Osc1717Sink<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        for &byte in buf {
            if byte == b'\n' {
                self.flush_line(true)?;
            } else {
                if self.row_line.is_none() && !byte.is_ascii_whitespace() {
                    self.row_line = self.current_line;
                }
                self.line_buf.push(byte);
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<W: Write> LineSink for Osc1717Sink<'_, W> {
    fn set_source_line(&mut self, line: Option<u32>) {
        self.current_line = line;
    }
}

/// Maps byte offsets in a markdown source string to 1-based line numbers.
pub(crate) struct LineIndex {
    /// Byte offset of each `\n` in the source.
    newlines: Vec<usize>,
}

impl LineIndex {
    pub fn new(source: &str) -> Self {
        let newlines = source
            .bytes()
            .enumerate()
            .filter_map(|(i, b)| (b == b'\n').then_some(i))
            .collect();
        Self { newlines }
    }

    /// 1-based line number containing `byte_offset`.
    pub fn line_of(&self, byte_offset: usize) -> u32 {
        (self.newlines.partition_point(|&nl| nl < byte_offset) + 1) as u32
    }
}

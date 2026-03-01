// Copyright 2018-2020 Sebastian Wiesner <sebastian@swsnr.de>

// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Tools for syntax highlighting.

use anstyle::{Ansi256Color, AnsiColor, Color, Effects, RgbColor};
use std::io::{Result, Write};
use syntect::highlighting::{FontStyle, Highlighter, Style, Theme};

/// Whether to map colours to ANSI or emit truecolor.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum SyntaxColorMode {
    /// Map Solarized accent RGB values to ANSI 16-colour palette; base colours
    /// become the terminal default. Unknown colours fall through to truecolor.
    SolarizedAnsi,
    /// Emit foreground as 24-bit RGB.
    Truecolor,
}

/// Create a [`Highlighter`] from a syntect theme.
pub fn make_highlighter(theme: &Theme) -> Highlighter<'_> {
    Highlighter::new(theme)
}

/// Whether `name` refers to a Solarized theme variant.
pub fn is_solarized(name: &str) -> bool {
    name.starts_with("Solarized")
}

/// Map a syntect foreground colour to an [`anstyle::Color`].
///
/// Handles the alpha channel convention used by syntect/bat themes:
///   - `alpha == 0`: terminal palette colour encoded in `r` (0-7 = standard
///     ANSI, 8-255 = extended 256-colour palette).
///   - `alpha == 1`: terminal default foreground (no colour escape).
///   - Otherwise: actual RGB or Solarized-mapped colour.
fn fg_color(fg: syntect::highlighting::Color, mode: SyntaxColorMode) -> Option<Color> {
    if fg.a == 0 {
        Some(match fg.r {
            0 => AnsiColor::Black.into(),
            1 => AnsiColor::Red.into(),
            2 => AnsiColor::Green.into(),
            3 => AnsiColor::Yellow.into(),
            4 => AnsiColor::Blue.into(),
            5 => AnsiColor::Magenta.into(),
            6 => AnsiColor::Cyan.into(),
            7 => AnsiColor::White.into(),
            n => Ansi256Color(n).into(),
        })
    } else if fg.a == 1 {
        None
    } else {
        match mode {
            SyntaxColorMode::SolarizedAnsi => solarized_fg(fg.r, fg.g, fg.b),
            SyntaxColorMode::Truecolor => Some(Color::Rgb(RgbColor(fg.r, fg.g, fg.b))),
        }
    }
}

/// Map Solarized RGB to ANSI 16 colours.
///
/// Base colours (which differ between Solarized light and dark) map to the
/// terminal default so that highlighting adapts to the user's colour scheme.
/// Accent colours (identical in light and dark) map to specific ANSI colours.
/// Unknown colours fall through to truecolor rather than panicking.
fn solarized_fg(r: u8, g: u8, b: u8) -> Option<Color> {
    match (r, g, b) {
        (0x00, 0x2b, 0x36)
        | (0x07, 0x36, 0x42)
        | (0x58, 0x6e, 0x75)
        | (0x65, 0x7b, 0x83)
        | (0x83, 0x94, 0x96)
        | (0x93, 0xa1, 0xa1)
        | (0xee, 0xe8, 0xd5)
        | (0xfd, 0xf6, 0xe3) => None,
        (0xb5, 0x89, 0x00) => Some(AnsiColor::Yellow.into()),
        (0xcb, 0x4b, 0x16) => Some(AnsiColor::BrightRed.into()),
        (0xdc, 0x32, 0x2f) => Some(AnsiColor::Red.into()),
        (0xd3, 0x36, 0x82) => Some(AnsiColor::Magenta.into()),
        (0x6c, 0x71, 0xc4) => Some(AnsiColor::BrightMagenta.into()),
        (0x26, 0x8b, 0xd2) => Some(AnsiColor::Blue.into()),
        (0x2a, 0xa1, 0x98) => Some(AnsiColor::Cyan.into()),
        (0x85, 0x99, 0x00) => Some(AnsiColor::Green.into()),
        _ => Some(Color::Rgb(RgbColor(r, g, b))),
    }
}

/// Write highlighted regions to `writer`.
///
/// Emits foreground colours and font effects (bold, italic, underline).
/// Syntect background colours are ignored; instead, if `bg` is provided it is
/// used as the background for all regions, with `\x1b[K` before each newline
/// to fill the line to the terminal edge.
pub fn write_highlighted<'a, W: Write, I: Iterator<Item = (Style, &'a str)>>(
    writer: &mut W,
    regions: I,
    mode: SyntaxColorMode,
    bg: Option<Color>,
) -> Result<()> {
    for (style, text) in regions {
        let color = fg_color(style.foreground, mode);
        let font = style.font_style;
        let effects = Effects::new()
            .set(Effects::BOLD, font.contains(FontStyle::BOLD))
            .set(Effects::ITALIC, font.contains(FontStyle::ITALIC))
            .set(Effects::UNDERLINE, font.contains(FontStyle::UNDERLINE));
        let ansi_style = anstyle::Style::new()
            .fg_color(color)
            .bg_color(bg)
            .effects(effects);

        let has_newline = text.ends_with('\n');
        let content = if has_newline {
            &text[..text.len() - 1]
        } else {
            text
        };
        if !content.is_empty() {
            write!(
                writer,
                "{}{}{}",
                ansi_style.render(),
                content,
                ansi_style.render_reset()
            )?;
        }
        if has_newline {
            if bg.is_some() {
                // Erase to end of line, filling with the current bg color.
                let bg_style = anstyle::Style::new().bg_color(bg);
                write!(
                    writer,
                    "{}\x1b[K{}",
                    bg_style.render(),
                    bg_style.render_reset()
                )?;
            }
            writeln!(writer)?;
        }
    }
    Ok(())
}

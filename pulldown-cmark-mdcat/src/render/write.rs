// Copyright 2020 Sebastian Wiesner <sebastian@swsnr.de>

// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::cmp::{max, min};
use std::io::{Result, Write};
use std::iter::zip;

use anstyle::{Color, Effects, Style};
use pulldown_cmark::{Alignment, CodeBlockKind, HeadingLevel};
use syntect::highlighting::HighlightState;
use syntect::parsing::{ParseState, ScopeStack};
use syntect::util::LinesWithEndings;
use textwrap::core::{display_width, Word};
use textwrap::WordSeparator;

use crate::references::*;
use crate::render::data::{CurrentLine, CurrentTable, LinkReferenceDefinition, TableRow};
use crate::render::highlighting::{is_solarized, make_highlighter, SyntaxColorMode};
use crate::render::line_sink::LineSink;
use crate::render::state::*;
use crate::terminal::capabilities::{MarkCapability, StyleCapability, TerminalCapabilities};
use crate::terminal::osc::{clear_link, set_link_url};
use crate::terminal::TerminalSize;
use crate::theme::CombineStyle;
use crate::Theme;
use crate::{CodeBlockWidth, Environment, Settings};

pub fn write_indent<W: Write>(writer: &mut W, level: u16) -> Result<()> {
    write!(writer, "{}", " ".repeat(level as usize))
}

pub fn write_styled<W: Write, S: AsRef<str>>(
    writer: &mut W,
    capabilities: &TerminalCapabilities,
    style: &Style,
    text: S,
) -> Result<()> {
    match capabilities.style {
        None => write!(writer, "{}", text.as_ref()),
        Some(StyleCapability::Ansi) => write!(
            writer,
            "{}{}{}",
            style.render(),
            text.as_ref(),
            style.render_reset()
        ),
    }
}

fn write_remaining_lines<W: Write>(
    writer: &mut W,
    capabilities: &TerminalCapabilities,
    style: &Style,
    indent: u16,
    mut buffer: String,
    next_lines: &[&[Word]],
    last_line: &[Word],
) -> Result<CurrentLine> {
    // Finish the previous line
    writeln!(writer)?;
    write_indent(writer, indent)?;
    // Now write all lines up to the last
    for line in next_lines {
        match line.split_last() {
            None => {
                // The line was empty, so there's nothing to do anymore.
            }
            Some((last, heads)) => {
                for word in heads {
                    buffer.push_str(word.word);
                    buffer.push_str(word.whitespace);
                }
                buffer.push_str(last.word);
                write_styled(writer, capabilities, style, &buffer)?;
                writeln!(writer)?;
                write_indent(writer, indent)?;
                buffer.clear();
            }
        };
    }

    // Now write the last line and keep track of its width
    match last_line.split_last() {
        None => {
            // The line was empty, so there's nothing to do anymore.
            Ok(CurrentLine::empty())
        }
        Some((last, heads)) => {
            for word in heads {
                buffer.push_str(word.word);
                buffer.push_str(word.whitespace);
            }
            buffer.push_str(last.word);
            write_styled(writer, capabilities, style, &buffer)?;
            Ok(CurrentLine {
                length: textwrap::core::display_width(&buffer) as u16,
                trailing_space: Some(last.whitespace.to_owned()),
            })
        }
    }
}

pub fn write_styled_and_wrapped<W: Write, S: AsRef<str>>(
    writer: &mut W,
    capabilities: &TerminalCapabilities,
    style: &Style,
    max_width: u16,
    indent: u16,
    current_line: CurrentLine,
    text: S,
) -> Result<CurrentLine> {
    let words = WordSeparator::UnicodeBreakProperties
        .find_words(text.as_ref())
        .collect::<Vec<_>>();
    match words.first() {
        // There were no words in the text so we just do nothing.
        None => Ok(current_line),
        Some(first_word) => {
            let current_width = current_line.length
                + indent
                + current_line
                    .trailing_space
                    .as_ref()
                    .map_or(0, |s| display_width(s.as_ref()) as u16);

            // If the current line is not empty and we can't even add the first first word of the text to it
            // then lets finish the line and start over.  If the current line is empty the word simply doesn't
            // fit into the terminal size so we must print it anyway.
            if 0 < current_line.length
                && max_width < current_width + display_width(first_word) as u16
            {
                writeln!(writer)?;
                write_indent(writer, indent)?;
                return write_styled_and_wrapped(
                    writer,
                    capabilities,
                    style,
                    max_width,
                    indent,
                    CurrentLine::empty(),
                    text,
                );
            }

            let widths = [
                // For the first line we need to subtract the length of the current line, and
                // the trailing space we need to add if we add more words to this line
                (max_width - current_width.min(max_width)) as f64,
                // For remaining lines we only need to account for the indent
                (max_width - indent) as f64,
            ];
            let lines = textwrap::wrap_algorithms::wrap_first_fit(&words, &widths);
            match lines.split_first() {
                None => {
                    // there was nothing to wrap so we continue as before
                    Ok(current_line)
                }
                Some((first_line, tails)) => {
                    let mut buffer = String::with_capacity(max_width as usize);

                    // Finish the current line
                    let new_current_line = match first_line.split_last() {
                        None => {
                            // The first line was empty, so there's nothing to do anymore.
                            current_line
                        }
                        Some((last, heads)) => {
                            if let Some(s) = current_line.trailing_space {
                                buffer.push_str(&s);
                            }
                            for word in heads {
                                buffer.push_str(word.word);
                                buffer.push_str(word.whitespace);
                            }
                            buffer.push_str(last.word);
                            let length =
                                current_line.length + textwrap::core::display_width(&buffer) as u16;
                            write_styled(writer, capabilities, style, &buffer)?;
                            buffer.clear();
                            CurrentLine {
                                length,
                                trailing_space: Some(last.whitespace.to_owned()),
                            }
                        }
                    };

                    // Now write the rest of the lines
                    match tails.split_last() {
                        None => {
                            // There are no more lines and we're done here.
                            //
                            // We arrive here when the text fragment we wrapped above was
                            // shorter than the max length of the current line, i.e. we're
                            // still continuing with the current line.
                            Ok(new_current_line)
                        }
                        Some((last_line, next_lines)) => write_remaining_lines(
                            writer,
                            capabilities,
                            style,
                            indent,
                            buffer,
                            next_lines,
                            last_line,
                        ),
                    }
                }
            }
        }
    }
}

pub fn write_mark<W: Write>(writer: &mut W, capabilities: &TerminalCapabilities) -> Result<()> {
    if let Some(mark) = capabilities.marks {
        match mark {
            MarkCapability::ITerm2(marks) => marks.set_mark(writer),
        }
    } else {
        Ok(())
    }
}

pub fn write_rule<W: Write>(
    writer: &mut W,
    capabilities: &TerminalCapabilities,
    theme: &Theme,
    length: u16,
) -> std::io::Result<()> {
    let rule = "\u{2550}".repeat(length as usize);
    write_styled(
        writer,
        capabilities,
        &Style::new().fg_color(Some(theme.rule_color)),
        rule,
    )
}

/// Write a blank line filled with the code block background color.
///
/// When `pad_to` is `Some(n)`, the line is padded to `n` characters with spaces.
/// When `None`, `\x1b[K` erases to the terminal edge.
pub fn write_code_block_bg_line<W: Write>(
    writer: &mut W,
    capabilities: &TerminalCapabilities,
    bg: Color,
    pad_to: Option<usize>,
) -> std::io::Result<()> {
    match capabilities.style {
        Some(StyleCapability::Ansi) => {
            let style = Style::new().bg_color(Some(bg));
            match pad_to {
                Some(width) => write!(
                    writer,
                    "{}{}{}",
                    style.render(),
                    " ".repeat(width),
                    style.render_reset()
                )?,
                None => write!(writer, "{}\x1b[K{}", style.render(), style.render_reset())?,
            }
        }
        None => {}
    }
    writeln!(writer)
}

/// Write styled code block content with background color.
///
/// When `pad_to` is `Some(n)`, content is right-padded with spaces to `n` characters.
/// When `None`, `\x1b[K` erases to the terminal edge.
pub fn write_code_block_text<W: Write>(
    writer: &mut W,
    capabilities: &TerminalCapabilities,
    style: &Style,
    bg: Color,
    text: &str,
    pad_to: Option<usize>,
) -> std::io::Result<()> {
    let has_newline = text.ends_with('\n');
    let content = if has_newline {
        &text[..text.len() - 1]
    } else {
        text
    };
    let style_with_bg = style.bg_color(Some(bg));
    match capabilities.style {
        Some(StyleCapability::Ansi) => match pad_to {
            Some(width) => {
                let padding = width.saturating_sub(display_width(content)) + 1;
                write!(
                    writer,
                    "{} {}{}{}",
                    style_with_bg.render(),
                    content,
                    " ".repeat(padding),
                    style_with_bg.render_reset()
                )?;
            }
            None => {
                write!(
                    writer,
                    "{} {}\x1b[K{}",
                    style_with_bg.render(),
                    content,
                    style_with_bg.render_reset()
                )?;
            }
        },
        None => write!(writer, "{content}")?,
    }
    if has_newline {
        writeln!(writer)?;
    }
    Ok(())
}

pub fn write_link_refs<W: Write>(
    writer: &mut W,
    environment: &Environment,
    capabilities: &TerminalCapabilities,
    links: Vec<LinkReferenceDefinition>,
) -> Result<()> {
    if !links.is_empty() {
        writeln!(writer)?;
        for link in links {
            write_styled(
                writer,
                capabilities,
                &link.style,
                format!("[{}]: ", link.index),
            )?;

            // If we can resolve the link try to write it as inline link to make the URL
            // clickable.  This mostly helps images inside inline links which we had to write as
            // reference links because we can't nest inline links.
            if let Some(url) = environment.resolve_reference(&link.target) {
                match &capabilities.style {
                    Some(StyleCapability::Ansi) => {
                        set_link_url(writer, url, &environment.hostname)?;
                        write_styled(writer, capabilities, &link.style, link.target)?;
                        clear_link(writer)?;
                    }
                    None => write_styled(writer, capabilities, &link.style, link.target)?,
                };
            } else {
                write_styled(writer, capabilities, &link.style, link.target)?;
            }

            if !link.title.is_empty() {
                write_styled(
                    writer,
                    capabilities,
                    &link.style,
                    format!(" {}", link.title),
                )?;
            }
            writeln!(writer)?;
        }
    };
    Ok(())
}

pub fn write_start_code_block<W: LineSink>(
    writer: &mut W,
    settings: &Settings,
    indent: u16,
    style: Style,
    block_kind: CodeBlockKind<'_>,
    opening_fence: Option<u32>,
) -> Result<StackedState> {
    if settings.code_block_width == CodeBlockWidth::Full {
        writer.set_source_line(opening_fence);
        write_indent(writer, indent)?;
        write_code_block_bg_line(
            writer,
            &settings.terminal_capabilities,
            settings.theme.code_block_background,
            None,
        )?;
        write_indent(writer, indent)?;
    }

    match (&settings.terminal_capabilities.style, block_kind) {
        (Some(StyleCapability::Ansi), CodeBlockKind::Fenced(name)) if !name.is_empty() => {
            match settings.syntax_set.find_syntax_by_token(&name) {
                None => Ok(LiteralBlockAttrs {
                    indent,
                    style: settings.theme.code_style.on_top_of(&style),
                }
                .into()),
                Some(syntax) => {
                    let highlighter = make_highlighter(&settings.syntax_theme);
                    let parse_state = ParseState::new(syntax);
                    let highlight_state = HighlightState::new(&highlighter, ScopeStack::new());
                    let color_mode =
                        if is_solarized(settings.syntax_theme.name.as_deref().unwrap_or("")) {
                            SyntaxColorMode::SolarizedAnsi
                        } else {
                            SyntaxColorMode::Truecolor
                        };
                    Ok(HighlightBlockAttrs {
                        indent,
                        highlight_state,
                        parse_state,
                        color_mode,
                    }
                    .into())
                }
            }
        }
        (_, _) => Ok(LiteralBlockAttrs {
            indent,
            style: settings.theme.code_style.on_top_of(&style),
        }
        .into()),
    }
}

pub fn start_heading(style: Style, level: HeadingLevel) -> StackedState {
    let style = heading_level_style(style, level);
    StackedState::Inline(InlineState::InlineBlock, InlineAttrs { style, indent: 0 })
}

fn heading_level_style(base: Style, level: HeadingLevel) -> Style {
    match level {
        HeadingLevel::H1 | HeadingLevel::H2 | HeadingLevel::H3 => base,
        HeadingLevel::H4 => {
            let effects = base.get_effects().set(Effects::BOLD, false);
            base.effects(effects)
        }
        HeadingLevel::H5 => Style::new().dimmed(),
        HeadingLevel::H6 => Style::new().dimmed().italic(),
    }
}

pub fn write_heading_rule<W: Write>(
    writer: &mut W,
    capabilities: &TerminalCapabilities,
    settings: &Settings,
    level: HeadingLevel,
    width: u16,
) -> Result<()> {
    let pattern = settings.heading_rules.rule(level);
    if !pattern.is_empty() {
        let rule = pattern.repeat(width as usize);
        write_styled(
            writer,
            capabilities,
            &Style::new().fg_color(Some(settings.theme.rule_color)),
            rule,
        )?;
        writeln!(writer)?;
    }
    Ok(())
}

/// The lines of each cell in a row, split at `<br>` but not yet wrapped.
fn cell_lines(row: &TableRow) -> Vec<Vec<String>> {
    row.cells
        .iter()
        .map(|cell| {
            cell.fragments
                .concat()
                .split('\n')
                .map(|line| line.trim().to_string())
                .collect()
        })
        .collect()
}

/// The widest line in each column.
fn natural_column_widths(rows: &[Vec<Vec<String>>]) -> Vec<usize> {
    let mut widths = vec![0; rows.first().map_or(0, Vec::len)];
    for row in rows {
        for (width, lines) in zip(&mut widths, row) {
            let widest = lines.iter().map(|l| display_width(l)).max().unwrap_or(0);
            *width = max(*width, widest);
        }
    }
    widths
}

/// Shrink column widths so that their sum fits in `available` columns.
///
/// Columns narrower than an equal share of the remaining space keep their natural width; the
/// space left over is shared equally between the wider columns, whose cells are then wrapped.
/// Every column keeps a width of at least 1, so a table with more columns than the terminal
/// can fit still overflows.
fn fit_column_widths(natural: &[usize], available: usize) -> Vec<usize> {
    if natural.iter().sum::<usize>() <= available {
        return natural.to_vec();
    }
    let mut widths = vec![None; natural.len()];
    let mut remaining = available;
    loop {
        let unfixed: Vec<usize> = (0..natural.len())
            .filter(|&i| widths[i].is_none())
            .collect();
        if unfixed.is_empty() {
            break;
        }
        let share = remaining / unfixed.len();
        let narrow: Vec<usize> = unfixed
            .iter()
            .copied()
            .filter(|&i| natural[i] <= share)
            .collect();
        if narrow.is_empty() {
            let extra = remaining % unfixed.len();
            for (n, &i) in unfixed.iter().enumerate() {
                widths[i] = Some(max(1, share + usize::from(n < extra)));
            }
            break;
        }
        for i in narrow {
            widths[i] = Some(natural[i]);
            remaining -= natural[i];
        }
    }
    widths.into_iter().map(|w| w.unwrap_or(1)).collect()
}

// TODO: Support themes for table rule.
fn write_table_rule<W: Write>(
    writer: &mut W,
    capabilities: &TerminalCapabilities,
    indent: u16,
    length: u16,
) -> Result<()> {
    write_indent(writer, indent)?;
    let rule = "\u{2500}".repeat(length.into());
    write_styled(writer, capabilities, &Style::new(), rule)?;
    writeln!(writer)
}

fn format_table_cell_line(content: &str, width: usize, alignment: Alignment) -> String {
    use Alignment::*;
    let padding = width.saturating_sub(display_width(content));
    let (left, right) = match alignment {
        Left | None => (0, padding),
        Center => (padding / 2, padding - padding / 2),
        Right => (padding, 0),
    };
    format!(" {}{}{} ", " ".repeat(left), content, " ".repeat(right))
}

/// Write a row of cells, wrapping each cell's lines to its column width.
fn write_table_row<W: LineSink>(
    writer: &mut W,
    capabilities: &TerminalCapabilities,
    style: &Style,
    indent: u16,
    cells: Vec<Vec<String>>,
    widths: &[usize],
    alignments: &[Alignment],
) -> Result<()> {
    let wrapped: Vec<Vec<String>> = zip(cells, widths)
        .map(|(lines, &width)| {
            lines
                .iter()
                .flat_map(|line| {
                    textwrap::wrap(line, width)
                        .into_iter()
                        .map(|l| l.into_owned())
                        .collect::<Vec<_>>()
                })
                .collect()
        })
        .collect();
    let height = wrapped.iter().map(Vec::len).max().unwrap_or(0);
    for i in 0..height {
        write_indent(writer, indent)?;
        for ((lines, &width), &alignment) in zip(zip(&wrapped, widths), alignments) {
            let line = lines.get(i).map_or("", String::as_str);
            write_styled(
                writer,
                capabilities,
                style,
                format_table_cell_line(line, width, alignment),
            )?;
        }
        writeln!(writer)?;
    }
    Ok(())
}

pub fn write_table<W: LineSink>(
    writer: &mut W,
    capabilities: &TerminalCapabilities,
    terminal_size: &TerminalSize,
    table: CurrentTable,
) -> Result<()> {
    let indent = table.indent;
    let head = table
        .head
        .as_ref()
        .map(|row| (row.source_line, cell_lines(row)));
    let rows: Vec<_> = table
        .rows
        .iter()
        .map(|row| (row.source_line, cell_lines(row)))
        .collect();
    let all_rows: Vec<Vec<Vec<String>>> = head
        .iter()
        .chain(&rows)
        .map(|(_, cells)| cells.clone())
        .collect();
    if all_rows.is_empty() {
        // There are no rows in the table, which should be impossible.
        return Ok(());
    }
    let natural = natural_column_widths(&all_rows);
    // We use two spaces for padding for each cell in format_table_cell_line.
    let available =
        usize::from(terminal_size.columns.saturating_sub(indent)).saturating_sub(2 * natural.len());
    let widths = fit_column_widths(&natural, available);
    let total_width: usize = widths.iter().sum();
    let rule_length = min(
        (total_width + 2 * widths.len())
            .try_into()
            .unwrap_or(u16::MAX),
        terminal_size.columns.saturating_sub(indent),
    );
    writer.set_source_line(None);
    write_table_rule(writer, capabilities, indent, rule_length)?;

    // Write the table head in bold if any.
    if let Some((source_line, cells)) = head {
        writer.set_source_line(source_line);
        write_table_row(
            writer,
            capabilities,
            &Style::new().bold(),
            indent,
            cells,
            &widths,
            &table.alignments,
        )?;
        writer.set_source_line(None);
        write_table_rule(writer, capabilities, indent, rule_length)?;
    }

    for (source_line, cells) in rows {
        writer.set_source_line(source_line);
        write_table_row(
            writer,
            capabilities,
            &Style::new(),
            indent,
            cells,
            &widths,
            &table.alignments,
        )?;
    }
    writer.set_source_line(None);
    write_table_rule(writer, capabilities, indent, rule_length)
}

/// Render buffered literal code block text with variable-width background.
pub fn write_variable_literal_block<W: LineSink>(
    writer: &mut W,
    capabilities: &TerminalCapabilities,
    style: &Style,
    bg: Color,
    indent: u16,
    chunks: &[(Option<u32>, String)],
    (opening_fence, closing_fence): (Option<u32>, Option<u32>),
) -> std::io::Result<()> {
    let max_width = chunks
        .iter()
        .flat_map(|(_, chunk)| LinesWithEndings::from(chunk))
        .map(|l| display_width(l.trim_end_matches('\n')))
        .max()
        .unwrap_or(0);
    writer.set_source_line(opening_fence);
    write_indent(writer, indent)?;
    write_code_block_bg_line(writer, capabilities, bg, Some(max_width + 2))?;
    for (chunk_line, chunk) in chunks {
        for (offset, line) in LinesWithEndings::from(chunk).enumerate() {
            writer.set_source_line(chunk_line.map(|l| l + offset as u32));
            write_indent(writer, indent)?;
            write_code_block_text(writer, capabilities, style, bg, line, Some(max_width))?;
        }
    }
    writer.set_source_line(closing_fence);
    write_indent(writer, indent)?;
    write_code_block_bg_line(writer, capabilities, bg, Some(max_width + 2))
}

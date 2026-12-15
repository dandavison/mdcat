// Copyright 2018-2020 Sebastian Wiesner <sebastian@swsnr.de>

// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Write markdown to TTYs.
//!
//! See [`push_tty`] for the main entry point.
//!
//! ## MSRV
//!
//! This library generally supports only the latest stable Rust version.
//!
//! ## Features
//!
//! - `default` enables `svg` and `image-processing`.
//!
//! - `svg` includes support for rendering SVG images to PNG for terminals which do not support SVG
//!   images natively.  This feature adds a dependency on `resvg`.
//!
//! - `image-processing` enables processing of pixel images before rendering.  This feature adds
//!   a dependency on `image`.  If disabled mdcat will not be able to render inline images on some
//!   terminals, or render images incorrectly or at wrong sizes on other terminals.
//!
//!   Do not disable this feature unless you are sure that you won't use inline images, or accept
//!   incomplete rendering of images.  Please do not report issues with inline images with this
//!   feature disabled.
//!
//!   This feature only exists to allow building with minimal dependencies for use cases where
//!   inline image support is not used or required.  Do not disable this feature unless you know
//!   you won't use inline images, or can accept buggy inline image rendering.
//!
//!   Please **do not report bugs** about inline image rendering with this feature disabled, unless
//!   the issue can also be reproduced if the feature is enabled.

#![deny(warnings, missing_docs, clippy::all)]
#![forbid(unsafe_code)]

use std::io::{Error, ErrorKind, Result, Write};
use std::ops::Range;
use std::path::Path;

use gethostname::gethostname;
use pulldown_cmark::{CodeBlockKind, CowStr, Event, HeadingLevel, MetadataBlockKind, Tag, TagEnd};
use syntect::highlighting::Theme as SyntectTheme;
use syntect::parsing::SyntaxSet;
use tracing::instrument;
use url::Url;

pub use crate::resources::ResourceUrlHandler;
pub use crate::terminal::capabilities::TerminalCapabilities;
pub use crate::terminal::{TerminalProgram, TerminalSize};
pub use crate::theme::Theme;

mod references;
pub mod resources;
pub mod terminal;
mod theme;

mod render;

/// How code block background width is determined.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CodeBlockWidth {
    /// Size background to the widest line in the code block.
    Variable,
    /// Extend background to the terminal edge.
    #[default]
    Full,
}

/// Underline strings for each heading level, repeated to terminal width.
///
/// An empty string means no underline for that level.
#[derive(Debug, Clone)]
pub struct HeadingRules {
    rules: [String; 6],
}

impl Default for HeadingRules {
    fn default() -> Self {
        Self {
            rules: [
                "═".into(),    // H1
                "━".into(),    // H2
                "─".into(),    // H3
                "╌".into(),    // H4
                String::new(), // H5
                String::new(), // H6
            ],
        }
    }
}

impl HeadingRules {
    /// Get the underline pattern for the given heading level.
    pub fn rule(&self, level: HeadingLevel) -> &str {
        &self.rules[level as usize - 1]
    }

    /// Set the underline pattern for the given heading level.
    pub fn set(&mut self, level: HeadingLevel, rule: String) {
        self.rules[level as usize - 1] = rule;
    }
}

/// Settings for markdown rendering.
#[derive(Debug)]
pub struct Settings<'a> {
    /// Capabilities of the terminal mdcat writes to.
    pub terminal_capabilities: TerminalCapabilities,
    /// The size of the terminal mdcat writes to.
    pub terminal_size: TerminalSize,
    /// Syntax set for syntax highlighting of code blocks.
    pub syntax_set: &'a SyntaxSet,
    /// Syntect theme for syntax highlighting of code blocks.
    pub syntax_theme: SyntectTheme,
    /// Colour theme for mdcat
    pub theme: Theme,
    /// Underline rules for heading levels.
    pub heading_rules: HeadingRules,
    /// How code block background width is determined.
    pub code_block_width: CodeBlockWidth,
    /// Number of spaces to replace each tab character with (0 = no expansion).
    pub tab_width: u8,
    /// Render soft line breaks (single newlines) as hard line breaks.
    pub hard_breaks: bool,
}

/// The environment to render markdown in.
#[derive(Debug)]
pub struct Environment {
    /// The base URL to resolve relative URLs with.
    pub base_url: Url,
    /// The local host name.
    pub hostname: String,
}

impl Environment {
    /// Create an environment for the local host with the given `base_url`.
    ///
    /// Take the local hostname from `gethostname`.
    pub fn for_localhost(base_url: Url) -> Result<Self> {
        gethostname()
            .into_string()
            .map_err(|raw| {
                Error::new(
                    ErrorKind::InvalidData,
                    format!("gethostname() returned invalid unicode data: {raw:?}"),
                )
            })
            .map(|hostname| Environment { base_url, hostname })
    }

    /// Create an environment for a local directory.
    ///
    /// Convert the directory to a directory URL, and obtain the hostname from `gethostname`.
    ///
    /// `base_dir` must be an absolute path; return an IO error with `ErrorKind::InvalidInput`
    /// otherwise.
    pub fn for_local_directory<P: AsRef<Path>>(base_dir: &P) -> Result<Self> {
        Url::from_directory_path(base_dir)
            .map_err(|_| {
                Error::new(
                    ErrorKind::InvalidInput,
                    format!(
                        "Base directory {} must be an absolute path",
                        base_dir.as_ref().display()
                    ),
                )
            })
            .and_then(Self::for_localhost)
    }
}

fn expand_tabs<'a>(text: CowStr<'a>, tab_width: u8) -> CowStr<'a> {
    if !text.contains('\t') {
        return text;
    }
    text.replace('\t', &" ".repeat(tab_width as usize)).into()
}

fn metadata_block_as_code_block(event: Event<'_>) -> Event<'_> {
    match event {
        Event::Start(Tag::MetadataBlock(kind)) => {
            let language = match kind {
                MetadataBlockKind::YamlStyle => "yaml",
                MetadataBlockKind::PlusesStyle => "toml",
            };
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(language.into())))
        }
        Event::End(TagEnd::MetadataBlock(_)) => Event::End(TagEnd::CodeBlock),
        other => other,
    }
}

/// For the start of a code block or metadata block, the source lines of its opening and closing
/// fences, as [`render::StateData::code_block_fences`] holds them. `text` is the block's source,
/// starting at byte `start`.
fn code_block_fences(
    event: &Event<'_>,
    text: &str,
    start: usize,
    index: &render::line_sink::LineIndex,
) -> Option<(Option<u32>, Option<u32>)> {
    let text = text.trim_end_matches(['\n', '\r']);
    let last_line = || index.line_of(start + text.len().saturating_sub(1));
    match event {
        Event::Start(Tag::CodeBlock(CodeBlockKind::Indented)) => Some((None, None)),
        Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_))) => {
            // A block that is never closed ends with its last line of code. A container's prefix
            // (a block quote's `>`) may precede the closing fence.
            let closing = text
                .rsplit_once('\n')
                .map(|(_, last)| last)
                .and_then(|last| {
                    let fence = last.trim_start_matches([' ', '\t', '>']).trim_end();
                    let char = fence.chars().next()?;
                    (matches!(char, '`' | '~')
                        && fence.len() >= 3
                        && fence.chars().all(|c| c == char))
                    .then(last_line)
                });
            Some((Some(index.line_of(start)), closing))
        }
        Event::Start(Tag::MetadataBlock(_)) => {
            Some((Some(index.line_of(start)), Some(last_line())))
        }
        _ => None,
    }
}

fn expand_event_tabs(event: Event<'_>, tab_width: u8) -> Event<'_> {
    match event {
        Event::Text(t) => Event::Text(expand_tabs(t, tab_width)),
        Event::Code(t) => Event::Code(expand_tabs(t, tab_width)),
        Event::Html(t) => Event::Html(expand_tabs(t, tab_width)),
        Event::InlineHtml(t) => Event::InlineHtml(expand_tabs(t, tab_width)),
        other => other,
    }
}

fn soft_break_as_hard_break(event: Event<'_>, hard_breaks: bool) -> Event<'_> {
    if hard_breaks && matches!(event, Event::SoftBreak) {
        Event::HardBreak
    } else {
        event
    }
}

/// Write markdown to a TTY.
///
/// Iterate over Markdown AST `events`, format each event for TTY output and
/// write the result to a `writer`, using the given `settings` and `environment`
/// for rendering and resource access.
///
/// `push_tty` tries to limit output to the given number of TTY `columns` but
/// does not guarantee that output stays within the column limit.
///
/// Metadata blocks, i.e. frontmatter, are rendered as code blocks.
#[instrument(level = "debug", skip_all, fields(environment.hostname = environment.hostname.as_str(), environment.base_url = &environment.base_url.as_str()))]
pub fn push_tty<'a, 'e, W, I>(
    settings: &Settings,
    environment: &Environment,
    resource_handler: &dyn ResourceUrlHandler,
    writer: &'a mut W,
    events: I,
) -> Result<()>
where
    I: Iterator<Item = Event<'e>>,
    W: Write,
{
    use render::line_sink::PlainSink;
    use render::*;
    let tab_width = settings.tab_width;
    let hard_breaks = settings.hard_breaks;
    let mut events = events
        .map(metadata_block_as_code_block)
        .map(|e| soft_break_as_hard_break(expand_event_tabs(e, tab_width), hard_breaks));
    let mut sink = PlainSink(writer);
    let StateAndData(final_state, final_data) = events.try_fold(
        StateAndData(State::default(), StateData::default()),
        |StateAndData(state, data), event| {
            write_event(
                &mut sink,
                settings,
                environment,
                &resource_handler,
                state,
                data,
                event,
                None,
            )
        },
    )?;
    finish(&mut sink, settings, environment, final_state, final_data)
}

/// Write markdown to a TTY with OSC 1717 V1 source-line metadata on each content row.
///
/// Emits the OSC 1717 V1 handshake on its own line, then prefixes each rendered content row with
/// `\x1b]1717;1;c;<line>;;<file_path>\x1b\\` using the 1-based source line of the markdown event
/// in `source`. A code block's padding rows carry the records of its fences, if it has them.
/// Blank separator lines and table borders carry no record.
#[instrument(level = "debug", skip_all, fields(environment.hostname = environment.hostname.as_str(), environment.base_url = &environment.base_url.as_str()))]
pub fn push_tty_with_line_metadata<'a, 'e, W, I>(
    settings: &Settings,
    environment: &Environment,
    resource_handler: &dyn ResourceUrlHandler,
    writer: &'a mut W,
    source: &str,
    file_path: &str,
    events: I,
) -> Result<()>
where
    I: Iterator<Item = (Event<'e>, Range<usize>)>,
    W: Write,
{
    use render::line_sink::{LineIndex, LineSink, Osc1717Sink};
    use render::*;
    let index = LineIndex::new(source);
    let tab_width = settings.tab_width;
    let hard_breaks = settings.hard_breaks;
    let mut sink = Osc1717Sink::new(writer, file_path);
    sink.write_handshake()?;
    let mut events = events.map(|(event, range)| {
        let fences = code_block_fences(&event, &source[range.clone()], range.start, &index);
        let event = soft_break_as_hard_break(
            expand_event_tabs(metadata_block_as_code_block(event), tab_width),
            hard_breaks,
        );
        let line = Some(index.line_of(range.start));
        (event, line, fences)
    });
    let StateAndData(final_state, final_data) = events.try_fold(
        StateAndData(State::default(), StateData::default()),
        |StateAndData(state, mut data), (event, line, fences)| {
            if let Some(fences) = fences {
                data.code_block_fences = fences;
            }
            sink.set_source_line(line);
            write_event(
                &mut sink,
                settings,
                environment,
                &resource_handler,
                state,
                data,
                event,
                line,
            )
        },
    )?;
    sink.set_source_line(None);
    finish(&mut sink, settings, environment, final_state, final_data)?;
    sink.finish()
}

#[cfg(test)]
mod tests {
    use pulldown_cmark::Parser;

    use crate::resources::NoopResourceHandler;

    use super::*;

    fn render_string(input: &str, settings: &Settings) -> Result<String> {
        let source = Parser::new(input);
        let mut sink = Vec::new();
        let env =
            Environment::for_local_directory(&std::env::current_dir().expect("Working directory"))?;
        push_tty(settings, &env, &NoopResourceHandler, &mut sink, source)?;
        Ok(String::from_utf8_lossy(&sink).into())
    }

    fn render_string_dumb(markup: &str) -> Result<String> {
        render_string(
            markup,
            &Settings {
                syntax_set: &SyntaxSet::default(),
                syntax_theme: SyntectTheme::default(),
                terminal_capabilities: TerminalProgram::Dumb.capabilities(),
                terminal_size: TerminalSize::default(),
                theme: Theme::default(),
                heading_rules: HeadingRules::default(),
                code_block_width: CodeBlockWidth::default(),
                tab_width: 8,
                hard_breaks: false,
            },
        )
    }

    mod layout {
        use super::render_string_dumb;
        use insta::{assert_snapshot, with_settings};

        #[test]
        #[allow(non_snake_case)]
        fn GH_49_format_no_colour_simple() {
            assert_eq!(
                render_string_dumb("_lorem_ **ipsum** dolor **sit** _amet_").unwrap(),
                "lorem ipsum dolor sit amet\n",
            )
        }

        #[test]
        fn begins_with_rule() {
            with_settings!({snapshot_path => "../../snapshots/lib"}, {
                assert_snapshot!(render_string_dumb("----").unwrap())
            })
        }

        #[test]
        fn begins_with_block_quote() {
            with_settings!({snapshot_path => "../../snapshots/lib"}, {
                assert_snapshot!(render_string_dumb("> Hello World").unwrap());
            })
        }

        #[test]
        fn rule_in_block_quote() {
            with_settings!({snapshot_path => "../../snapshots/lib"}, {
                assert_snapshot!(render_string_dumb(
                    "> Hello World

> ----"
                )
                .unwrap());
            })
        }

        #[test]
        fn heading_in_block_quote() {
            with_settings!({snapshot_path => "../../snapshots/lib"}, {
                assert_snapshot!(render_string_dumb(
                    "> Hello World

> # Hello World"
                )
                .unwrap())
            })
        }

        #[test]
        fn heading_levels() {
            with_settings!({snapshot_path => "../../snapshots/lib"}, {
                assert_snapshot!(render_string_dumb(
                    "
# First

## Second

### Third"
                )
                .unwrap())
            })
        }

        #[test]
        fn autolink_creates_no_reference() {
            assert_eq!(
                render_string_dumb("Hello <http://example.com>").unwrap(),
                "Hello http://example.com\n"
            )
        }

        #[test]
        fn flush_ref_links_before_toplevel_heading() {
            with_settings!({snapshot_path => "../../snapshots/lib"}, {
                assert_snapshot!(render_string_dumb(
                    "> Hello [World](http://example.com/world)

> # No refs before this headline

# But before this"
                )
                .unwrap())
            })
        }

        #[test]
        fn flush_ref_links_at_end() {
            with_settings!({snapshot_path => "../../snapshots/lib"}, {
                assert_snapshot!(render_string_dumb(
                    "Hello [World](http://example.com/world)

# Headline

Hello [Donald](http://example.com/Donald)"
                )
                .unwrap())
            })
        }
    }

    mod disabled_features {
        use insta::{assert_snapshot, with_settings};

        use super::render_string_dumb;

        #[test]
        #[allow(non_snake_case)]
        fn GH_155_do_not_choke_on_footnotes() {
            with_settings!({snapshot_path => "../../snapshots/lib"}, {
                assert_snapshot!(render_string_dumb(
                    "A footnote [^1]

[^1: We do not support footnotes."
                )
                .unwrap())
            })
        }
    }

    mod line_metadata {
        use pulldown_cmark::{Options, Parser};

        use super::*;

        fn render(markdown: &str, code_block_width: CodeBlockWidth) -> String {
            let syntax_set = two_face::syntax::extra_newlines();
            let settings = Settings {
                syntax_set: &syntax_set,
                syntax_theme: SyntectTheme::default(),
                terminal_capabilities: TerminalProgram::Ansi.capabilities(),
                terminal_size: TerminalSize::default(),
                theme: Theme::default(),
                heading_rules: HeadingRules::default(),
                code_block_width,
                tab_width: 8,
                hard_breaks: false,
            };
            let env = Environment::for_local_directory(&std::env::current_dir().unwrap()).unwrap();
            let mut sink = Vec::new();
            push_tty_with_line_metadata(
                &settings,
                &env,
                &NoopResourceHandler,
                &mut sink,
                markdown,
                "f.md",
                Parser::new_ext(markdown, Options::empty()).into_offset_iter(),
            )
            .unwrap();
            String::from_utf8(sink).unwrap()
        }

        /// The source line of each row that is not blank, or `None` for a row with no record.
        fn row_lines(rendered: &str) -> Vec<Option<u32>> {
            rendered
                .lines()
                .skip(1)
                .filter(|row| !row.is_empty())
                .map(|row| {
                    let rest = row.strip_prefix("\x1b]1717;1;c;")?;
                    rest[..rest.find(';')?].parse().ok()
                })
                .collect()
        }

        /// The padding rows above and below a fenced code block are where its fences are drawn,
        /// so they carry the records of the fence lines.
        #[test]
        fn a_fenced_code_blocks_padding_rows_carry_its_fence_lines() {
            for width in [CodeBlockWidth::Variable, CodeBlockWidth::Full] {
                for lang in ["d2", "rust"] {
                    let markdown = format!("before\n\n```{lang}\na\nb\n```\n\nafter\n");
                    assert_eq!(
                        row_lines(&render(&markdown, width)),
                        [Some(1), Some(3), Some(4), Some(5), Some(6), Some(8)],
                        "{width:?} {lang}: {:?}",
                        render(&markdown, width)
                    );
                }
            }
        }

        /// An indented code block has no fence lines, so its padding rows carry no record; nor
        /// does the row below a fenced block that is never closed.
        #[test]
        fn padding_rows_with_no_fence_line_carry_no_record() {
            for width in [CodeBlockWidth::Variable, CodeBlockWidth::Full] {
                let markdown = "before\n\n    a\n    b\n\nafter\n";
                assert_eq!(
                    row_lines(&render(markdown, width)),
                    [Some(1), None, Some(3), Some(4), None, Some(6)],
                    "{width:?}: {:?}",
                    render(markdown, width)
                );
                let markdown = "before\n\n```d2\na\n";
                assert_eq!(
                    row_lines(&render(markdown, width)),
                    [Some(1), Some(3), Some(4), None],
                    "{width:?}: {:?}",
                    render(markdown, width)
                );
            }
        }
    }
}

// Copyright 2020 Sebastian Wiesner <sebastian@swsnr.de>

// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Various tests for render.md.wrapping output.

#![deny(warnings, clippy::all)]

use insta::glob;
use pulldown_cmark::{Options, Parser};
use pulldown_cmark_mdcat::resources::NoopResourceHandler;
use pulldown_cmark_mdcat::terminal::{TerminalProgram, TerminalSize};
use pulldown_cmark_mdcat::{Environment, Settings, Theme};

fn render_to_string<S: AsRef<str>>(markdown: S, settings: &Settings) -> String {
    let parser = Parser::new_ext(
        markdown.as_ref(),
        Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES,
    );
    let mut sink = Vec::new();
    let env = Environment {
        hostname: "HOSTNAME".to_string(),
        ..Environment::for_local_directory(&std::env::current_dir().unwrap()).unwrap()
    };
    pulldown_cmark_mdcat::push_tty(settings, &env, &NoopResourceHandler, &mut sink, parser)
        .unwrap();
    String::from_utf8(sink).unwrap()
}

#[test]
fn lines_are_below_column_width_of_terminal() {
    glob!("markdown/wrapping/*.md", |markdown_file| {
        let markdown = std::fs::read_to_string(markdown_file).unwrap();
        let settings = Settings {
            terminal_capabilities: TerminalProgram::Ansi.capabilities(),
            terminal_size: TerminalSize::default(),
            theme: Theme::default(),
            syntax_set: &two_face::syntax::extra_newlines(),
            syntax_theme: syntect::highlighting::Theme::default(),
            heading_rules: pulldown_cmark_mdcat::HeadingRules::default(),
            code_block_width: pulldown_cmark_mdcat::CodeBlockWidth::default(),
            tab_width: 8,
            hard_breaks: false,
        };
        let rendered = render_to_string(markdown, &settings);
        for line in rendered.lines() {
            let width = textwrap::core::display_width(line);
            assert!(
                width <= 80,
                "line {} has length {} in test case {}",
                line,
                width,
                markdown_file
                    .with_extension("")
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
            );
        }
    });
}

#[test]
fn br_in_table_cell_starts_a_new_line_in_the_cell() {
    let settings = Settings {
        terminal_capabilities: TerminalProgram::Dumb.capabilities(),
        terminal_size: TerminalSize::default(),
        theme: Theme::default(),
        syntax_set: &two_face::syntax::extra_newlines(),
        syntax_theme: syntect::highlighting::Theme::default(),
        heading_rules: pulldown_cmark_mdcat::HeadingRules::default(),
        code_block_width: pulldown_cmark_mdcat::CodeBlockWidth::default(),
        tab_width: 8,
        hard_breaks: false,
    };
    let markdown = "| a | b |\n| --- | --- |\n| x<br>yy<br/>z | short |\n";
    let rendered = render_to_string(markdown, &settings);
    let lines: Vec<&str> = rendered.lines().map(str::trim_end).collect();
    assert!(
        lines.windows(3).any(|w| w == [" x   short", " yy", " z"]),
        "cell lines not rendered on separate lines:\n{rendered}"
    );
}

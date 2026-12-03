// Copyright 2018-2020 Sebastian Wiesner <sebastian@swsnr.de>

// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

#![deny(warnings, clippy::all)]
#![forbid(unsafe_code)]

//! Show CommonMark documents on TTYs.

use clap::{CommandFactory, Parser};
use clap_complete::generate;
use mdcat::{create_resource_handler, process_file};
use pulldown_cmark::HeadingLevel;
use pulldown_cmark_mdcat::terminal::{TerminalProgram, TerminalSize};
use pulldown_cmark_mdcat::{HeadingRules, Settings, Theme};
use tracing::{event, Level};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::EnvFilter;
use two_face::theme::LazyThemeSet;

use mdcat::args::Args;
use mdcat::output::Output;

fn main() {
    // Initialize curl for remote resources
    curl::init();

    // Setup tracing
    let filter = EnvFilter::builder()
        // Disable all logging by default, to avoid interfering with regular output at all cost.
        // tracing is a debugging tool here so we expect it to be enabled explicitly.
        .with_default_directive(LevelFilter::OFF.into())
        .with_env_var("MDCAT_LOG")
        .from_env_lossy();
    tracing_subscriber::fmt::Subscriber::builder()
        .pretty()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();

    let args = Args::parse().command;
    event!(target: "mdcat::main", Level::TRACE, ?args, "mdcat arguments");

    if let Some(shell) = args.completions {
        let binary = match args {
            mdcat::args::Command::Mdcat { .. } => "mdcat",
            mdcat::args::Command::Mdless { .. } => "mdless",
        };
        let mut command = Args::command();
        let subcommand = command.find_subcommand_mut(binary).unwrap();
        generate(shell, subcommand, binary, &mut std::io::stdout());
        std::process::exit(0);
    }

    let terminal = if args.no_colour {
        TerminalProgram::Dumb
    } else if args.paginate() || args.ansi_only {
        // A pager won't support any terminal-specific features
        TerminalProgram::Ansi
    } else {
        TerminalProgram::detect()
    };

    let theme_set: LazyThemeSet = two_face::theme::extra().into();

    if args.list_syntax_themes {
        let mut names: Vec<&str> = theme_set.theme_names().collect();
        names.sort();
        for name in names {
            println!("{name}");
        }
        std::process::exit(0);
    }

    if args.detect_and_exit {
        println!("Terminal: {terminal}");
    } else {
        // Enable Ansi color processing on Windows
        #[cfg(windows)]
        anstyle_query::windows::enable_ansi_colors();

        let terminal_size = TerminalSize::detect().unwrap_or_default();
        let terminal_size = if let Some(max_columns) = args.columns {
            terminal_size.with_max_columns(max_columns)
        } else {
            terminal_size
        };

        let default_syntax_theme = if args.dark {
            "Monokai Extended"
        } else {
            "InspiredGitHub"
        };
        let syntax_theme_name = args.syntax_theme.as_deref().unwrap_or(default_syntax_theme);
        let syntax_theme = match theme_set.get(syntax_theme_name) {
            Some(theme) => theme.clone(),
            None => {
                eprintln!(
                    "Error: unknown syntax theme '{syntax_theme_name}'. \
                     Use --list-syntax-themes to see available themes."
                );
                std::process::exit(1);
            }
        };

        let mut heading_rules = HeadingRules::default();
        for (level, opt) in [
            (HeadingLevel::H1, &args.h1),
            (HeadingLevel::H2, &args.h2),
            (HeadingLevel::H3, &args.h3),
            (HeadingLevel::H4, &args.h4),
            (HeadingLevel::H5, &args.h5),
            (HeadingLevel::H6, &args.h6),
        ] {
            if let Some(rule) = opt {
                heading_rules.set(level, rule.clone());
            }
        }

        let exit_code = match Output::new(args.paginate()) {
            Ok(mut output) => {
                let mut theme = if args.dark {
                    Theme::dark()
                } else {
                    Theme::light()
                };
                if let Some(ref color_str) = args.code_block_style {
                    match parse_color(color_str) {
                        Some(color) => theme.code_block_background = color,
                        None => {
                            eprintln!(
                                "Error: invalid color '{color_str}'. \
                                 Use a number 0-255 or #rrggbb."
                            );
                            std::process::exit(1);
                        }
                    }
                }
                let code_block_width = match args.code_block_width {
                    mdcat::args::CodeBlockWidth::Variable => {
                        pulldown_cmark_mdcat::CodeBlockWidth::Variable
                    }
                    mdcat::args::CodeBlockWidth::Full => pulldown_cmark_mdcat::CodeBlockWidth::Full,
                };
                let settings = Settings {
                    terminal_capabilities: terminal.capabilities(),
                    terminal_size,
                    syntax_set: &two_face::syntax::extra_newlines(),
                    syntax_theme,
                    theme,
                    heading_rules,
                    code_block_width,
                    tab_width: args.tabs,
                    hard_breaks: args.hard_breaks,
                };
                event!(
                    target: "mdcat::main",
                    Level::TRACE,
                    ?settings.terminal_size,
                    ?settings.terminal_capabilities,
                    "settings"
                );
                // TODO: Handle this error properly
                let resource_handler = create_resource_handler(args.resource_access()).unwrap();
                let osc1717 = mdcat::osc1717_v1_advertised();
                args.filenames
                    .iter()
                    .try_fold(0, |code, filename| {
                        process_file(
                            filename,
                            args.file_name.as_deref(),
                            osc1717,
                            &settings,
                            &resource_handler,
                            &mut output,
                        )
                        .map(|_| code)
                        .or_else(|error| {
                            eprintln!("Error: {filename}: {error}");
                            if args.fail_fast {
                                Err(error)
                            } else {
                                Ok(1)
                            }
                        })
                    })
                    .unwrap_or(1)
            }
            Err(error) => {
                eprintln!("Error: {error:#}");
                128
            }
        };
        event!(target: "mdcat::main", Level::TRACE, "Exiting with final exit code {}", exit_code);
        std::process::exit(exit_code);
    }
}

fn parse_color(s: &str) -> Option<anstyle::Color> {
    use anstyle::{Ansi256Color, RgbColor};
    if let Ok(n) = s.parse::<u8>() {
        return Some(Ansi256Color(n).into());
    }
    let hex = s.strip_prefix('#').unwrap_or(s);
    if hex.len() == 6 {
        if let Ok(v) = u32::from_str_radix(hex, 16) {
            return Some(RgbColor((v >> 16) as u8, (v >> 8) as u8, v as u8).into());
        }
    }
    None
}

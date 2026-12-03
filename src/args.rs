// Copyright 2018-2020 Sebastian Wiesner <sebastian@swsnr.de>

// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use clap::{ValueEnum, ValueHint};
use clap_complete::Shell;

/// Paging mode for output.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum PagingMode {
    /// Pipe output through a pager.
    #[default]
    Always,
    /// Write directly to stdout.
    Never,
}

/// How code block background width is determined.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum CodeBlockWidth {
    /// Size background to the widest line in the code block.
    #[default]
    Variable,
    /// Extend background to the terminal edge.
    Full,
}

fn after_help() -> &'static str {
    "See 'man 1 mdcat' for more information.

mdcat can be installed as or linked to mdless,
for automatic pagination."
}

fn long_version() -> &'static str {
    concat!(
        env!("CARGO_PKG_VERSION"),
        "
Copyright (C) Sebastian Wiesner and contributors

This program is subject to the terms of the Mozilla Public License,
v. 2.0. If a copy of the MPL was not distributed with this file,
You can obtain one at http://mozilla.org/MPL/2.0/."
    )
}

#[derive(Debug, clap::Parser)]
#[command(multicall = true)]
pub struct Args {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    #[command(version, about, after_help = after_help(), long_version = long_version())]
    Mdcat {
        #[command(flatten)]
        args: CommonArgs,
    },
    #[command(version, about, after_help = after_help(), long_version = long_version())]
    Mdless {
        #[command(flatten)]
        args: CommonArgs,
    },
}

impl Command {
    pub fn paginate(&self) -> bool {
        self.paging == PagingMode::Always
    }
}

impl std::ops::Deref for Command {
    type Target = CommonArgs;

    fn deref(&self) -> &Self::Target {
        match self {
            Command::Mdcat { args, .. } => args,
            Command::Mdless { args, .. } => args,
        }
    }
}

#[derive(Debug, clap::Args)]
// #[command(author, version, about, after_help = after_help(), long_version = long_version())]
pub struct CommonArgs {
    /// Files to read.  If - read from standard input instead.
    #[arg(default_value="-", value_hint = ValueHint::FilePath)]
    pub filenames: Vec<String>,
    /// Disable all colours and other styles.
    #[arg(short = 'c', long, aliases=["nocolour", "no-color", "nocolor"])]
    pub no_colour: bool,
    /// Maximum number of columns to use for output.
    #[arg(long)]
    pub columns: Option<u16>,
    /// Do not load remote resources like images.
    #[arg(short, long = "local")]
    pub local_only: bool,
    /// Exit immediately if any error occurs processing an input file.
    #[arg(long = "fail")]
    pub fail_fast: bool,
    /// Print detected terminal name and exit.
    #[arg(long = "detect-terminal")]
    pub detect_and_exit: bool,
    /// Skip terminal detection and only use ANSI formatting.
    #[arg(long = "ansi", conflicts_with = "no_colour")]
    pub ansi_only: bool,
    /// Generate completions for a shell to standard output and exit.
    #[arg(long)]
    pub completions: Option<Shell>,
    /// Syntax highlighting theme for code blocks.
    #[arg(long = "syntax-theme", value_name = "NAME")]
    pub syntax_theme: Option<String>,
    /// List available syntax highlighting themes and exit.
    #[arg(long = "list-syntax-themes")]
    pub list_syntax_themes: bool,
    /// Underline pattern for H1 headings (repeated to heading width).
    #[arg(long, value_name = "PATTERN")]
    pub h1: Option<String>,
    /// Underline pattern for H2 headings.
    #[arg(long, value_name = "PATTERN")]
    pub h2: Option<String>,
    /// Underline pattern for H3 headings.
    #[arg(long, value_name = "PATTERN")]
    pub h3: Option<String>,
    /// Underline pattern for H4 headings.
    #[arg(long, value_name = "PATTERN")]
    pub h4: Option<String>,
    /// Underline pattern for H5 headings.
    #[arg(long, value_name = "PATTERN")]
    pub h5: Option<String>,
    /// Underline pattern for H6 headings.
    #[arg(long, value_name = "PATTERN")]
    pub h6: Option<String>,
    /// Control paging of output.
    #[arg(long, value_enum, default_value_t = PagingMode::Always)]
    pub paging: PagingMode,
    /// Background color for code blocks (0-255 or #rrggbb).
    #[arg(long = "code-block-style", value_name = "COLOR")]
    pub code_block_style: Option<String>,
    /// How code block background width is determined.
    #[arg(long = "code-block-width", value_enum, default_value_t = CodeBlockWidth::Variable)]
    pub code_block_width: CodeBlockWidth,
    /// Number of spaces per tab character.
    #[arg(long = "tabs", value_name = "N", default_value_t = 8)]
    pub tabs: u8,
    /// File path to report in OSC 1717 line metadata (defaults to input filename).
    #[arg(long = "file-name", value_name = "PATH")]
    pub file_name: Option<String>,
    /// Render soft line breaks (single newlines) as hard line breaks.
    #[arg(long = "hard-breaks")]
    pub hard_breaks: bool,
    /// Use defaults for a light terminal background (default).
    #[arg(long, conflicts_with = "dark")]
    pub light: bool,
    /// Use defaults for a dark terminal background.
    #[arg(long, conflicts_with = "light")]
    pub dark: bool,
}

/// What resources mdcat may access.
#[derive(Debug, Copy, Clone)]
pub enum ResourceAccess {
    /// Only allow local resources.
    LocalOnly,
    /// Allow remote resources
    Remote,
}

impl CommonArgs {
    /// Whether remote resource access is permitted.
    pub fn resource_access(&self) -> ResourceAccess {
        if self.local_only {
            ResourceAccess::LocalOnly
        } else {
            ResourceAccess::Remote
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Args;
    use clap::CommandFactory;

    #[test]
    fn verify_app() {
        Args::command().debug_assert();
    }
}

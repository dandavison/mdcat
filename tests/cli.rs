// Copyright 2020 Sebastian Wiesner <sebastian@swsnr.de>

// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Test the command line interface of mdcat

#![deny(warnings, clippy::all)]

mod cli {
    use std::ffi::OsStr;
    use std::io::{Read, Write};
    use std::process::{Command, Output, Stdio};

    fn cargo_mdcat() -> Command {
        Command::new(env!("CARGO_BIN_EXE_mdcat"))
    }

    fn run_cargo_mdcat<I, S>(args: I) -> Output
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        cargo_mdcat().args(args).output().unwrap()
    }

    fn render_markdown(markdown: &str) -> String {
        let mut child = cargo_mdcat()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        write!(child.stdin.take().unwrap(), "{markdown}").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "non-zero exit code");
        String::from_utf8(output.stdout).unwrap()
    }

    #[test]
    fn show_help() {
        let output = run_cargo_mdcat(["--help"]);
        let stdout = std::str::from_utf8(&output.stdout).unwrap();
        assert!(
            output.status.success(),
            "non-zero exit code: {:?}",
            output.status,
        );
        assert!(output.stderr.is_empty());
        assert!(stdout.contains("See 'man 1 mdcat' for more information."));
    }

    #[test]
    fn long_version_includes_license() {
        let output = run_cargo_mdcat(["--version"]);
        let stdout = std::str::from_utf8(&output.stdout).unwrap();
        assert!(
            output.status.success(),
            "non-zero exit code: {:?}",
            output.status,
        );
        assert!(output.stderr.is_empty());
        assert!(
            stdout.contains("This program is subject to the terms of the Mozilla Public License,")
        );
    }

    #[test]
    fn file_list_fail_late() {
        let output = run_cargo_mdcat(["does-not-exist", "sample/common-mark.md"]);
        let stderr = std::str::from_utf8(&output.stderr).unwrap();
        let stdout = std::str::from_utf8(&output.stdout).unwrap();
        assert!(!output.status.success());
        // We failed to read the first file but still printed the second.
        assert!(
            stderr.contains("Error: does-not-exist:") && stderr.contains("(os error 2)"),
            "Stderr: {stderr}",
        );
        assert!(stdout.contains("CommonMark sample document"));
    }

    #[test]
    fn file_list_fail_fast() {
        let output = run_cargo_mdcat(["--fail", "does-not-exist", "sample/common-mark.md"]);
        let stderr = std::str::from_utf8(&output.stderr).unwrap();
        assert!(!output.status.success());
        // We failed to read the first file and exited early, so nothing was printed at all
        assert!(
            stderr.contains("Error: does-not-exist:") && stderr.contains("(os error 2)"),
            "Stderr: {stderr}",
        );
        assert!(output.stdout.is_empty());
    }

    #[test]
    fn yaml_frontmatter_is_rendered_as_a_code_block() {
        similar_asserts::assert_eq!(
            render_markdown("---\ntitle: Metadata\n---\n\n# Hello\n\nWorld\n"),
            render_markdown("```yaml\ntitle: Metadata\n```\n\n# Hello\n\nWorld\n")
        );
    }

    #[test]
    fn ignore_broken_pipe() {
        let mut child = cargo_mdcat()
            .stdin(Stdio::piped())
            // .arg("sample/common-mark.md")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();

        let mut stdin = child.stdin.take().unwrap();
        let mut stderr = Vec::new();
        drop(child.stdout.take());

        writeln!(stdin, "Hello world").unwrap();
        drop(stdin);
        child
            .stderr
            .as_mut()
            .unwrap()
            .read_to_end(&mut stderr)
            .unwrap();
        let exit_code = child.wait().unwrap();

        similar_asserts::assert_eq!(String::from_utf8_lossy(&stderr), "");
        assert_eq!(exit_code.code().unwrap(), 0);
    }

    #[test]
    fn osc1717_emits_source_line_metadata() {
        let markdown = "\
# Heading

Paragraph line.

```rust
fn a() {}
fn b() {}
```

| A | B |
|---|---|
| 1 | 2 |
";
        let mut child = cargo_mdcat()
            .args(["--paging=never", "--ansi", "--file-name", "docs/notes.md"])
            .env("OSC1717", "V1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        write!(child.stdin.take().unwrap(), "{markdown}").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "mdcat failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).unwrap();
        let lines: Vec<&str> = stdout.lines().collect();

        assert_eq!(
            lines.first().copied(),
            Some("\x1b]1717;1\x1b\\"),
            "expected OSC 1717 handshake on first line:\n{stdout:?}"
        );

        let heading_lines: Vec<&&str> = lines
            .iter()
            .filter(|l| l.starts_with("\x1b]1717;1;c;1;;docs/notes.md\x1b\\"))
            .collect();
        assert_eq!(
            heading_lines.len(),
            2,
            "heading and its underline should both carry line 1:\n{stdout:?}"
        );
        assert!(heading_lines[0].contains("Heading"));
        assert!(heading_lines[1].contains('═'));

        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("\x1b]1717;1;c;3;;docs/notes.md\x1b\\")
                    && l.contains("Paragraph line.")),
            "paragraph should carry line 3:\n{stdout:?}"
        );

        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("\x1b]1717;1;c;6;;docs/notes.md\x1b\\")
                    && l.contains("fn")
                    && l.contains("a")),
            "first code line should carry line 6:\n{stdout:?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("\x1b]1717;1;c;7;;docs/notes.md\x1b\\")
                    && l.contains("fn")
                    && l.contains("b")),
            "second code line should carry line 7:\n{stdout:?}"
        );

        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("\x1b]1717;1;c;10;;docs/notes.md\x1b\\")
                    && l.contains('A')
                    && l.contains('B')),
            "table header should carry line 10:\n{stdout:?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("\x1b]1717;1;c;12;;docs/notes.md\x1b\\")
                    && l.contains('1')
                    && l.contains('2')),
            "table body row should carry line 12:\n{stdout:?}"
        );

        // Blank separator lines and table rules must not carry OSC 1717 records.
        assert!(lines.contains(&""), "blank separator lines should be kept");
        assert!(
            lines
                .iter()
                .filter(|l| l.contains('─'))
                .all(|l| !l.contains("\x1b]1717;")),
            "table rules should carry no OSC 1717 record:\n{stdout:?}"
        );

        // Without OSC1717 advertised, no OSC 1717 sequences are emitted.
        let plain = render_markdown(markdown);
        assert!(!plain.contains("\x1b]1717;"));
    }

    #[test]
    fn hard_breaks_renders_soft_breaks_as_newlines() {
        let markdown = "First line\nSecond line\n";
        let mut child = cargo_mdcat()
            .args(["--paging=never", "--no-colour", "--hard-breaks"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        write!(child.stdin.take().unwrap(), "{markdown}").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "mdcat failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        similar_asserts::assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "First line\nSecond line\n"
        );
    }

    #[test]
    fn dark_and_light_flags_select_code_block_theme_and_background() {
        let markdown = "```rust\nfn main() {}\n```\n";
        let run = |extra: &[&str]| {
            let mut child = cargo_mdcat()
                .args(["--paging=never", "--ansi"])
                .args(extra)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            write!(child.stdin.take().unwrap(), "{markdown}").unwrap();
            child.wait_with_output().unwrap()
        };

        let light = run(&["--light"]);
        assert!(
            light.status.success(),
            "mdcat --light failed: {}",
            String::from_utf8_lossy(&light.stderr)
        );
        let light_out = String::from_utf8(light.stdout).unwrap();
        assert!(
            light_out.contains("48;5;254"),
            "expected light code block background (254):\n{light_out:?}"
        );

        let dark = run(&["--dark"]);
        assert!(
            dark.status.success(),
            "mdcat --dark failed: {}",
            String::from_utf8_lossy(&dark.stderr)
        );
        let dark_out = String::from_utf8(dark.stdout).unwrap();
        assert!(
            dark_out.contains("48;5;235"),
            "expected dark code block background (235):\n{dark_out:?}"
        );
        assert_ne!(light_out, dark_out);

        // Explicit --code-block-style overrides --dark's default background.
        let custom = run(&["--dark", "--code-block-style", "240"]);
        assert!(custom.status.success());
        let custom_out = String::from_utf8(custom.stdout).unwrap();
        assert!(
            custom_out.contains("48;5;240"),
            "expected custom code block background (240):\n{custom_out:?}"
        );

        // --light and --dark conflict.
        let conflict = run(&["--light", "--dark"]);
        assert!(!conflict.status.success());
    }
}

# Architecture

This document describes the architecture of mdcat for contributors and AI agents.

## Overview

mdcat renders CommonMark markdown to terminal emulators with rich formatting: ANSI styles,
syntax-highlighted code blocks, clickable hyperlinks, and inline images. It consists of two
crates in a Cargo workspace:

- **`mdcat`** (`src/`): CLI binary. Handles argument parsing, terminal detection, pager
  management, and HTTP resource fetching.
- **`pulldown-cmark-mdcat`** (`pulldown-cmark-mdcat/`): Library. Contains the rendering engine,
  terminal capability abstractions, and resource handling.

Both crates share a single version (currently 2.7.1) and are released together.

## Rendering Pipeline

```
  Markdown file/stdin
         |
  read_input()                           src/lib.rs
         |
  pulldown_cmark::Parser                 (third-party: CommonMark parser)
         |  stream of Event values
         v
  push_tty()                             pulldown-cmark-mdcat/src/lib.rs
         |  try_fold over events
         v
  write_event(state, data, event)        pulldown-cmark-mdcat/src/render.rs
         |  pattern match on (State, Event)
         |  writes ANSI-styled text to writer
         v
  BufWriter<Output>                      src/output.rs (stdout or pager stdin)
```

The core algorithm is a **single-pass streaming fold** over pulldown-cmark events. Each call to
`write_event` receives the current `State`, cross-cutting `StateData`, and an `Event`, and
returns the next `(State, StateData)`. This is a pure state machine that writes rendered output
as a side effect.

## State Machine (`render/state.rs`)

The rendering state is a stack that models markdown's nested structure:

```
State = TopLevel(TopLevelAttrs)
      | Stacked(StateStack, StackedState)

StackedState = StyledBlock(StyledBlockAttrs)    -- block quotes, nested blocks
             | HighlightBlock(HighlightBlockAttrs)  -- syntax-highlighted code
             | LiteralBlock(LiteralBlockAttrs)  -- unrecognized-language code
             | HtmlBlock(HtmlBlockAttrs)        -- raw HTML blocks
             | RenderedImage                    -- suppresses alt text after inline image
             | TableBlock                       -- table accumulation
             | Inline(InlineState, InlineAttrs) -- paragraphs, headings, list items
```

`InlineState` distinguishes between:
- `InlineText` -- regular wrappable text
- `InlineBlock` -- non-wrapping text (headings)
- `InlineLink` -- inside a link (suppresses reference generation)
- `ListItem(kind, state)` -- hybrid inline/block for list items

The stack has a hard limit of 100 levels (`MAX_STATES`).

**Cross-cutting state** (`StateData` in `render/data.rs`) tracks:
- Pending links and link reference definitions (flushed at heading boundaries and document end)
- Current line length and trailing space (for text wrapping)
- Current table being accumulated (cells, rows, alignments)

## The Big Match (`render.rs`)

`write_event` is a ~950-line match on `(State, Event)` pairs. This is the heart of the
renderer. The match arms fall into these groups:

1. **TopLevel + block start** (lines ~65-183): Paragraph, heading, block quote, rule, code
   block, list, table. Each pushes the appropriate state onto the stack.
2. **StyledBlock + block start** (lines ~186-286): Same elements nested inside block quotes.
   Inherits style and indentation from the enclosing block.
3. **ListItem transitions** (lines ~289-433): Item start/end, paragraphs/code/headings within
   list items. Manages bullet/number rendering and indent tracking.
4. **Code blocks** (lines ~436-521): LiteralBlock writes styled text; HighlightBlock uses
   syntect to produce ANSI-colored output.
5. **Inline markup** (lines ~524+): Emphasis, strong, strikethrough, links, images, inline
   code, inline HTML. Handles OSC 8 hyperlinks and inline image protocols.
6. **Table events**: Accumulates cells and rows in `CurrentTable`, renders the complete table
   on `End(Table)`.
7. **End tags**: Pop the stack to return to the enclosing state.
8. **Catch-all**: Unrecognised `(State, Event)` pairs are traced and passed through.

When adding support for a new markdown element, you will need to add match arms for both the
`TopLevel` and `StyledBlock` (and possibly `ListItem`) contexts.

## Terminal Capabilities

Terminal detection (`terminal/detect.rs`) checks environment variables in priority order:

1. `$TERM` -- `xterm-kitty`, `wezterm`, `xterm-ghostty`
2. `$TERM_PROGRAM` -- `WezTerm`, `iTerm.app`, `ghostty`, `vscode` (>=1.80)
3. `$TERMINOLOGY` -- `"1"`
4. Fallback: `Ansi`

Each `TerminalProgram` maps to `TerminalCapabilities`:

| Terminal    | Style | Images      | Marks  |
|-------------|-------|-------------|--------|
| Dumb        | --    | --          | --     |
| Ansi        | ANSI  | --          | --     |
| iTerm2      | ANSI  | iTerm2      | iTerm2 |
| Kitty       | ANSI  | Kitty       | --     |
| WezTerm     | ANSI  | Kitty       | --     |
| Terminology | ANSI  | Terminology | --     |
| VSCode      | ANSI  | iTerm2      | --     |
| Ghostty     | ANSI  | Kitty       | --     |

`TerminalCapabilities` is a struct of three `Option` fields (`style`, `image`, `marks`), not a
trait hierarchy. The rendering code branches on these with simple `match`/`if let`.

## Image Protocols

All protocols implement `InlineImageProtocol` (`resources/image.rs`):

```rust
fn write_inline_image(&self, writer, resource_handler, url, terminal_size) -> io::Result<()>;
```

- **iTerm2** (`terminal/capabilities/iterm2.rs`): Base64-encodes the entire image into a single
  OSC 1337 sequence. Converts SVG to PNG via resvg. Does not resize.
- **Kitty** (`terminal/capabilities/kitty.rs`): Chunks base64 data into 4KB segments. Supports
  PNG passthrough or decoded RGB/RGBA with explicit dimensions. Resizes oversized images via the
  `image` crate when the `image-processing` feature is enabled.
- **Terminology** (`terminal/capabilities/terminology.rs`): Simple inline image support.

## Resource Handling

`ResourceUrlHandler` trait (`resources.rs`) abstracts resource loading:

```rust
fn read_resource(&self, url: &Url) -> io::Result<MimeData>;
```

`DispatchingResourceHandler` chains handlers, trying each until one succeeds. Handlers returning
`ErrorKind::Unsupported` cause fallthrough to the next handler.

The binary assembles the chain in `create_resource_handler()` (`src/lib.rs`):

1. `FileResourceHandler` -- reads local files via `file://` URLs (104 MB limit)
2. `CurlResourceHandler` (optional) -- HTTP/HTTPS via libcurl (disabled with `--local`)

## Text Wrapping (`render/write.rs`)

`write_styled_and_wrapped` handles word-wrapping within the terminal column limit. It uses
`textwrap::wrap_algorithms::wrap_first_fit` with a two-width scheme: the first line accounts
for already-written content (`CurrentLine.length`), subsequent lines use the full width minus
indent.

The `CurrentLine` struct tracks partial line state across `write_event` calls, enabling text
from multiple inline events to wrap correctly as a single paragraph.

## Link References

Links in terminal output use OSC 8 hyperlinks for clickability, but also generate numbered
reference-style footnotes for visibility. References accumulate in
`StateData.pending_link_definitions` and flush at two points:

1. Before top-level headings (to group references with their section)
2. At document end (via `finish()`)

Autolinks and links within links suppress reference generation.

## Syntax Highlighting (`render/highlighting.rs`)

The build script (`build.rs`) pre-compiles the Solarized Dark theme into a binary dump. At
runtime, syntect highlights code and the output is mapped to 8-bit ANSI colours. This is
deliberate: Solarized maps cleanly to the 16 standard ANSI colours, ensuring compatibility
with both light and dark terminal themes. Base colours (which differ between Solarized light
and dark) map to the terminal default, so highlighting adapts to the user's colour scheme.

## Theme (`theme.rs`)

`Theme` defines colours for headings, links, code, HTML, rules, etc. Currently hardcoded with
no user customization. All colours use `anstyle::AnsiColor` (the standard 16-colour palette).

## CLI (`src/`)

- **`main.rs`**: Initialises curl, sets up tracing (via `MDCAT_LOG`), parses args, detects
  terminal, creates settings, processes files in a fold that accumulates exit codes.
- **`args.rs`**: Uses clap's `derive` macros with multicall support. When invoked as `mdless`,
  pagination is enabled by default. Shell completion generation via `clap_complete`.
- **`output.rs`**: `Output` wraps either stdout or a pager subprocess. Pager discovery:
  `$MDCAT_PAGER` -> `$PAGER` -> `less -r`. Falls back to stdout on failure.
- **`resources.rs`**: `CurlResourceHandler` wraps libcurl with aggressive 1-second timeouts.

## Testing

**Snapshot tests** (`pulldown-cmark-mdcat/tests/render.rs`): The primary test strategy. Each
markdown file in `tests/markdown/` is rendered with dumb, ANSI, and iTerm2 settings, and
compared against stored snapshots in `tests/snapshots/`. This includes the full CommonMark
spec (652 examples) plus custom samples. Uses the `insta` crate; update snapshots with
`cargo insta review`.

**Unit tests**: Inline in source files, particularly in `lib.rs` (layout tests), `detect.rs`
(terminal detection with `temp_env`), `osc.rs`, and `references.rs`.

**Integration tests** (`tests/cli.rs`): Exercise the binary directly -- help output, file
processing, fail-fast behaviour, broken pipe handling.

Run all tests:
```
cargo test --workspace
```

## Feature Flags (`pulldown-cmark-mdcat`)

- `svg` (default): SVG-to-PNG rendering via resvg. Without this, SVG images are not rendered.
- `image-processing` (default): Image format conversion and resizing via the `image` crate.
  Without this, only PNG passthrough works for Kitty protocol, and iTerm2 sends images
  unresized.

## Build System

- MSRV: 1.83
- Edition: 2021
- License: MPL-2.0 AND Apache-2.0
- Build script: `pulldown-cmark-mdcat/build.rs` pre-compiles the Solarized Dark syntect theme.
- Release: `cargo-release` with tag pattern `mdcat-{version}`. CI builds binaries for Linux
  x86_64 and Windows x86_64 with SLSA build provenance attestations.
- Linting: `cargo clippy`, `cargo fmt`, `#![deny(warnings, clippy::all)]`,
  `#![forbid(unsafe_code)]` in all crates.
- Supply chain: `cargo-vet` for dependency auditing, `cargo-deny` for license and advisory
  policy.

## Key Conventions

- **No unsafe code.** Both crates use `#![forbid(unsafe_code)]`.
- **Streaming, not buffering.** The renderer writes output as it processes events. The
  exception is tables, which must be fully accumulated before rendering (to calculate column
  widths).
- **Graceful degradation.** Unknown terminals get ANSI-only output. Image rendering failures
  are logged and silently skipped (the alt text or a reference link is shown instead).
- **`ErrorKind::Unsupported` as control flow.** Resource handlers and image protocols use this
  to signal "I can't handle this, try the next option."

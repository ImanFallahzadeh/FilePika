<p align="center">
  <img src="docs/filepika.svg" width="100%" alt="FilePika — a desktop file browser built with Rust and GPUI. Illustration of the dark theme with the Design folder selected.">
</p>

<p align="center">
  <a href="https://filepika.space"><strong>Try the web preview</strong></a> &nbsp; · &nbsp;
  <a href="https://github.com/ImanFallahzadeh/FilePika/wiki"><strong>Wiki</strong></a> &nbsp; · &nbsp;
  <a href="#run-from-source">Run from source</a> &nbsp; · &nbsp;
  <a href="#keyboard-guide">Keyboard guide</a> &nbsp; · &nbsp;
  <a href="https://github.com/ImanFallahzadeh/FilePika/issues">Report an issue</a>
</p>

# FilePika

[MIT license](LICENSE) · [Privacy policy](PRIVACY.md) · [Report a security issue privately](SECURITY.md) · [Code signing policy](CODE_SIGNING.md)

FilePika is a keyboard-friendly desktop file browser. Open a folder, type part of a name, and press <kbd>Enter</kbd> to open the first match. Use the sidebar for everyday locations or click a breadcrumb to jump back up the folder tree.

**Early preview** · Windows is the first development platform. macOS and Linux are planned targets and still need build and runtime testing. The [web preview](https://filepika.space) uses sample files. The desktop app reads your actual folders.

## What you can do

| | |
| --- | --- |
| **Find a file** | Type anywhere in the browser to filter the current folder. Matching ignores case. Folders appear first. |
| **Retrace your steps** | Go back and forward through visited folders, or jump straight to a parent using the path bar. |
| **Inspect a folder** | See extensions, file sizes and item counts. Toggle hidden entries without leaving the folder. |
| **Choose a theme** | Start in dark mode or switch to light from the sidebar. FilePika remembers the choice between sessions. |

> [!NOTE]
> This build supports browsing and opening files. Copy, move, rename and delete are not implemented yet. Opening a file hands it to the operating system, which may run a program.

## Run from source

Install [Git](https://git-scm.com/downloads), [rustup](https://rustup.rs/) and the [native build dependencies for GPUI](https://gpui.rs/docs/). On Windows, use the MSVC toolchain with the Visual Studio **Desktop development with C++** workload and a Windows SDK. The [toolchain file](rust-toolchain) selects the Rust version for this workspace.

```sh
git clone --branch base https://github.com/ImanFallahzadeh/FilePika.git
cd FilePika
cargo run --locked -p filepika
```

With no arguments, FilePika opens your home folder. To start in a specific directory, pass its path after `--`.

```sh
cargo run --locked -p filepika -- ./crates
```

**Try it in the project folder.** Type `core` to narrow the list to `filepika-core`. Press <kbd>Enter</kbd> to open it, then <kbd>Alt</kbd> + <kbd>←</kbd> to return to `crates`.

## Keyboard guide

| Action | Shortcut |
| --- | --- |
| Choose a folder | <kbd>Ctrl</kbd> + <kbd>O</kbd> |
| Filter names in this folder | Start typing |
| Move the selection | <kbd>↑</kbd> or <kbd>↓</kbd> |
| Open the selection or first filtered match | <kbd>Enter</kbd> |
| Clear the filter and selection | <kbd>Esc</kbd> |
| Go back or forward | <kbd>Alt</kbd> + <kbd>←</kbd> or <kbd>Alt</kbd> + <kbd>→</kbd> |
| Go to the parent folder | <kbd>Alt</kbd> + <kbd>↑</kbd> or <kbd>Backspace</kbd> with an empty filter |
| Refresh the listing | <kbd>F5</kbd> or <kbd>Ctrl</kbd> + <kbd>R</kbd> |
| Show or hide hidden entries | <kbd>Ctrl</kbd> + <kbd>H</kbd> |
| Switch themes | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>L</kbd> |

Changes made by other apps appear after a refresh. Filtering only searches the current listing and does not scan subfolders.

## Inside the app

| Source | Responsibility |
| --- | --- |
| [filepika-core](crates/filepika-core/src/lib.rs) | Directory enumeration, sorting, filtering and navigation history |
| [Browser](crates/filepika/src/main.rs) | Background reads, keyboard input and opening files with the OS |
| [View](crates/filepika/src/view.rs) | GPUI sidebar, breadcrumbs, virtualized rows and interaction tests |
| [Theme](crates/filepika/src/theme.rs) | Dark and light palettes and the saved preference |

FilePika reads each directory in the background and displays the results after sorting. If you navigate away during a scan, an older result cannot replace the new folder. GPUI renders only the visible rows, while the full listing stays in memory for filtering.

## Development

Run these checks from the repository root.

```sh
cargo fmt --all -- --check
cargo build --locked -p filepika
cargo test --locked --workspace
```

The tests exercise real directory reads, navigation history, size formatting and simulated GPUI interactions. To report a bug, include your OS, the Git revision, the steps to reproduce it and what you expected to happen. Replace personal paths with examples before posting.

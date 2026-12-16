# FilePika

FilePika is an early desktop file browser built with Rust and GPUI. The desktop app lives in `crates/`.

## Run

With rustup and the native [GPUI build prerequisites](https://gpui.rs/get-started) installed, run these commands from the workspace root.

```sh
cargo run --locked -p filepika
cargo run --locked -p filepika -- ./crates
cargo test --locked --workspace
```

FilePika starts in dark mode. Use the theme button at the bottom of the sidebar to switch between dark and light. The app saves your preference in the system configuration directory under `FilePika/theme`.

The optional argument is a directory. FilePika starts in your home directory when omitted. Rust is pinned in `rust-toolchain`. Windows is the first test platform. Linux and macOS builds still need validation.

## Browse

| Action | Control |
| --- | --- |
| Open a folder or launch a file in its associated application | Double-click, or select and press Enter |
| Choose a folder | Open folder button or Ctrl+O |
| Move selection | Up or Down |
| Filter the current folder by name | Type, then press Esc to clear |
| Visit the parent directory | Alt+Up, or Backspace with an empty filter |
| Go back or forward | Alt+Left or Alt+Right |
| Refresh the listing | F5 or Ctrl+R |
| Toggle hidden entries | Ctrl+H |
| Switch dark / light mode | Ctrl+Shift+L |
| Jump to a recent ancestor | Click its name in the breadcrumb bar |

Opening a file delegates to the OS, which can launch programs. Only open files you trust.

## Implementation

- `filepika-core` enumerates directories, sorts folders first and keeps navigation history. Filtering is case-insensitive and local to the current listing.
- `filepika` renders visible rows with GPUI. Directory reads run in the background. When navigation changes, the UI ignores late results from earlier requests.

The browser currently waits for the whole listing before displaying rows. It has no filesystem watcher or file editing commands yet.

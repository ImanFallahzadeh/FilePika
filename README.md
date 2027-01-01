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
| **Browse side by side** | Press F6 for two panes or Shift+F6 for four. Compare folders with F7 and inspect file differences with Shift+F7. |
| **Work across folders** | Middle-click a folder to open it in a new tab. Each tab keeps its own history, filter, selection, scroll position and hidden-file preference. |
| **Preview files** | Press Space for Quick Look, Ctrl+G for Grid or Alt+P for the preview panel. |
| **Browse photos and media** | Press F3 to browse a gallery, compare similar photos, inspect EXIF and map geotagged photos offline. |
| **This PC** | Open **This PC** in the sidebar for storage usage, folders and network connections. Press F5 to refresh or Esc to return. |
| **Folder tree** | Expand a drive or folder with its arrow. Click a folder to open it, or Ctrl-click (Cmd-click on macOS) to open a tab. |
| **Workspaces and named tab groups** | Open **F12** or **Commands → Workspaces**. Save a layout or add a group of tabs to the current pane. |
| **Session restore** | Enable **Settings → Browsing → Restore tabs and panes** to reopen folders, display options and the active pane at the next normal launch. Opening a specific path bypasses the saved session. |
| **Work with archives** | Compress a selection into ZIP or 7z, browse an archive in a tab, or extract it beside the original. |
| **Find a file** | Type anywhere in the browser to filter the current folder. Matching ignores case. Folders appear first. |
| **Retrace your steps** | Go back and forward through visited folders, or jump straight to a parent using the path bar. |
| **Inspect a folder** | See extensions, file sizes and item counts. Toggle hidden entries without leaving the folder. |
| **Find duplicates** | Press F8 to group files with matching contents, even under different names. |
| **Review files for cleanup** | Press Shift+F8 to scan a folder, Downloads, temporary files or app caches before moving selected items to Trash. |
| **Explore disk usage** | Press F9 for an interactive treemap and a list ranked by size. |
| **Monitor storage** | Press Shift+F9 for live I/O graphs, drive health reports and disk benchmarks. |
| **Personalize FilePika** | Open Settings with Ctrl+, to choose a theme, accent color, list spacing and new tab defaults. |

> [!NOTE]
> Opening a file hands it to the operating system, which may run a program. Only open files you trust.

## Windows setup

For the MSIX build and submission instructions, see [Microsoft Store packaging](packaging/windows/store/README.md). Store packages use Store updates. The folder defaults and Win+E settings below require the standalone installer.

Choose `FilePika-Windows-x64-Setup.exe` from [Releases](https://github.com/ImanFallahzadeh/FilePika/releases) for a per-user installation, or `FilePika-Windows-x64.exe` for portable use. Close FilePika before upgrading. Setup offers Start menu and desktop shortcuts and leaves folder associations unchanged unless you opt in.

Use **Settings → Windows** in the installed copy to switch modes.

| Mode | Windows behavior |
| --- | --- |
| Off | Remove FilePika's menu and restore the previous defaults where FilePika still owns them. |
| Right-click | Add **Open in FilePika** for folders and drives. On Windows 11, look under **Show more options**. |
| Default | Also request FilePika as the default shell action for filesystem folders and drives. |

**Win+E** is a separate opt-in. Check **Open FilePika with Win+E** in Setup or choose **Settings → Windows → Win+E → FilePika**. A background FilePika process starts immediately and at sign-in so the shortcut works even after closing the last window. It checks for Win+E without recording keystrokes. Each press opens one window using your startup folder. Choose **Explorer** on the same row to stop the listener and remove its startup entry. If Windows has disabled the startup entry, re-enable **FilePika Win+E** in Startup apps.

Explorer still manages the desktop, taskbar and virtual folders. Apps that explicitly launch Explorer can bypass folder defaults. Uninstall through **Settings → Apps → Installed apps** to restore associations and stop the shortcut listener before removing the executable. Preferences and update backups remain on disk.

To build the installer locally from PowerShell, run `cargo build --release --locked -p filepika` followed by `./packaging/windows/package.ps1`. The script verifies a pinned NSIS download and writes the installer to `target/release`.

## Run from source

Install [Git](https://git-scm.com/downloads), [rustup](https://rustup.rs/) and the [native build dependencies for GPUI](https://gpui.rs/docs/). On Windows, use the MSVC toolchain with the Visual Studio **Desktop development with C++** workload and a Windows SDK. The [toolchain file](rust-toolchain) selects the Rust version for this workspace.

```sh
git clone --branch main https://github.com/ImanFallahzadeh/FilePika.git
cd FilePika
cargo run --locked -p filepika
```

With no arguments, FilePika opens your home folder. To start in a specific directory, pass its path after `--`.

```sh
cargo run --locked -p filepika -- ./crates
```

**Try it in the project folder.** Type `core` to narrow the list to `filepika-core`. Press <kbd>Enter</kbd> to open it, then <kbd>Alt</kbd> + <kbd>←</kbd> to return to `crates`.

### Native desktop icons

Build on the target OS from the repository root with `cargo build --release --locked -p filepika`. Windows embeds the Shih Tzu icon in the executable.

**macOS** — Run `sh packaging/package.sh macos`, then `open target/release/FilePika.app`. The locally signed bundle includes the Finder and Dock icon. Launch the bundle to see it.

**Linux** — Run `sh packaging/package.sh linux` as your regular user, then launch FilePika from the applications menu. This installs or updates `~/.local/bin/filepika`, a desktop entry and eight icon sizes under `$XDG_DATA_HOME` (default `~/.local/share`). The desktop ID matches the Wayland app ID and X11 window class.

## Git and developer tools

Press **Ctrl+Shift+B** (**Cmd+Shift+B** on macOS) inside a working tree. Check the repository path and select **Load repository** only for projects you trust. Git can execute repository-configured hooks, filters and helpers. The panel uses the complete repository, even when opened from a subfolder.

- **Changes** shows staged, modified, untracked and ignored paths. Stage or unstage an individual file, compare changes side by side, or add an untracked path to the root `.gitignore`. Type a message to commit the staged changes. Use **Identity** to set a repository-local name and email.
- **Branches** switches local branches or creates one from HEAD. **History** shows a graph of up to 100 commits. **Stashes** lets you apply or drop a stash. Stash includes untracked files.
- **Push** uses Git's configured destination. **Pull** is fast-forward only. Use the integrated terminal for initial upstream configuration, authentication requiring a prompt and conflict resolution.
- **Refresh** or F5 in the panel reloads the repository and updates file badges in all panes. Badges are a snapshot. Diff previews are limited to 10,000 lines and Git output to 4 MiB per command.
- **Commands** offers **Open in VS Code**, **Open in Cursor** and **Open in Zed** for a single selected path or the current folder. Editors must be installed separately.

Standard and Media release builds include Git 2.56.1 from [Dugite Native](https://github.com/desktop/dugite-native/releases/tag/v2.56.1-1). **Ctrl+J** opens the integrated terminal with bundled Git on its PATH. This does not install Git system-wide. See [Git COPYING](packaging/Git-COPYING) and [Dugite license](packaging/Dugite-LICENSE.md). To build with bundled Git, set `FILEPIKA_GIT_DIR` to the directory containing the original target-specific Dugite tar.gz archive. The build verifies its SHA-256. Without this setting, development builds use Git on PATH. Run a bundled build with `--check-git` for an offline test.

## Cloud storage

Open **Network & Cloud → Cloud**, press **Ctrl+Shift+K** (**Cmd+Shift+K** on macOS), or search for **Cloud storage** in Commands. For uploads, select local items before opening the panel. Downloads go to the active local folder.

1. Both Standard and Media downloads include [rclone 1.76.1](https://github.com/rclone/rclone/tree/v1.76.1) on Windows, macOS and Linux. No separate installation is needed.
2. Click **Set up accounts** to open the bundled rclone configuration tool in a terminal. Choose a new remote, give it a descriptive name such as `Work Drive`, then choose a backend below. Finish authorization in rclone and save the profile.
3. Click **Refresh profiles**, select a provider, optionally enter a starting path, then click the profile to connect. Enter connects when exactly one matching profile is available.

| Provider | Backend | Starting path |
| --- | --- | --- |
| [Google Drive](https://rclone.org/drive/) | `drive` | Optional folder relative to the configured root |
| [OneDrive](https://rclone.org/onedrive/) | `onedrive` | Optional folder in the configured drive |
| [Dropbox](https://rclone.org/dropbox/) | `dropbox` | Optional folder in the configured account |
| [Amazon S3 and compatible storage](https://rclone.org/s3/) | `s3` | Use `bucket/prefix` for direct access or leave blank to list buckets. Open a bucket before uploading. |

Use **Open folder**, **Up**, **Refresh** or F5, and select files or folders for **Download** or **Upload**. Esc cancels a running request. Check for partial uploads after cancellation. Empty folders may not persist on object storage. The local F10 queue and its bandwidth controls do not apply to these transfers.

FilePika lists supported profiles from the default rclone configuration. Environment-only remotes, single-letter names and configurations requiring an interactive password are unsupported. **Disconnect** closes the current view. Manage or remove profiles through `rclone config`.

## Photo & Media Manager · F3

Open a local folder and press **F3** or choose **Photo & Media Manager** in Commands. The gallery reads up to 1,000 visible media files in the current folder. Filter the folder first to narrow a large collection. Thumbnails appear as images load. Video and audio files have playback tiles.

- **Gallery** shows photos with camera, lens, exposure, dimensions, capture time, description and GPS details when available. Use the arrow keys to browse. Press **Space** for Quick Look and **S** there for a slideshow. **Esc** returns to the gallery.
- **Timeline** sorts newest first using capture time when available and the file modification time otherwise.
- **Similar** groups possible matches by brightness patterns, average color and aspect ratio. Review the photos yourself. Grouping never deletes or changes files.
- **Map** plots EXIF coordinates on an offline world map. Click a location or a thumbnail to select a photo. The background uses [Natural Earth 1:110m land](https://www.naturalearthdata.com/downloads/110m-physical-vectors/110m-land/) from [version 5.1.2](https://github.com/nvkelso/natural-earth-vector/blob/v5.1.2/geojson/ne_110m_land.geojson), quantized to a quarter degree.

Select a JPEG and choose **Edit EXIF** to change artist, description and capture time. **Save copy** writes a new JPEG beside the original without overwriting existing files. It can retain location data. Reopen the gallery to see new copies. The gallery limits image decoding to files up to 64 MiB and 64 megapixels.

Use **Ctrl+click** (**Cmd+click** on macOS) to toggle additional photos, or **Ctrl/Cmd+A** for the current view. Choose **Optimize selection** to open Conversion Studio with the selected images and adjust format, quality and size before export.

### FilePika Lens

Right-click a local image and choose **FilePika Lens** to rank the other visible images in that folder. You can also open **F3**, select a photo and press **L**. The reference stays above the results while you browse. Use **Space** to preview a result or **Use as reference** to search again from that photo.

- **Balanced** combines color, texture and layout. **Color** favors similar palettes and textures. **Layout** emphasizes the arrangement of light and dark regions.
- Choose **85% or higher** to narrow the list. Scores are relative visual comparisons within the current view. Even 100% can represent different files. Use SHA-256 in Properties to check file integrity.
- Ctrl/Cmd-click several results and choose **Add selection to Shelf** to collect them without moving the originals.

Lens uses local K-means clustering on thumbnail patches and checks rotations and reflections. Similarity scores compare appearance independently of object detection. No model download or network connection is required. Direct searches include the reference and up to 999 other visible images. The gallery size and decoding limits above apply.

### Objects & faces

Right-click an image and choose **Detect objects & faces** for a single image. For multiple images, open **F3 → Objects & faces**. Select photos and press **D** or **Scan selection**. **Scan gallery** processes all readable images in this gallery, including photos hidden by a detection filter. The existing gallery limits apply. **Stop scan** keeps completed results.

Select a label such as **face**, **person** or **dog** to filter photos. Blue boxes mark objects and green boxes mark faces. The side panel lists confidence estimates. Review results before choosing **Add selection to Shelf**. The detectors can miss objects or report false positives, especially for small or obscured faces. They do not determine anyone’s identity.

Both Standard and Media include [NanoDet and YuNet](crates/filepika/assets/lens/README.md) and the Rust RTen CPU runtime on Windows, macOS and Linux. Detection works offline without installing Python, OpenCV, a model manager or GPU drivers. Open **Model licenses** to read the embedded notices. Developers can run `filepika --check-vision` to exercise both embedded models.

## File Conversion Studio

Select one or more local files of the same category and right-click **Convert to…**. You can also open **File Conversion Studio** from the command palette or press **Ctrl+Shift+M** (**Cmd+Shift+M** on macOS). With nothing selected, the shortcut opens a file picker.

| Input | What you can do |
| --- | --- |
| JPG, PNG, WebP, BMP, GIF, TIFF | Export JPG, PNG, WebP, AVIF, BMP or TIFF. Choose Web or Email, center crop, limit the longest edge and adjust lossy quality. Preview the first file side by side with dimensions and encoded size. AVIF shows the resized pixels before encoding. Only the first frame is used, up to 64 megapixels. |
| Video | Export MP4, MOV, MKV or WebM, limit width, aim for an approximate file size or make a looping 12 fps GIF. Target size controls bitrate and is not a hard limit. |
| Audio or video | Convert the first audio track to FLAC, WAV, MP3 or AAC. MP3 and AAC offer adjustable stereo bitrates. |
| Unlocked PDF, up to 256 MiB each | Reorder and merge documents, split into a folder of numbered pages or compress streams. Compression saves a copy only when smaller. Forms, signatures and bookmarks may be lost. |

**Media tools** — Images and PDFs work offline in both editions. Standard needs FFmpeg and FFprobe on PATH for audio and video. **Media** includes FFmpeg and FFprobe for every Studio output, including MP3 and WebM (VP9 + Opus), on Windows, macOS and Linux. No separate installation is needed. Input codec support depends on the build.

Choose an output folder or save beside each original. A merge defaults to the first document's folder. Existing names get a numbered suffix. **Cancel** stops at the next processing checkpoint and keeps completed outputs. The results list shows saved paths and any errors.

## FilePika Connect

Transfer selected files over a trusted local IPv4 network without a cloud account. Both devices must be on the same subnet. A guest Wi-Fi network that isolates devices can prevent transfers.

### Send to an inbox

1. On the receiving computer, open a local folder and choose **FilePika Connect → Open inbox**. Keep this panel open for up to 15 minutes.
2. On another computer, select files or folders and choose **FilePika Connect → Nearby devices**. Choose a **Send / drop files** row or drop files from your operating system onto it. Compare the ID on both screens, enter the receiver's eight-digit code and click **Send selection** or **Send clipboard text**. Optional trust remembers the last paired inbox in this window for the session. Use **Forget** to clear it.
3. On Android or iOS, scan the inbox QR instead. Verify the temporary certificate fingerprint before sending a file or pasting text. Anyone on the subnet with the link can upload.
4. Review the incoming item on the computer. **Save file** preserves existing files. **Copy text** replaces the clipboard. **Discard** clears the slot. Closing the inbox discards pending items.

One upload at a time, up to 16 GiB per file or 64 KiB of plain text. File uploads use temporary disk space in the destination folder before approval. Text stays in memory until copied. Uploads retry interrupted chunks within the live session. After cancellation or exhausted retries, discard any partial item and start again. Desktop transfers also verify SHA-256. No account or internet connection is needed.

### Share a download

1. Select files or folders and open **FilePika Connect** from the right-click menu, sidebar or command palette. You can also drop items onto the sidebar entry or press **Ctrl+Shift+S** (**Cmd+Shift+S** on macOS).
2. Review the selection and network address. Choose **Change network** if you have several adapters. **Start sharing** prepares a temporary copy. A single file keeps its name. Folders and multiple items become one ZIP, including hidden contents. Allow enough temporary disk space.
3. Keep the panel open during the transfer. **Stop sharing** or **Esc** ends access immediately. The link and code expire after 15 minutes, including for transfers still running.

**Phone or tablet** — Scan the QR code or use **Copy link**. Open the local HTTPS page and tap **Download**. No mobile app is required. The temporary certificate is self-signed, so a browser may display a warning. Compare its SHA-256 fingerprint with the sender's panel. If you cannot verify the certificate, cancel the download. Keep the QR code and link private. Anyone on the subnet who has the link can download while it is active.

**Another desktop** — Open the destination folder in FilePika, choose **FilePika Connect → Nearby devices**, and match the displayed ID with the sender. Enter the sender's eight-digit code and choose **Receive file**. Five incorrect entries lock code access until the sender starts a new share. FilePika retries interrupted transfers within the session, verifies the SHA-256 digest and saves the file without overwriting an existing item. Desktop downloads are limited to 16 GiB. ZIPs stay compressed.

If discovery is unavailable, check local network permissions and whether the network permits mDNS. The QR code and link work independently of discovery. Sharing supports downloads from the sender only.

## Network drives and servers

Open **Network & Cloud** in the sidebar, press **Ctrl+K** (**Cmd+K** on macOS), or search for **Network** in the command palette.

**Drives** opens a folder in a regular tab using your operating system's credentials. Choose a mapped Windows drive, a macOS volume or a detected Linux network mount. You can also paste an absolute path such as `\\server\share` on Windows or `/mnt/team` on Linux. Mount or authenticate the share in the OS first if needed. No extra software is required for this mode.

**Server connections** use the same bundled rclone as cloud storage. FilePika uses a temporary in-memory remote configuration and does not save passwords to its preferences.

| Protocol | Default port | Connection details |
| --- | ---: | --- |
| SFTP | 22 | Verify the server's SSH key and add it to `~/.ssh/known_hosts` first. Supply a password or leave it blank to use your SSH agent. |
| FTPS | 21 | Explicit TLS with a trusted server certificate. |
| FTP | 21 | Plain FTP exposes credentials and file contents on the network. Prefer SFTP or FTPS. |
| SMB | 445 | Enter a hostname, a username such as `DOMAIN\user` and a path such as `share/reports`. |

Enter the host without a URL scheme. Use Tab and Shift+Tab to switch fields and Enter to connect. Double-click a remote folder or click **Open folder** to browse it. Press F5 to refresh. Changing or refreshing the remote folder resets the remote selection.

- **Upload** — Select local files and folders before opening Network. Navigate to the remote destination, check the local count, then click **Upload**.
- **Download** — Click a remote row to select it. Use checkboxes or Ctrl/Cmd+click to toggle individual items, Shift+click for a range, or Ctrl/Cmd+A for everything in this folder. Click **Download** to copy the selection to the displayed local folder.

Each selected folder keeps its name, subfolders, empty directories and hidden files. Local links and special files are rejected. The status line shows the current top-level item and its position in the batch. **Cancel** or Esc requests cancellation. **Disconnect** clears the session.

FilePika checks for name conflicts before transferring and does not merge existing folders. Downloads are staged together before the final moves, which can partially complete if the filesystem changes. Interrupted uploads may leave completed or partial items on the server. Refresh before retrying. Remote transfers have no Undo.

**Building from source** — Download the [official v1.76.1 ZIP](https://downloads.rclone.org/v1.76.1/) for the target (`windows-amd64`, `linux-amd64`, `osx-amd64` or `osx-arm64`). Keep the original archive name, set `FILEPIKA_RCLONE_DIR` to its absolute parent directory and build normally. The build verifies the pinned SHA-256 before embedding. Run the resulting executable with `--check-rclone` for an offline self-test. Without this variable, development builds use a separately installed rclone. See the [rclone license](packaging/rclone-LICENSE.txt).

Developers can run `python scripts/test_network.py` with rclone and ssh-keygen installed to exercise FTP, SFTP and S3 on loopback. Set `FILEPIKA_TEST_EXE` to an absolute rclone executable path if needed. The test creates temporary files and its own SSH host key.

## Command palette and terminal

Click **Commands** in the top bar or press **Ctrl+Shift+P** (**Cmd+Shift+P** on macOS). Type words from an action name in any order. Try `grid`, `terminal` or `new folder`. Use the arrow keys or mouse wheel to navigate, Enter or a click to run, and Esc to dismiss. The palette searches FilePika actions and leaves the folder filter untouched.

The selection determines which actions appear. Select a ZIP to see extraction commands, or select a folder for **Open selected folder in terminal**.

### Integrated terminal

Press **Ctrl+J** (**Cmd+J** on macOS) or choose **Integrated terminal** in Commands. Each window has one shell session, started in the active folder. Windows uses PowerShell without profiles. Linux and macOS use your configured shell or `/bin/sh`.

- **Hide** or **Ctrl+J** keeps the shell running. Reopen it to resume in the shell's own working directory, even after switching tabs. **End session** stops the shell. Open the terminal again to start in a different folder.
- **Ctrl+C** interrupts a command. **Ctrl+Shift+C** copies the visible screen. **Ctrl+V** pastes a single line of plain text up to 16 KiB. Press Enter to run it.
- Scroll with the mouse wheel or **Shift+Page Up/Down**. The fixed 80 × 18 terminal keeps up to 2,000 lines of scrollback. Use the external terminal for applications requiring a larger screen.
- Shell commands run with your user permissions and bypass FilePika's undo history. Press **F5** in the file browser to refresh after changing files.

### External terminal

Press **Ctrl + backtick** to open an external terminal in the active pane's folder. Right-click a folder and choose **Open in Terminal** to start there instead. Terminal actions are unavailable in temporary archive views.

| Platform | Terminal |
| --- | --- |
| Windows | Windows PowerShell in a new console without loading a profile |
| macOS | Terminal.app |
| Linux | `xdg-terminal-exec`, `x-terminal-emulator`, or an installed GNOME Terminal, Konsole, Xfce Terminal, Kitty, Alacritty or xterm in a standard binary directory |

## Updates

Official standalone builds check GitHub for newer stable releases at startup and every six hours while open. In **Settings → Updates**, choose whether to check automatically. **Install signed updates automatically** is off by default. Turn it on to download and install verified updates in the background on a scheduled check. Turning checks off also suspends automatic installation. Microsoft Store packages use Store updates. Development builds support manual checks only.

To update manually, use **Check now** or **Check for updates** in the command palette, then **Download and install**. FilePika checks the [Ed25519 signature](CODE_SIGNING.md#desktop-update-signatures) on the release manifest before offering an update. It matches your OS, CPU and Standard or Media edition, then checks the downloaded size and SHA-256 against the signed entry before unpacking. Missing signatures and mismatches stop the update. Staging requires write access beside the installed application.

**Large updates** stream to disk without a fixed package size cap on Windows, macOS and Linux. Keep room for the cached download, the verified package and any extracted files. FilePika still rejects empty packages, unexpected byte ranges and downloads whose size differs from the signed manifest.

**Upgrading from v0.2.23 or earlier** — Older desktop updaters reject packages larger than 256 MiB. If your installed version cannot fetch a larger release, [download the matching edition manually](https://github.com/ImanFallahzadeh/FilePika/releases/latest) once. Linux updaters through v0.2.19 also limited the unpacked executable to 256 MiB, and v0.2.20–v0.2.23 used 384 MiB.

**Interrupted downloads** resume from the saved byte when you retry the same package, even after reopening FilePika. Settings shows download progress and retry delays. Temporary network errors trigger up to four retries with 1, 2, 4 and 8 second delays. A server can request a longer wait. The package has no total time limit. Each network read has a 30–180 second timeout that adapts to observed speed and retry count. If the server ignores the requested range, FilePika starts over. The complete package must still match the signed SHA-256 digest.

Keep FilePika open until installation finishes. Close and reopen it when convenient. The previous executable or macOS app bundle stays beside the new one with a versioned `.bak` suffix. You can remove that backup after confirming the new version works. Linux updates replace the executable only.

## Settings and personalization

Open **Settings** in the sidebar or press **Ctrl+,** (**Cmd+,** on macOS). Changes save automatically. Press Esc or Enter to close the panel.

- **Appearance** applies to all panes immediately. Pick dark or light mode, an orange, blue, mint or violet accent, and standard or compact list spacing. Recursive search keeps space for the parent folder.
- **Browsing** lets you start in Home, Downloads or Documents. An explicit launch path takes priority. An unavailable startup folder falls back to Home.
- Choose list or grid, preview visibility and hidden files for new tabs. Existing tabs keep their own view. Saved bookmarks restore their own hidden-file setting.
- Turn off **Record recents and file history** to stop recording recent files and local operations. Use **Clear** in Recent files to remove existing history.

Preferences live in `FilePika/settings.json` under the user configuration directory. FilePika imports the previous theme when no settings file exists. **Reset to defaults** restores the original preferences, including recording recent files, and preserves favorites, bookmarks and history.

## Favorites, bookmarks and recent files

The sidebar is shared across tabs and panes. Click a section heading to collapse it. Click a saved folder to open it in the active pane or Ctrl+click to open it in a new tab.

| Section | How to use it |
| --- | --- |
| Favorites | Select files or folders and press **Ctrl+Shift+D** or use the right-click menu. With nothing selected, this toggles the current folder. A mixed selection adds any missing favorites. Repeat to remove the group. |
| Bookmarks | Press **Ctrl+D** or click the bookmark icon by the path to save the current folder, filter, search mode and hidden-file setting. Repeat to remove the bookmark. Right-click a folder to bookmark it directly. |
| Recent files | The last 20 files handed off successfully to the operating system appear newest first. The sidebar shows four at a time until you click **Show all**. Previews and folder visits are excluded. |

Click **×** beside an entry to remove its shortcut. **Clear** removes the recent history only. Neither action changes the files. FilePika tracks renames and moves made within the app, including changes to parent folders. Moving items to Trash removes their shortcuts. External changes can leave stale shortcuts.

These lists are saved locally in plain text in `FilePika/library.json` under the current user's local data directory. This includes file paths and bookmarked search terms.

## Tags, colors and smart folders

Select local files or folders and press **Ctrl+Shift+G** (**Cmd+Shift+G** on macOS) or choose **Tags & colors** from the context menu. Enter a single-word tag, choose a color and press Enter. Use **Add** or **Remove** to change an existing tag on the selection. Click a tag name to change its color across the library. List and grid views show up to three color dots per item.

Click a sidebar tag to search the active Instant Search index. Combine tags and filters, for example `tag:work tag:review ext:pdf path:reports`. Choose **Save smart folder**, give it a name and press Enter. Open it from the sidebar to run the saved query against the current index. Results follow live index updates. The **×** removes only the saved query.

Tags are local to FilePika and follow moves and renames performed in the app. External renames can leave tags at the old path. Changing the indexed scope changes which results are available in smart folders.

## Local AI Assistant

Press **Ctrl+Shift+I** (**Cmd+Shift+I** on macOS) or choose **Local AI Assistant** in Commands or the selection menu.

| Goal | How to use it |
| --- | --- |
| Generate text | Type a prompt and click **Generate** or press **Shift+Enter**. Only the prompt goes to the model. |
| Ask about selected files | Select 1–12 files and click **Ask files** with a question, or leave it blank and choose **AI summary**. Check the extracted passages below the response. Press **Esc** to cancel. |
| Search by name and metadata | Type `PDFs in reports over 2 MB last week` or `photos tagged travel last 7 days`. Check the translated filters and press **Enter** to open Instant Search. Index a folder there first if needed. |
| Summarize documents | Select up to 12 files. Leave the input blank and press **Ctrl/Cmd+Enter**. Use **Prev** and **Next** to browse excerpts. |
| Find evidence | Ask `When is the payment deadline?` and click **Find passages**. Matches use shared words and show up to three source passages per file. |
| Organize files | Choose **Review rename** to edit a keyword-based name that keeps the extension. **Review group tag** opens Tags & Colors for the selection's matching category. Review and confirm each action or press **Esc** to cancel. |

Official Standard and Media builds for Windows x64, Linux x64 and macOS (Intel and Apple Silicon) include [SmolLM2-135M-Instruct](https://huggingface.co/HuggingFaceTB/SmolLM2-135M-Instruct) in [Q4_0 GGUF format](https://huggingface.co/bartowski/SmolLM2-135M-Instruct-GGUF) and a CPU-only [llama.cpp](https://github.com/ggml-org/llama.cpp/tree/b6500) runtime. Both work offline from first launch. Allow about 100 MB of temporary disk space per generation. See **SmolLM2 · Licenses** in the assistant for Apache 2.0 and MIT notices.

The small English model generates up to 192 tokens per request. It can make mistakes or follow misleading text in documents. It cannot perform file operations. File questions use at most 2,304 bytes of excerpts in total. Narrow your selection for more context. **Copy answer** copies generated text. **Copy text** copies an original excerpt.

Search filters and extractive summaries work independently using English search rules, TextRank sentence scoring and keyword-based categories. It uses the existing document and OCR readers with the [same format and size limits](#full-text-search-and-offline-ocr). Summaries rank up to 128 distinct passages of up to 400 characters. Questions reserve space for later matches. Extracts can omit context, so check the original before acting. No language model download, API key or content index is required.

### Building with offline generation

From the repository root, run `python packaging/llm/build.py` (use `python3` on Unix) with CMake, a native C++17 compiler, curl and tar on PATH. The build fetches pinned source and model archives, verifies their SHA-256 hashes and builds a static CPU helper. Set `FILEPIKA_LLM_DIR` to the absolute path of `target/llm` before running Cargo. Use `cargo test --locked -p filepika -- llm::` to exercise the embedded model. Development builds without this variable retain search and extractive tools. Official release builds require the bundle.

For older Linux builds, see [large updates and manual upgrades](#updates).

## Instant Search

Open **Instant Search** in the sidebar or press **Ctrl+Shift+F** (**Cmd+Shift+F** on macOS). Choose **Index this folder** for the active folder and its descendants, or **Index local drives** for a wider search. On Windows, the latter covers fixed drives. Each completed scan replaces the previous scope. Hidden entries and symbolic links are skipped.

You can close the panel during indexing. The last complete index stays searchable until the new one is ready. On the first search after restarting FilePika, a background scan reconciles changes made while the app was closed.

After indexing, FilePika watches the selected locations while the app runs. Windows combines directory notifications with the NTFS USN journal where available. macOS uses FSEvents and Linux uses inotify. The panel shows the active backend. If monitoring pauses or a watcher is unavailable, press **F5** to rescan and reconnect. **Clear index** stops monitoring and removes cached entries.

Try `invoice path:work ext:pdf size:>1mb after:2026-01-01`. Name fragments and paths are case-insensitive. Results show up to 200 matches. Use the arrow keys or mouse wheel to select, **Enter** to open, **Ctrl+Enter** to open the containing folder, and **Esc** to close.

### Full-text search and offline OCR

1. Open a folder and press **Ctrl+Shift+F** (**Cmd+Shift+F** on macOS). Choose **Contents + OCR** or open **Full-text search & OCR** from Commands.
2. Choose **Index this folder + OCR**. The scan runs in the background and skips hidden entries and links. You can close the panel during the scan. Cancellation preserves the previous index.
3. Enter words from a document or screenshot. Each word matches a prefix and all words must match. Results show up to 200 ranked files with highlighted excerpts. **Enter** opens a file. **Ctrl+Enter** opens its folder.
4. Press **F5** to refresh after changes. FilePika reuses text for unchanged paths with matching size and modification time. Indexing another folder replaces the content search scope. Name search and its live watchers are independent.

Supported formats include UTF-8 text, Markdown, source code, CSV, DOCX body text, XLSX worksheet values, and PDFs. Pages without extractable alphanumeric text use OCR. Image OCR reads PNG, JPEG, BMP, WebP, TIFF and GIF (first frame). Recognition quality depends on the scan. Limits are 1 MiB for plain text, 32 MiB for other inputs, 24 megapixels for images, the first 100 PDF pages and up to 1 MiB of extracted text per file. Protected, unsupported or unreadable files may be skipped.

**Privacy.** Index only trusted folders. FilePika saves extracted text and file paths in an unencrypted local SQLite database. **Clear content index** removes the indexed content. Turning off **Record recents and file history** pauses content indexing and search without clearing the database.

Both Standard and Media releases bundle Tesseract 5.5.1, Leptonica 1.85.0 and English and Persian models. No OCR installation or runtime model download is required. For development, run `bash packaging/build-ocr.sh` from the repository root with CMake, Node.js and a C++ toolchain (Git Bash and Visual Studio on Windows). Set `FILEPIKA_OCR_DIR` to the absolute path of `target/ocr` before building. Run FilePika with `--check-ocr` to test the embedded engine. Development builds without this variable still index native text. See [the build script](packaging/build-ocr.sh) for source URLs and SHA-256 checksums. Releases include `OCR-licenses.tar.gz`.

## Search, sorting and properties

Type to filter the open folder. For a deeper search, click **Search** or press **Ctrl+F** and type a filename or filters. **Esc** stops the search and returns to the original folder. In search mode Ctrl+V pastes query text. Use the toolbar for file paste.

Try `report ext:pdf,txt size:>1mb after:2026-01-01 before:2027-01-01` to find matching reports modified during 2026.

| Filter | Behavior |
| --- | --- |
| `annual report` | Both words must occur in the name, in any order and regardless of case. |
| `ext:jpg,png` | Match either extension. |
| `size:>1mb size:<5mb` | Strict bounds on file size. Use whole numbers with B, KB, MB, GB, KiB, MiB or GiB. A number alone means exact bytes. |
| `after:2026-01-01` | Modified on or after this local date. |
| `before:2027-01-01` | Modified before this local date. |

Results appear in batches and show relative locations. The scan respects the hidden-items setting, skips links and stops at 10,000 matches. Narrow the query if the limit is reached. Selecting a folder and its descendants processes the folder once, including its contents.

**Sort** by clicking Name, Type, Modified or Size in list or grid view. Click again to reverse the order. Folders stay first. Each tab keeps its own sort order. Size sorting uses file sizes and leaves folders ordered by name.

**Properties** opens with Alt+Enter or right-click → Properties. Select a single item or clear the selection for the current folder. Copy the full path, inspect timestamps and check the read-only flag. Folder totals include hidden items. Links and unreadable items count as skipped. Escape closes the panel and cancels a pending size scan.

### File integrity

Select a single local file and press **Alt+Enter**. Under **File integrity · SHA-256**, each check reads the file again in the background. Close Properties to stop a scan.

- **Calculate** computes the hash and checks a neighboring checksum if present. For example, `report.pdf` uses `report.pdf.sha256`. **Copy hash** copies the full 64-character value.
- **Compare clipboard** accepts a SHA-256 value or one sha256sum line naming this file. Copy the expected value from a trusted source before comparing.
- **Save .sha256** creates a checksum beside the file without overwriting an existing one. A matching local checksum can detect changes since you saved it. Anyone who can replace both files can also update the checksum.

## Smart Cleanup · Shift+F8

Open **Smart Cleanup** from Commands, Storage Center or the disk analysis tools. Choose a scope to run a read-only scan in the background. Age means time since the last modification. FilePika cannot tell when you last used a file.

| Scan | Suggestions |
| --- | --- |
| This folder | Empty subfolders, temporary and partial downloads unchanged for 7 days, and files of at least 100 MiB unchanged for 90 days |
| Downloads | The same checks plus downloads unchanged for at least 30 days |
| Temp | Files unchanged for at least 7 days in the OS temporary directory |
| App caches | Files unchanged for at least 30 days in recognized cache folders under Windows Local and Roaming AppData, macOS user Caches or the Linux user cache |

**Stale cache** flags possible leftovers when the scan finds no newer file in the same top-level app folder for 180 days. This does not establish whether the app is installed. Close affected apps and review paths carefully. Hidden dot entries, links, reparse points, protected locations and unreadable items are excluded. Results are limited to 50,000 suggestions per scan root.

Nothing starts selected. Filter by category, select individual rows or **Select filtered**, then choose **Review selection** to see all selected paths across filters. **Esc** goes back. **Move to Trash** checks items again and skips detected changes, including folders that now have contents. Cancel stops remaining operations. Completed moves clear FilePika undo and redo. Restore items from **Recovery Center** where supported or use system Trash.

The report shows logical bytes moved, skipped items and unprocessed items. Moving files to Trash may leave available disk space unchanged. Smart Cleanup never empties Trash. Existing Recovery Center retention settings still apply.

## Storage Center · Shift+F9

Open **This PC → Storage Center** or find **Storage Center** in Commands on Windows, macOS and Linux.

- **Live I/O** graphs the last 60 samples of read and write activity in MiB/s. Select a mounted volume to see its OS counters. Some volumes share device counters or expose no counters.
- **Drive health** checks physical devices about once a minute while the panel is open. It uses Windows Storage, macOS diskutil or Linux sysfs. Standard and Media releases include `smartctl` 7.5 for SMART reports on Windows x64, Linux x64 and macOS (Apple Silicon and Intel). No separate installation is required. The release includes the smartmontools source, license and build script. Device support and permissions determine which temperatures, power-on hours, NVMe endurance estimates and media or sector errors appear. The same device can have both OS and SMART reports. Missing data gives no assurance of drive health.
- **Benchmark** uses the displayed folder independently of the graph selection. Choose a writable local folder outside synced directories. **Run benchmark** creates a new temporary file (64, 256 or 1024 MiB), performs sequential 1 MiB writes and reads, then 1,024 random 4 KiB writes and reads each at queue depth one. Each write phase includes a flush. Direct mode requests OS cache bypass. Buffered mode can measure cache speed. Compare results using the same settings.
- **Esc** cancels a running benchmark after the current I/O completes. FilePika removes the temporary file on normal completion and cancellation. **History** keeps the latest 20 completed runs locally unless private mode is enabled.

## Duplicate File Finder and Disk Usage Analyzer

Open a local folder, then press **F8** for duplicates or **F9** for disk usage. Both tools are also in **Commands**. They scan the active folder and its descendants in the background, including hidden files regardless of the current filter. Links, reparse points, special files and inaccessible entries are skipped. Archive views are excluded.

- **Duplicate File Finder** groups nonempty files by size, then compares SHA-256 hashes for matching sizes. Groups appear largest first. Click a path to reveal it in the system file manager. The scan leaves all files in place.
- **Disk Usage Analyzer** shows the relative sizes of the 12 largest entries and groups the remainder under **Other**. The list includes every scanned entry at the current level. Click a folder in either view to explore it, press **Backspace** to go up, or click a file to reveal it.

Sizes are logical bytes per path. Hard links can appear in the same group and share storage, so totals can differ from actual space on disk. **Rescan** starts again at the original folder. **Esc** cancels the scan or closes the results.

## Grid and preview

Click **Grid** or press <kbd>Ctrl</kbd> + <kbd>G</kbd> to switch between list and grid. Use the arrow keys to move between tiles and hold Shift to extend the selection. Both layouts support drag and drop, right-click actions and image thumbnails.

Click **Preview** or press <kbd>Alt</kbd> + <kbd>P</kbd> to inspect the selection. The panel appears on the right in wide panes and below the files in narrow panes. Select multiple items to see file and folder counts and the combined size of selected files, excluding folder contents.

- **Images** display a still preview and dimensions for PNG, JPEG, GIF, WebP and BMP. Files over 64 MiB and images that exceed decoding limits fall back to an icon and file details.
- **Text and source code** show the first 8 KiB of UTF-8 text. Binary files and unsupported formats show file details.
- **Refresh** with F5 after editing files in another app. Thumbnails are generated in the background and cached in memory.

### Quick Look

Select a local file in list or grid view and press **Space**. You can also choose **Quick Look** from the context menu or command palette. Space remains available for typing in active search filters. Use the left and right arrows to cycle through visible files in display order. Press **Space** or **Esc** to close the viewer and stop playback.

| Preview | Controls |
| --- | --- |
| Images | **+** and **−** or Ctrl/Cmd + wheel zoom from 25% to 400% of fit. **0** resets the view. **R** rotates clockwise. **S** starts or stops the three-second slideshow, skipping other file types. |
| PDF | **↑** and **↓** or Page Up and Page Down change pages. Zoom works like image zoom. Pages are rendered on demand for PDFs up to 128 MiB. |
| Audio and video | **K** plays or pauses. **J** and **L** seek ten seconds. Click the timeline to jump or use the volume controls. Playback starts paused. |
| Text and code | Scroll UTF-8 source with line numbers and syntax highlighting for recognized languages. The preview is limited to 64 KiB or 1,200 lines. Very long lines are shortened. |

Image rotation and zoom affect the preview only. Password-protected PDFs require a separate reader. Built-in audio decoding covers common formats such as MP3, WAV, FLAC and Ogg Vorbis.

**Video setup** — Choose **Media** for offline video previews with FFmpeg and FFprobe included, or **Standard** for a smaller download. Updates preserve this choice. Standard requires both `ffmpeg` and `ffprobe` on PATH. Install them from a trusted [FFmpeg distribution](https://ffmpeg.org/download.html) and restart FilePika. On macOS, the viewer also checks the Homebrew bin directories. Video is decoded into a 960 × 540 preview at 24 fps with a stereo audio track when available.

Media runs separate [FFmpeg](https://ffmpeg.org/) 8.1.4 executables under LGPL 2.1 or later. The Media tools link [LAME 3.100](https://lame.sourceforge.io/), [libvpx 1.15.2](https://github.com/webmproject/libvpx) and [Opus 1.5.2](https://opus-codec.org/) statically. Releases include the FFmpeg source archive, FFmpeg-LICENSE.txt, Media-codecs.tar.gz (codec sources and notices) and build-ffmpeg.sh. Codec support varies by build. To rebuild Media on the target architecture, run `bash packaging/build-ffmpeg.sh` (MINGW64 on Windows), set `FILEPIKA_MEDIA_DIR` to the absolute native path of `target/media`, then build FilePika normally. Unset it to build Standard.

## FilePika Shelf and clipboard history

Press **Ctrl+Shift+Space** or choose **FilePika Shelf** from the command palette. On macOS you can also use **Cmd+Shift+Space** if available. Right-click a selection and choose **Add to Shelf**, or drag files and folders from different tabs or other apps into the drop area. Duplicate paths and children already covered by a folder are included once.

- **New** starts another shelf. Enter a name and press Enter. Switch with the arrows, rename a shelf, or clear its references before deleting it. Clearing a shelf leaves the originals in place.
- **Pin** opens a floating drop target. Drag its heading to reposition it and choose **Dock** for batch actions. Whether it stays above other apps depends on the desktop window manager.
- Navigate to the destination and use **Copy here**, **Move here** or **Compress**. **Encrypt** creates an encrypted bundle beside the first source. **Share** opens FilePika Connect for review. **Clipboard** copies the group for pasting elsewhere.
- **Clipboard history** shows the last 30 distinct file selections copied or cut in this window, including file selections read on paste or **Add clipboard**. **Copy** restores a group as a copy even if it was originally cut. **Add** collects the group on the active shelf. Text and passwords are excluded.

Shelves persist across launches and refer to live paths. Check the paths before moving files, especially after changes in other apps.

## File Split & Merge

Right-click a local file and choose **Split file**. Set the part size in whole MiB (default 100). FilePika writes numbered raw parts and a **FilePika.fpsplit** manifest to a new **.parts** folder beside the original. Copy that entire folder to the receiving device. The parts are unencrypted.

On Windows, macOS or Linux, right-click **FilePika.fpsplit**, choose **Merge parts** and confirm the output filename. FilePika checks part sizes and verifies the reconstructed SHA-256 before publishing the file beside the manifest. Only merge a set from a trusted source. The checksum detects damage but cannot authenticate the sender. Both operations support cancellation and preserve existing files.

## System clipboard and native drag and drop

- **Copy between apps.** Select files or folders and press Ctrl+C, then paste in FilePika or a compatible desktop file manager with Ctrl+V. On macOS, use Cmd instead of Ctrl. FilePika reads the current file list on paste. Plain text paths are not treated as files. During recursive search, Ctrl+V pastes query text. Use the toolbar for file paste.
- **Cut and paste.** Windows exchanges the preferred move effect with Explorer. On macOS and Linux, FilePika tracks its own cut selection and offers file copies to other applications. File lists copied in other apps are imported as copies on those platforms. If publishing fails, a status message indicates that the selection is available only inside FilePika.
- **Drop into FilePika.** Drag real files from another application onto a folder or the file list to copy them. Normal conflict checks, progress, cancellation and undo apply. Virtual attachments and plain URLs are unsupported.
- **Drag out.** Drag a selection beyond the FilePika window and release over another application. Windows uses Shell drag and drop, macOS and Wayland use GPUI native drag sessions, and X11 uses XDND. The receiving application handles the drop. Operations performed by other apps are outside FilePika's undo history. Linux clipboard access depends on the desktop and compositor.

## Secure Vault

Press **Ctrl+Shift+U** (**Cmd+Shift+U** on macOS) or choose **Secure Vault** from Commands or the right-click menu.

1. Open a local folder. Select files and folders to copy into a new vault, or clear the selection to start empty. Choose a vault name and enter a unique passphrase of at least 12 characters twice. Keep the passphrase somewhere safe. FilePika has no recovery key.
2. Double-click the **.fpvault** file in FilePika or select it and use the same shortcut to unlock it. The panel shows the virtual folders in memory. Choose **Open** to enter a folder and **Up** or Backspace to return.
3. **Add files** and **Add folder** import copies, including hidden items. **New folder** creates a virtual folder. Each change saves the entire vault. Existing names are never replaced. **Remove** needs confirmation and cannot be undone.
4. Select an item and choose **Export plaintext** to write a normal copy outside the vault. Exports can be read by other apps. **Passphrase** changes the current vault's passphrase. Backups and previously shared copies retain their original passphrase.
5. **Lock now** or Esc closes the panel. It also locks after five minutes without keyboard or button activity. If a vault transfer is running, the idle lock waits for it to finish. **Lock & share encrypted vault** closes it and opens FilePika Connect with the encrypted file selected. Share the passphrase separately.

The vault is a single age-encrypted file containing a versioned FilePika directory and file stream. The outer filename and approximate total size are visible. FilePika streams file data and keeps the directory index in memory. Browse 100 items per page. The previous 128 MiB and 4,096-entry caps are gone. Older builds may reject larger vaults. Nesting is limited to 32 levels. Opening and saving read the full vault, and saving needs space for a second encrypted copy. Links, special files and unsupported names are rejected. Imports preserve the originals. Keep a separate backup. If another session changes the vault, lock and reopen before editing. A crash during a save can leave an empty `.fpvault.lock` directory. Remove it only after closing all writers.

### Quick unlock

After opening or creating a vault, select **Windows Hello** (Windows 11) or **Touch ID** (macOS) and verify with the system. For 30 minutes, reopen that vault in the same window and choose the same button to verify again. Windows may offer a Hello PIN. If verification is unavailable or cancelled, use your passphrase. Linux uses the passphrase.

This option keeps the passphrase in process memory even after **Lock now** or an idle lock. Choose **Forget quick unlock**, change the passphrase or close the window to end access early. Only one vault per window can use quick unlock. You need the passphrase after restarting FilePika.

## File encryption

Select a local file, folder or group and choose **Encrypt…** from the context menu or **Encrypt selection** in the command palette. Enter a unique passphrase of at least 12 characters, use Tab to confirm it, and check the output name. FilePika keeps the originals and refuses to overwrite an existing output.

| Selection | Encrypted output | After **Decrypt…** |
| --- | --- | --- |
| `notes.txt` | `notes.txt.age` | `notes.decrypted.txt` |
| Folder `Work` | `Work.tar.age` | `Work.decrypted.tar` |
| Multiple items | `<first item>.tar.age` | `<first item>.decrypted.tar` |

Output goes beside the first selected item. For bundles, open the decrypted TAR with FilePika to browse or extract it. The TAR preserves names, directories and contents, including hidden files. Links and special files are rejected. Original permissions and timestamps are not preserved.

FilePika uses the [age Rust library](https://docs.rs/age/0.13.0/age/) in binary passphrase mode. Public-key recipients and armored text are unsupported. The output filename is visible. Keep your passphrase separately, as FilePika has no recovery key. Encryption does not erase plaintext originals. Decryption creates plaintext on disk. Press Esc to cancel a transfer. Key derivation can take time to finish before cancellation takes effect.

## Plugins

Select local items and open **Plugins…** from the context menu or command palette. **Summary** reports item names and sizes. **Numbered** previews numbered filenames. Review every proposed name before clicking **Apply renames**. Use **Ctrl+Z** to undo the batch.

Choose **Open plugins folder** to open `FilePika/plugins` under your configuration directory in a new tab. Add a trusted UTF-8 [Rhai expression](https://rhai.rs/book/) and reopen the panel. FilePika reads scripts during discovery and runs a preview only when you select a plugin.

| Filename suffix | Return value per item | Example |
| --- | --- | --- |
| `.report.rhai` | One line of text | [Summary](plugins/Summary.report.rhai) |
| `.rename.rhai` | A single filename including its extension | [Numbered](plugins/Numbered.rename.rhai) |

A plugin receives `name`, `index` (starting at 1), `folder` (boolean) and `bytes` (−1 if unknown). For example, save this expression in `Prefix.rename.rhai` to prefix file names while leaving folders unchanged.

```rhai
if folder { name } else { "Reviewed-" + name }
```

Plugins have no FilePika API for reading file contents, running shell commands or making network requests. Module imports, dynamic evaluation and loops are disabled. Limits include 64 custom plugins, 16 KiB per script, 1,000 items per selection and 5,000 operations per item. Scripts run in the app process. Review their source before installing.

## Archives

| Action | How to use it |
| --- | --- |
| Create ZIP or 7z | Select one or more files or folders, right-click **Compress…**, and type a name ending in `.zip` or `.7z`. Press Tab to add an optional password. ZIP names stay visible. Password-protected 7z archives also encrypt names. |
| Browse | Open a ZIP, 7z, unencrypted RAR, TAR, TAR.GZ or TGZ file. Enter a password if needed and press Enter. Preview items in the read-only tab, copy them or drag them to another pane. |
| Extract | Right-click **Extract here** for the current directory or **Extract to…** for a new folder beside the archive. Existing items are never overwritten. |

Browsing unpacks a temporary copy on disk, including decrypted contents. FilePika keeps it until app exit so clipboard paths remain usable. The unpacked size limit is 2 GiB for browsing and 16 GiB for extraction, with up to 100,000 entries. RAR support depends on the compression method. Split archives and links are unsupported.

Use **Cancel** or Esc during processing. FilePika stages output before publishing it. **Extract here** checks names first, but a filesystem error during the final moves can leave some items in place. Archive creation and extraction have no Undo.

## File operations

**Select multiple items.** Ctrl+click (Cmd+click on macOS) toggles a row. Shift+click selects a range. Ctrl+Shift+click adds a range. Shift+Up and Shift+Down adjust the range from the keyboard. Ctrl+A selects all visible rows in the active tab.

**Right-click** a selected row to act on the group. Right-click a different row to act on that item alone. Right-click empty space for folder actions. Press Esc to dismiss the menu.

**Drag within FilePika** onto a folder or into the other pane's file list to copy. Hold Shift when dropping to move. Dropping back into the source directory does nothing.

Copy, cut, rename and Trash support multiple items. A batch stops at the first error. Completed changes stay in place and a partial cut keeps the remaining paths on the clipboard.

**Bulk rename** — Select multiple local items and press **F2** or choose **Bulk rename** from the context menu. The preview shows the first 100 changes in display order. Use `{name}` for the original stem and a number in braces for the counter. For example, `Trip-{007}` turns two JPEGs into `Trip-007.jpg` and `Trip-008.jpg`. Files keep their last extension and folders keep their full name with `{name}`.

Choose **Replace** for literal, case-sensitive substitutions or **Regex** for regular expressions. Tab switches between fields. For example, find `^IMG_(\d+)$` and replace with `Trip-$1` to turn `IMG_0042.jpg` into `Trip-0042.jpg`. An empty replacement deletes matched text. Review the preview before pressing Enter. Use **Ctrl+Z** to undo.

Press **Enter** to apply or **Esc** to cancel. Duplicate names in the same folder are rejected case-insensitively. FilePika checks for occupied destinations before starting, so swaps require an intermediate name. **Ctrl+Z** undoes the completed changes together.

Use the toolbar or these shortcuts. The toolbar shows progress and errors. You can keep browsing while a transfer runs.

| Action | Shortcut | Behavior |
| --- | --- | --- |
| New folder | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>N</kbd> | Type a name and press Enter. |
| Rename | <kbd>F2</kbd> | Edit a single name or preview a pattern for multiple items. |
| Copy or cut | <kbd>Ctrl</kbd> + <kbd>C</kbd> or <kbd>Ctrl</kbd> + <kbd>X</kbd> | Put the selected files and folders on the system clipboard. |
| Paste | <kbd>Ctrl</kbd> + <kbd>V</kbd> | Copy or move into the active folder. A successful cut clears the clipboard. |
| Move to Trash | <kbd>Delete</kbd> | Confirm the selection or press Esc to cancel. |

### Transfer progress and history

### Workspaces and named tab groups · F12

- **Workspaces** saves all panes, the split state, active pane and tab, folder paths, sorting, hidden files, grid/list, icon size and preview visibility. **Restore** replaces the current layout. Save it first if you want to switch back.
- **Named tab groups** saves the active pane’s folder tabs. **Add tabs** appends them to the active pane with their group name. Existing tabs stay open.
- Type a name and press Enter or click **Save**. Repeat Save to replace an existing name. Click **Delete** twice to remove a saved layout. Missing folders are skipped and archive views are excluded. If no folders are available, the current layout stays open.
- Named layouts are stored separately from automatic startup session restore.

### Transfer queue · F10

While a local copy or move is running, use Ctrl+C or Ctrl+X followed by Ctrl+V, or drag another selection to a folder. Each batch keeps its source paths and destination and starts in submission order. Open **Queue** to remove a waiting batch, clear all waiting transfers, pause after the current batch, or resume. Closing the panel keeps transfers running.

- **Pause now** stops the current batch at the next checkpoint. **Resume now** continues from that point. **Pause after current** only holds waiting batches. **Run next** moves a waiting batch to the front.
- **Copy limit** applies to the current and subsequent local copies in this window. Choose 256 KiB/s, 1, 5, 10 or 50 MiB/s, or Unlimited. Same-volume moves are filesystem renames and have no byte stream to throttle.
- **Background** minimizes FilePika. Closing a window during an active transfer also minimizes it. A paused transfer or conflict needs your attention before closing. Restore the window to respond to prompts. Transfers require the application to stay running and do not resume after process termination or reboot.

An error or cancellation pauses the remaining queue. **Resume** starts the next waiting batch. Retry any unfinished items from the stopped batch separately. Each successful batch has its own undo entry. The queue lives in the current window and excludes network, archive and folder sync jobs.

The toolbar shows the current item, batch count and **Cancel** button. Copies also show the current filename and bytes transferred against the size of the current file or folder. Each top-level item gets an equal segment of the progress bar.

| Action | Shortcut | What happens |
| --- | --- | --- |
| Cancel | <kbd>Esc</kbd> | Stop at the next checkpoint. FilePika discards the unfinished copy and keeps completed items. A filesystem move or Trash request already in progress can finish. |
| Undo | <kbd>Ctrl</kbd> + <kbd>Z</kbd> | Reverse the last batch of creates, renames, copies or moves. |
| Redo | <kbd>Ctrl</kbd> + <kbd>Y</kbd> or <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>Z</kbd> | Repeat an undone batch. A new successful operation clears redo. |

Both panes share up to 50 undo batches for the current session. Undo removes a newly created folder only while it is empty. Undoing a copy checks its contents against a SHA-256 fingerprint before sending it to system Trash. Redo requires the original source with matching contents. If a name is taken, resolve the conflict and retry the remaining items.

**Direct Trash actions** clear the undo and redo stacks after the first successful removal. Use the operating system's Trash or Recycle Bin to restore those items.

**Try it across panes.** Select a file, press Ctrl+C, switch panes with Tab, navigate to a different folder and press Ctrl+V. Both panes share the same clipboard.

### Name conflicts during local transfers

When a copy or move encounters an existing name, FilePika shows the incoming and existing paths and file sizes. Choose an action to continue.

| Action | Result |
| --- | --- |
| Keep Both | Use an available numbered name like `report (2).pdf`. |
| Skip | Leave both items untouched and continue. Skipped cuts stay on the clipboard. |
| Replace | Send the previous item to Trash. **Replacing a folder replaces its entire tree.** Undo reverses the incoming transfer. Recover the previous version separately from Trash. |
| Cancel batch or Esc | Stop the batch and pause waiting transfers. Completed items stay in place. |

**Apply to all** remembers the action for the rest of the current batch. Replacing files and replacing folders require separate decisions. Replace is unavailable for overlapping paths and file/folder mismatches. Sync, archives and remote transfers retain their own conflict handling.

Copying within the same folder adds a `Copy of ` prefix. Folder copies include hidden entries. Transfers reject links, Windows reparse points and special files. Cut requires a filesystem that supports an exclusive rename. To move between drives, copy first and check the destination before trashing the original.

## Multi-pane layouts

Click **Dual pane** in the sidebar or press <kbd>F6</kbd> to put two folders side by side. The second pane starts in the current folder. Each pane has its own tabs, navigation history, selection and filter.

| Action | Control |
| --- | --- |
| Switch the active pane | Click inside a pane, press <kbd>Tab</kbd> to move forward or <kbd>Shift</kbd> + <kbd>Tab</kbd> to go back |
| Toggle the 2 × 2 layout | <kbd>Shift</kbd> + <kbd>F6</kbd> or **Four panes** in the split toolbar. **Two panes** keeps the active row visible. |
| Open a folder on the other side | <kbd>Alt</kbd> + click a folder, or select it and press <kbd>Alt</kbd> + <kbd>Shift</kbd> + <kbd>Enter</kbd> |
| Return to one pane | <kbd>F6</kbd> keeps the active pane visible |

The accent line marks the active pane. Sidebar actions and keyboard shortcuts apply there. F6 restores the previous split layout. Hidden panes keep their tabs. Workspaces and session restore remember the layout. Alt+click and automation rules use the opposite pane in the active row.

### Compare and sync folders

Open separate local folders and press <kbd>F7</kbd> or click **Compare**. The active row is selected initially. In four-pane mode you can choose any two numbered panes. The first number is the left side of the comparison, the second is the right. Filter by **Left only**, **Right only**, **Changed** or **Type mismatch**. Return to **All** to enable sync. FilePika compares relative paths and file contents in the background. The scan covers both folder trees, including hidden items, regardless of search filters. A folder missing from one side appears as a single row for its entire tree.

Choose **Left → Right** or **Right → Left** to copy missing items in one direction. **Sync both** fills gaps on both sides in one undoable batch. Existing files stay in place. Different contents or a file and folder sharing a path appear as conflicts for manual review. Run Compare again to check the result. Sync never propagates deletions or overwrites existing items.

**Rescan** refreshes the preview. **Esc** cancels a scan or transfer. If a source changes after preview, the copy stops and completed copies remain undoable as one batch. Scans read file contents and can take time on large folders. Nested roots, archives, links and special files are unsupported.

### Visual diff viewer

Select two files in a pane and choose **Compare files** from the context menu, or press **Shift+F7**. The shortcut also works with one file selected on each side of the active row. In folder comparison, choose **View diff** on a changed file. **Esc** returns to the same filtered results.

The read-only viewer aligns UTF-8 text side by side and highlights added and removed lines. Binary files appear in 16-byte rows with hexadecimal offsets. Use **↑** and **↓** to jump between changes, **Swap** to reverse the sides, or click a row for details. Each file is limited to 2 MiB and text to 100,000 lines. Details show up to 4,096 characters per line.

## Recovery Center · F11

Open **Recovery Center** from the sidebar or command palette. To start with one file or folder, right-click it and choose **Versions & backup**.

### Recycle Bin

- Select a trashed item for a short text or metadata preview. **Restore** uses the original folder when available. **Restore to…** lets you choose another existing folder. A name collision stops the operation. The destination may need to be on the same volume.
- Windows uses the system Recycle Bin and Linux uses the freedesktop Trash. On macOS FilePika reads the home volume’s `~/.Trash` when permitted. Dates there are approximate. Original paths are available for items FilePika could track when moving them to Trash. For other items choose **Restore to…**.
- **Delete…**, **Empty bin…** and **Clean 30+ days…** require confirmation. Permanent deletion cannot be undone. Emptying the bin includes other apps’ listed items.
- **Auto-clean** is off by default. After explicit confirmation it checks daily while running and permanently removes eligible items after 30 or 90 days. It excludes items trashed before activation and items without a known deletion date. On macOS only tracked items qualify. Use **Turn off** to stop future cleanup.

### File versions

**Save version** copies the selected file or the regular files in a folder into local app data. **Before replace** optionally saves a version before FilePika resolves a local transfer conflict with **Replace**, including **Apply to all**. If that backup fails, replacement stops. This setting does not intercept edits by other programs.

Choose a version and **Compare to current** to open Visual Diff, or restore its contents. FilePika checks SHA-256 before publishing the copy and adds a numbered suffix if the original name is occupied. Restore individual files, including deleted ones, from **Show all**. Snapshots keep file contents and source paths. They do not reproduce permissions, links, empty directories or a complete filesystem image.

### Automatic backup

1. Select one local file or folder. Open **Recovery Center → Automatic backup**.
2. Choose 5 minutes, hourly or daily. Use **Choose destination & start…** and select a separate trusted folder, ideally on another drive. FilePika creates a **FilePika Backups** directory there and runs the first backup.
3. Select a schedule to check its last result, **Run now** or **Stop schedule**. The scheduler checks once a minute while FilePika runs and catches up after restart. An unavailable destination shows a failed run. Reconnect it and choose **Run now**.
4. Use **File versions → Open backup…** to connect an existing **FilePika Backups** folder after reinstallation.

Backups include hidden files. They are **unencrypted** and store full copies of changed files. They skip unchanged contents and retain versions until you delete them, even after you stop a schedule. Allow enough space. Disabling **Settings → Browsing → Record recents and file history** pauses scheduled jobs, pre-replace protection and auto-clean. Manual snapshots still work.

### File History

Open **File History** from the sidebar or command palette. Type a path, operation or date to filter the last 200 completed local steps. Each entry shows the local time and the affected paths. Sync, automation, undo and redo have separate labels. Skipped or failed steps, remote transfers, archive jobs, external changes and terminal commands are excluded.

**Clear history** erases the log and leaves files and undo available. Turn off **Settings → Browsing → Record recents and file history** to stop adding entries. This log stores paths and actions, not file versions.

### Automation Rules

1. Press **F6** and open two local folders. Select the source pane, then open **Automation Rules** in the sidebar or command palette. Verify the direction or click **Swap**.
2. Enter extensions such as `pdf, docx`, choose **Copy** or **Move** and click **Preview**. Rules check regular files directly inside the source. Hidden files, links, subfolders and occupied destination names are skipped. Use Copy across drives.
3. **Save rule** stores the definition without enabling it. **Copy now** or **Move now** applies the preview to all matches. The list shows the first 100 names.
4. **Watch new files** saves the rule and starts monitoring for this window session. Existing files stay in place. FilePika checks every four seconds and waits for a new file to have the same identity, size and modification time across two scans. A writer can still resume later, so use a completed-downloads folder.

Use **Pause** to stop a watch or **Remove** to forget the rule. Undo pauses all watches to avoid moving restored files again. Saved rules start paused after restart. Preview a saved rule to run it or enable watching again. A destination cannot be the source of another active rule. Rules use the regular local transfer engine, with progress, cancellation and undo.

## Tabs

Use **+** to open the current folder in a fresh tab. Click the tab title to switch, or **×** to close a tab. When the strip fills up, use the arrows to reach other tabs. The last tab stays open.

| Action | Shortcut |
| --- | --- |
| Open the current folder in a new tab | <kbd>Ctrl</kbd> + <kbd>T</kbd> |
| Open a folder in a new tab | Middle-click a folder row, or <kbd>Ctrl</kbd> + <kbd>Enter</kbd> on a selected folder |
| Next or previous tab | <kbd>Ctrl</kbd> + <kbd>Tab</kbd> or <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>Tab</kbd> |
| Jump to a tab | <kbd>Ctrl</kbd> + <kbd>1</kbd> through <kbd>8</kbd>, or <kbd>Ctrl</kbd> + <kbd>9</kbd> for the last tab |
| Close the active tab | <kbd>Ctrl</kbd> + <kbd>W</kbd> |
| Reopen the last closed folder | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>T</kbd> |

FilePika remembers up to ten closed folder paths while the window is open. Reopening a path starts a fresh tab.

## Keyboard guide

| Action | Shortcut |
| --- | --- |
| Choose a folder | <kbd>Ctrl</kbd> + <kbd>O</kbd> |
| Settings | <kbd>Ctrl</kbd> + <kbd>,</kbd> |
| Command palette | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>P</kbd> |
| Cloud storage | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>K</kbd> |
| Network drives and servers | <kbd>Ctrl</kbd> + <kbd>K</kbd> |
| File Conversion Studio | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>M</kbd> |
| FilePika Shelf | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>Space</kbd> |
| Secure Vault | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>U</kbd> |
| Local AI Assistant | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>I</kbd> |
| FilePika Connect | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>S</kbd> |
| Open terminal here | <kbd>Ctrl</kbd> + <kbd>&#96;</kbd> |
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
| [File operations](crates/filepika-core/src/operations.rs) | Name checks, staged copies, exclusive moves and system Trash |
| [Commands](crates/filepika/src/panes/commands.rs) | Toolbar, confirmation dialogs, clipboard and refresh after changes |
| [Browser](crates/filepika/src/main.rs) | Background reads, keyboard input and opening files with the OS |
| [Panes](crates/filepika/src/panes.rs) | Split view, focus routing and shared sidebar |
| [Tabs](crates/filepika/src/tabs.rs) | Per-tab state, switching, closing and reopening folders |
| [View](crates/filepika/src/view.rs) | GPUI sidebar, breadcrumbs, virtualized rows and interaction tests |
| [Theme](crates/filepika/src/theme.rs) and [settings](crates/filepika/src/settings.rs) | Color palettes, browsing defaults and preference storage |

FilePika reads each directory in the background and displays the results after sorting. If you navigate away during a scan, an older result cannot replace the new folder. GPUI renders only the visible rows, while the full listing stays in memory for filtering.

## Development

Run these checks from the repository root.

```sh
cargo fmt --all -- --check
cargo build --locked -p filepika
cargo test --locked --workspace
```

The tests exercise real directory reads, navigation history, size formatting and simulated GPUI interactions. To report a bug, include your OS, the Git revision, the steps to reproduce it and what you expected to happen. Replace personal paths with examples before posting.

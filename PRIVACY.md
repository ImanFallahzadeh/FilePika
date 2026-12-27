# FilePika desktop privacy policy

This policy covers the desktop app and Windows installer, including the features shipped in [v0.2.5](https://github.com/ImanFallahzadeh/FilePika/releases/tag/v0.2.5). It does not cover the website demo. FilePika requires no FilePika account and has no built-in analytics or automatic crash reporting.

## What stays on your device

FilePika reads directory listings and file metadata to display folders. Previews, thumbnails, archive browsing and duplicate detection can also read file contents. Archive browsing can extract files into temporary storage.

| Local record | Contents | How to control it |
| --- | --- | --- |
| `FilePika/settings.json` in your user configuration directory | Appearance, startup folder choice, browsing preferences and update settings | Change these in Settings. Resetting defaults enables startup update checks and recent file recording again. |
| `FilePika/workspaces.json` in your user configuration directory | Names, folder paths, pane layouts and tab display settings you explicitly save. | Open **F12**, choose Workspaces or Named tab groups and confirm **Delete** for each entry. |
| `FilePika/session.json` in your user configuration directory | If you enable session restore, FilePika saves open folder paths, tab display options, and pane layout when you close a normal launch. | Turn off **Settings → Browsing → Restore tabs and panes** to remove the saved session. |
| `FilePika/library.json` in your local application data directory | Favorites, bookmarks, tag names and colors with their file paths, smart folder names and queries, automation rules (folders, extensions and action), up to 200 local operation records (timestamps, actions and paths), and up to 20 recent files | Use **Tags & colors** to remove tags and **×** to remove smart folders. Remove individual shortcuts or choose **Clear** under Recent files. Use **File History → Clear history** to erase the operation log. Turn off **Settings → Browsing → Record recents and file history** to stop recording both lists. Use **Remove** in Automation Rules to forget a saved rule. Watches run only when enabled for the current session. |
| `FilePika/InstantSearch/files-v1.sqlite` in your user cache directory | SQLite stores indexed locations, file and folder names, paths, types, sizes and modification times. FilePika processes local filesystem notifications, including volume journal records on supported Windows drives, to update entries within the selected locations while the app runs. | Select **Clear index** in Instant Search to stop monitoring and remove indexed entries. |
| `FilePika/Updates` in your user cache directory | Partial update packages identified by platform, edition and signed digest, plus lock files. Resume requests send the byte offset to GitHub and its download service. | Completed downloads are cleared after verification. Close FilePika and remove this directory to discard saved progress. |

The JSON files are plain text and the SQLite cache is unencrypted. On Windows the configuration directory is under `%APPDATA%` and the local data and cache directories are under `%LOCALAPPDATA%`. To remove all records, close FilePika and delete the listed JSON files and the InstantSearch cache directory. The Windows uninstaller leaves user data and versioned update backups in place.

### Quick Look

Quick Look reads the selected file on your device. Images, PDFs, audio and code are decoded in the application. For video, FilePika starts local FFprobe and FFmpeg processes with the selected path and receives decoded video and audio through pipes. Media extracts its bundled tools into a temporary directory in the user cache for each video preview and removes it on normal close. The path may be visible to other local process-monitoring tools. Quick Look does not save playback positions or edit source files.

### Encryption and plugins

Encryption runs locally and leaves the original items in place. FilePika does not save encryption passphrases in settings or history. If you paste a passphrase, it may remain in the system clipboard or clipboard history. Output names can reveal the original filename and may appear in the local search index. Decryption stages plaintext in a temporary file beside the input before publishing the result. An abnormal shutdown may leave temporary data behind.

Custom plugin expressions live in `FilePika/plugins` under your configuration directory. Remove a script there and reopen the plugin panel to uninstall it. Previews pass the selected names, sizes, folder flags and selection positions to the local script engine. Approved plugin renames use the normal file operation history preference.

## When information leaves your device

- **Updates.** Standalone release builds contact GitHub over HTTPS at startup and every six hours while open. For newer versions, FilePika requests the release manifest and signature. GitHub receives the connection IP address and a user agent containing the FilePika version. The check does not include file paths, searches or file contents. Turn off automatic checks under **Settings → Updates** to check only on request. The platform package is downloaded from GitHub and its delivery infrastructure when you choose to install or opt into automatic installation. See [GitHub's privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement). MSIX installations skip these GitHub checks. Microsoft Store handles updates for Store installations under the [Microsoft Privacy Statement](https://privacy.microsoft.com/privacystatement).
- **Git.** The Git panel reads repository data locally after you load the repository. Status badges stay in memory. Commit identities are saved in the local Git configuration. Git uses your Git configuration, hooks, filters and credential helpers. Push and pull contact the configured remote. Opening the integrated terminal or loading a repository extracts the packaged Git tools to a private temporary directory in the user cache. External editors receive the selected path when launched.
- **Cloud storage.** Release builds extract the bundled rclone executable and license into a temporary folder in the user cache on first use of cloud or direct server connections. The folder is removed on normal shutdown once the tool is released. Opening Cloud lists supported account names and provider types from the default local rclone configuration. Account setup runs in a separate terminal. Rclone manages credentials and may store or refresh tokens in its configuration. FilePika does not copy these credentials into its settings. Connecting and transferring files sends requests, paths and upload contents to your chosen provider or configured endpoint. Disconnect closes the view. Remove profiles through `rclone config` and revoke access through the provider.
- **Network storage.** Opening a mounted drive can contact its server through your operating system. Direct connections use a local copy of [rclone](https://rclone.org/) with temporary connection settings. The selected server receives authentication traffic, requested paths and any files you upload. FilePika does not save server passwords in its settings or library. Plain FTP exposes credentials and data in transit. Prefer SFTP or FTPS.
- **Other programs.** Opening files, copying paths to the system clipboard, dragging files to other apps and running terminal commands can share information with the operating system or other programs. Clipboard sync, shell history and cloud backups follow their own settings.

## Windows integration

The standalone Windows installer offers folder defaults and the optional **Win+E** shortcut as separate choices. These options are unavailable in the MSIX package. The standalone installer and the installed app use per-user registry entries. FilePika saves previous folder and drive defaults so it can restore them.

With **Win+E** enabled, a background process starts immediately and at sign-in. Its Windows keyboard hook checks for the shortcut locally. It does not log keystrokes or transmit keyboard input. Closing the app window leaves the listener running. Select **Settings → Windows → Win+E → Explorer** to stop it and remove its startup entry. Uninstalling also removes the listener and restores folder defaults that FilePika still controls.

For questions without personal information, use [GitHub Issues](https://github.com/ImanFallahzadeh/FilePika/issues). If you discover unintended data exposure, [report it privately](SECURITY.md).

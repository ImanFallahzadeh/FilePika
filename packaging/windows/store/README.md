# Microsoft Store packaging

FilePika ships as an x64 desktop MSIX. The package includes the Rust executable, the license, the desktop privacy policy and the FilePika icons. It declares the [Microsoft VC desktop runtime](https://learn.microsoft.com/windows/msix/desktop/desktop-to-uwp-prepare) as a framework dependency.

## Test the package layout

On x64 Windows with PowerShell 7 and the Windows SDK installed, run these commands from the repository root.

```powershell
cargo build --locked --release -p filepika
./packaging/windows/store/package.ps1 -Preview
```

The unsigned preview in `target/store` has a test identity. Use it for inspection with MakeAppx. Do not upload it to Partner Center or distribute it as a signed build. The first component of the Store version is the Cargo major plus one. The minor and patch stay unchanged and the fourth component is zero, as required by [Store version rules](https://learn.microsoft.com/windows/apps/publish/publish-your-app/package-version-numbering).

## Prepare a submission

1. [Enroll as a Store developer](https://storedeveloper.microsoft.com/) and [reserve FilePika as an MSIX app](https://learn.microsoft.com/windows/apps/publish/publish-your-app/reserve-your-apps-name?pivots=store-installer-msix).
2. In Partner Center open the product's **Product identity** page. Copy the exact three values below to GitHub repository variables. Preserve the publisher's `CN=` prefix. These fields identify the product and contain no credentials.
3. Run **Desktop builds** from the release commit. With all three variables set, the Store job packages the same executable as the portable download and saves a separate **MicrosoftStore-x64** workflow artifact. With no variables it only validates a preview. A partial configuration fails the Store job.
4. Extract the workflow artifact and upload its `.msixupload` file in Partner Center. This workflow never submits or publishes to the Store. Check that the version is higher than the previous Store submission. A rerun at the same commit retains the same version.

| Partner Center field | GitHub variable |
| --- | --- |
| Package/Identity/Name | STORE_IDENTITY_NAME |
| Package/Identity/Publisher | STORE_PUBLISHER |
| Package/Properties/PublisherDisplayName | STORE_PUBLISHER_DISPLAY_NAME |

For a local build with those values in environment variables, run the following command after compiling the release binary.

```powershell
./packaging/windows/store/package.ps1 -IdentityName $env:STORE_IDENTITY_NAME -Publisher $env:STORE_PUBLISHER -PublisherDisplayName $env:STORE_PUBLISHER_DISPLAY_NAME
```

## Listing draft

**Name** — FilePika

**Short description** — Browse, preview and organize files side by side on your PC and network drives.

**Description**

Open two folders side by side, preview files and move selections between panes. FilePika lets you search subfolders, bookmark a search and return to it later. When storage runs low, compare folder sizes and find duplicate files before deciding what to remove.

Use the keyboard or mouse to work with tabs, create archives and manage transfers. You can pause to resolve name conflicts or cancel an active transfer. No FilePika account is required.

Mounted network drives use Windows credentials. Direct connections to FTP, FTPS, SFTP and SMB servers require a separate installation of rclone. The Store edition uses Microsoft Store updates. It does not change your default folder handler or intercept Win+E.

**Website** — https://filepika.space/

**Privacy** — https://github.com/ImanFallahzadeh/FilePika/blob/main/PRIVACY.md

**Support** — https://github.com/ImanFallahzadeh/FilePika/issues

## Certification notes

FilePika is a Win32 desktop file manager. It needs `runFullTrust` for user-directed file operations, native clipboard and drag-and-drop integration, and launching the user's shell in the selected folder. It runs under the user's existing permissions. No administrator access, account or server is required for local testing.

Before submitting, test an installed build with a valid package identity on clean Windows. Use disposable files to exercise preview, copy, move, trash and restore. Verify that Settings shows Store updates, the GitHub update action and Windows shell controls are absent, and uninstall removes the application. Capture real screenshots with sample data, run the Windows App Certification Kit and complete Partner Center's content rating and policy declarations.

# Code signing policy

**Windows release status:** The installer and portable executable in [v0.2.5](https://github.com/ImanFallahzadeh/FilePika/releases/tag/v0.2.5) are unsigned. Windows may display an unknown publisher warning. FilePika has no active code signing provider.

## Desktop update signatures

The release workflow signs the exact bytes of `FilePika-update.json` with Ed25519 and publishes a detached `FilePika-update.json.sig`. The manifest covers the release version and the names, lengths and SHA-256 digests of all ten desktop downloads. The updater embeds [the public key](packaging/update-public.der) and requires a valid signature and matching package. The first upgrade from a version without this verifier relies on the previous installation method. Update signatures are independent of Windows Authenticode and Apple notarization.

For manual verification, use the public key from a trusted checkout, the two matching release files and OpenSSL 3. Run this from the repository root with the downloaded files in the same directory.

```sh
openssl pkeyutl -verify -rawin -pubin -keyform DER -inkey packaging/update-public.der -in FilePika-update.json -sigfile FilePika-update.json.sig
```

After successful verification, compare the downloaded file's name, size and SHA-256 with its signed entry. Stop if any differ.

The `filepika-update-signing` GitHub environment permits only the `main` branch. Its `FILEPIKA_UPDATE_KEY` secret contains the PEM private key. The publish job stops if the key is missing or does not match the embedded public key. Review workflow and signer changes before merging. Losing the only key requires a trusted manual upgrade to a new public key. For planned rotation, ship support for the replacement key under the existing signature first.

## Verify a download

Download your file and `SHA256SUMS.txt` from the **same** [GitHub release](https://github.com/ImanFallahzadeh/FilePika/releases). In PowerShell, open the download directory and run the command for your file.

```powershell
Get-FileHash -Algorithm SHA256 .\FilePika-Windows-x64-Setup.exe
Get-FileHash -Algorithm SHA256 .\FilePika-Windows-x64.exe
```

Compare the full hash with the line for that exact filename. Stop if they differ. A matching hash checks the download against the published file list. It cannot establish publisher identity or protect against replacement of both the file and the list.

## Release responsibilities

[Iman Fallahzadeh](https://github.com/ImanFallahzadeh) maintains the repository, reviews outside changes and is responsible for approving any future signing requests. The [desktop build workflow](https://github.com/ImanFallahzadeh/FilePika/blob/main/.github/workflows/desktop.yml) builds releases from commits on `main` and publishes checksums. Automated publication does not imply signing approval.

Before publishing a release as signed, the maintainer must verify the source commit, workflow run, product name and version, approve signing, check the signatures on the installed executable and installer, and generate checksums from the final files.

[Desktop privacy policy](PRIVACY.md) · [Security reports](SECURITY.md)

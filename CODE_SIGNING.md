# Code signing policy

**Windows release status:** The installer and portable executable in [v0.2.5](https://github.com/ImanFallahzadeh/FilePika/releases/tag/v0.2.5) are unsigned. Windows may display an unknown publisher warning. FilePika has no active code signing provider.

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

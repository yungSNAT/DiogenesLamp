# v0.1.8

Lamp now tries previously failed albums last, so repeated failures are less likely to block new listings. It also skips cards with invalid album IDs.

Lamp now reports directory errors that could leave a backup incomplete. Restore checks the declared file sizes against the 256 MB limit even if their sum would overflow. It also indexes files and seller IDs once, so large backups need fewer scans.

CSV exports now quote full-width formula signs in the same way as ordinary signs. The viewer and the command line use the same rule.

## Install

Choose the archive for your system. Each contains the `lamp` executable
with the viewer built in.

| System | x86-64 | Arm64 |
| --- | --- | --- |
| Linux (static) | [Intel or AMD](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.8/diogenes-lamp-0.1.8-x86_64-unknown-linux-musl.tar.gz) | [Arm64](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.8/diogenes-lamp-0.1.8-aarch64-unknown-linux-musl.tar.gz) |
| macOS | [Intel](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.8/diogenes-lamp-0.1.8-x86_64-apple-darwin.tar.gz) | [Apple silicon](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.8/diogenes-lamp-0.1.8-aarch64-apple-darwin.tar.gz) |
| Windows | [Intel or AMD](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.8/diogenes-lamp-0.1.8-x86_64-pc-windows-msvc.zip) | [Arm64](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.8/diogenes-lamp-0.1.8-aarch64-pc-windows-msvc.zip) |

Compare the SHA-256 of the downloaded archive with its entry in
[`SHA256SUMS`](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.8/SHA256SUMS).
To verify the build provenance with the GitHub CLI, replace `ARCHIVE`
with the downloaded filename.

    gh attestation verify ARCHIVE --repo yungSNAT/DiogenesLamp --signer-workflow ryanduguid/release-policy/.github/workflows/release-binary.yml

Extract the archive. From the extracted folder, run `./lamp demo` on
Linux or macOS, or `.\lamp.exe demo` in PowerShell on Windows.

See the [usage guide](https://github.com/yungSNAT/DiogenesLamp/blob/v0.1.8/README.md#use)
and [changelog](https://github.com/yungSNAT/DiogenesLamp/blob/v0.1.8/CHANGELOG.md).

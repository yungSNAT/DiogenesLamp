# v0.1.5

DiogenesLamp brings public Yupoo catalogues together on one searchable page.
Run `lamp demo` to try the viewer with 10,000 synthetic albums.

This first public release includes a shutdown fix. On Unix, `lamp demo`,
`lamp serve` and `lamp scrape` now handle `SIGTERM` cleanly, including during
notifications. They preserve inherited `SIGHUP` settings such as those set
by `nohup`.

## Install

Choose the archive for your system. Each contains the `lamp` executable
with the viewer built in.

| System | x86-64 | Arm64 |
| --- | --- | --- |
| Linux (static) | [Intel or AMD](https://github.com/yungSNAT/diogenes-lamp/releases/download/v0.1.5/diogenes-lamp-0.1.5-x86_64-unknown-linux-musl.tar.gz) | [Arm64](https://github.com/yungSNAT/diogenes-lamp/releases/download/v0.1.5/diogenes-lamp-0.1.5-aarch64-unknown-linux-musl.tar.gz) |
| macOS | [Intel](https://github.com/yungSNAT/diogenes-lamp/releases/download/v0.1.5/diogenes-lamp-0.1.5-x86_64-apple-darwin.tar.gz) | [Apple silicon](https://github.com/yungSNAT/diogenes-lamp/releases/download/v0.1.5/diogenes-lamp-0.1.5-aarch64-apple-darwin.tar.gz) |
| Windows | [Intel or AMD](https://github.com/yungSNAT/diogenes-lamp/releases/download/v0.1.5/diogenes-lamp-0.1.5-x86_64-pc-windows-msvc.zip) | [Arm64](https://github.com/yungSNAT/diogenes-lamp/releases/download/v0.1.5/diogenes-lamp-0.1.5-aarch64-pc-windows-msvc.zip) |

Compare the SHA-256 of the downloaded archive with its entry in
[`SHA256SUMS`](https://github.com/yungSNAT/diogenes-lamp/releases/download/v0.1.5/SHA256SUMS).
To verify the build provenance with the GitHub CLI, replace `ARCHIVE`
with the downloaded filename.

    gh attestation verify ARCHIVE --repo yungSNAT/diogenes-lamp

Extract the archive. From the extracted folder, run `./lamp demo` on
Linux or macOS, or `.\lamp.exe demo` in PowerShell on Windows.

See the [usage guide](https://github.com/yungSNAT/diogenes-lamp/blob/v0.1.5/README.md#use)
and [changelog](https://github.com/yungSNAT/diogenes-lamp/blob/v0.1.5/CHANGELOG.md).

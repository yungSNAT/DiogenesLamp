# v0.1.7

`lamp scrape` now treats HTTP 567 responses as immediate non-retryable blocks
towards the 3-block abort and thumbnail disable limits, and aborts a seller
after 10 consecutive album fetch failures without marking missing albums as
gone on a short listing. `lamp scrape --rps` also enforces a `1e-9` floor and
clamps extreme intervals to finite durations.

`lamp serve` and `lamp demo` reject unsafe `/data/` paths before path
resolution, refuse cross-site `/data/` requests, cache catalogue shard ETags by
path, size and modification time and stream shard responses in chunks instead
of loading whole files into memory.

## Install

Choose the archive for your system. Each contains the `lamp` executable
with the viewer built in.

| System | x86-64 | Arm64 |
| --- | --- | --- |
| Linux (static) | [Intel or AMD](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.7/diogenes-lamp-0.1.7-x86_64-unknown-linux-musl.tar.gz) | [Arm64](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.7/diogenes-lamp-0.1.7-aarch64-unknown-linux-musl.tar.gz) |
| macOS | [Intel](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.7/diogenes-lamp-0.1.7-x86_64-apple-darwin.tar.gz) | [Apple silicon](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.7/diogenes-lamp-0.1.7-aarch64-apple-darwin.tar.gz) |
| Windows | [Intel or AMD](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.7/diogenes-lamp-0.1.7-x86_64-pc-windows-msvc.zip) | [Arm64](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.7/diogenes-lamp-0.1.7-aarch64-pc-windows-msvc.zip) |

Compare the SHA-256 of the downloaded archive with its entry in
[`SHA256SUMS`](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.7/SHA256SUMS).
To verify the build provenance with the GitHub CLI, replace `ARCHIVE`
with the downloaded filename.

    gh attestation verify ARCHIVE --repo yungSNAT/DiogenesLamp --signer-workflow ryanduguid/release-policy/.github/workflows/release-binary.yml

Extract the archive. From the extracted folder, run `./lamp demo` on
Linux or macOS, or `.\lamp.exe demo` in PowerShell on Windows.

See the [usage guide](https://github.com/yungSNAT/DiogenesLamp/blob/v0.1.7/README.md#use)
and [changelog](https://github.com/yungSNAT/DiogenesLamp/blob/v0.1.7/CHANGELOG.md).

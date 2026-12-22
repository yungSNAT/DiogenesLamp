# v0.1.6

Choose **Light**, **Dark** or **OLED** from the theme picker. OLED uses pure
black for the page, toolbar, panels and empty covers. Dark uses onyx. The
viewer remembers your choice in this browser at the same address. Use the
reset arrow beside the picker to follow your system again.

Try the themes with `lamp demo`. Its 10,000 sample albums now share 8 cover
images. Albums without a cover show their titles. Your own photos keep
their original colours.

## Install

Choose the archive for your system. Each contains the `lamp` executable
with the viewer built in.

| System | x86-64 | Arm64 |
| --- | --- | --- |
| Linux (static) | [Intel or AMD](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.6/diogenes-lamp-0.1.6-x86_64-unknown-linux-musl.tar.gz) | [Arm64](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.6/diogenes-lamp-0.1.6-aarch64-unknown-linux-musl.tar.gz) |
| macOS | [Intel](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.6/diogenes-lamp-0.1.6-x86_64-apple-darwin.tar.gz) | [Apple silicon](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.6/diogenes-lamp-0.1.6-aarch64-apple-darwin.tar.gz) |
| Windows | [Intel or AMD](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.6/diogenes-lamp-0.1.6-x86_64-pc-windows-msvc.zip) | [Arm64](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.6/diogenes-lamp-0.1.6-aarch64-pc-windows-msvc.zip) |

Compare the SHA-256 of the downloaded archive with its entry in
[`SHA256SUMS`](https://github.com/yungSNAT/DiogenesLamp/releases/download/v0.1.6/SHA256SUMS).
To verify the build provenance with the GitHub CLI, replace `ARCHIVE`
with the downloaded filename.

    gh attestation verify ARCHIVE --repo yungSNAT/DiogenesLamp --signer-workflow ryanduguid/release-policy/.github/workflows/release-binary.yml

Extract the archive. From the extracted folder, run `./lamp demo` on
Linux or macOS, or `.\lamp.exe demo` in PowerShell on Windows.

See the [usage guide](https://github.com/yungSNAT/DiogenesLamp/blob/v0.1.6/README.md#use)
and [changelog](https://github.com/yungSNAT/DiogenesLamp/blob/v0.1.6/CHANGELOG.md).

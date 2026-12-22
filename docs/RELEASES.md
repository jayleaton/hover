# Hover downloads and releases

[Latest downloads](https://github.com/promptadvisers/hover/releases/latest) · [Install Hover](../README.md#1-install-hover)

## Verify a download

The release notes identify publisher signing for each system. A GitHub build attestation connects a file to the repository and workflow that produced it. It cannot replace Apple notarization or Windows publisher signing.

Download the installer and SHA256SUMS from the same release. Compare the hash for your file.

**macOS**

```sh
shasum -a 256 Hover-macOS.dmg
```

Starting with 0.8.12, macOS releases require Apple notarization. To check the downloaded disk image and the installed app with Gatekeeper, run

```sh
spctl --assess --type open --context context:primary-signature --verbose=2 Hover-macOS.dmg
spctl --assess --type execute --verbose=2 /Applications/Hover.app
```

Both should report `accepted` and `Notarized Developer ID`.

**Windows PowerShell** (substitute arm64 for x64 on ARM devices)

```powershell
Get-FileHash .\Hover-Windows-x64-setup.exe -Algorithm SHA256
```

For an additional check, use an authenticated GitHub CLI. Substitute the name of your downloaded installer.

```sh
gh attestation verify Hover-macOS.dmg --repo promptadvisers/hover --signer-workflow promptadvisers/hover/.github/workflows/build.yml
```

Stop if the file or publisher differs from the release notes. Keep system security protections enabled.

## Publish a version

1. Review the changes, add a dated entry to [the changelog](../CHANGELOG.md) and increase the stable three-part version together in package.json, package-lock.json (both root entries), src-rust/Cargo.toml, src-rust/Cargo.lock (reflexdesk only) and src-rust/tauri.conf.json. Run `python3 scripts/release.py check` with Python 3.11 or later.
2. Land the reviewed change on main. [Desktop](../.github/workflows/build.yml) runs all four platform jobs. The release jobs only run in the upstream repository on main following a push or a manual Desktop run. Pull requests cannot publish. Versions at or below an existing stable tag are skipped.
3. For a new version, required signing jobs must succeed. The publisher verifies package hashes, creates attestations and uploads only the DMG, x64 and ARM64 installers and SHA256SUMS to a draft. It checks the uploaded digests and main revision before publication. Stable download names keep the README links current.
4. Verify all three public links and the tag. For a failed run, inspect any draft before retrying. For changed binaries, publish a higher version. Never replace published files in place.

## Publish from a fork

[Release](../.github/workflows/release.yml) builds the macOS disk image and ZIP with the Linux x64 AppImage and Debian package, then publishes them with SHA256SUMS. It never runs in the upstream repository, where every release must pass the signing gates above. Enable Actions in the fork first.

Push a tag that matches the package version, such as `v1.2.3`, or run the workflow by hand from the ref you want to publish. A suffix such as `v1.2.3-preview.1` publishes a prerelease. An existing release is never replaced.

These macOS builds are not signed with a Developer ID or notarized. macOS may block them until the person installing allows Hover under **System Settings > Privacy & Security**. The Linux packages carry no publisher signature.

## Publisher configuration

The [signing policy](../.github/signing.json) records which publishers are required. Enable each flag only after configuring the corresponding GitHub environment. Restrict all three environments (including production-release) to the main branch. Missing credentials or a signing failure must block a release with that flag enabled. Keep signing keys out of the repository, logs and PR workflows.

- **mac-publisher** uses a Developer ID Application certificate and its private key exported together as a password-protected PKCS#12 file. Store MAC_P12_BASE64, MAC_P12_PASSWORD and APPLE_TEAM_ID as environment secrets. For notarization store the App Store Connect team API key in ASC_KEY_BASE64 and its IDs in ASC_KEY_ID and ASC_ISSUER_ID. Encode the binary and key files as single-line base64. The disposable runner signs with hardened runtime, submits the app and DMG to Apple, staples the tickets and checks Gatekeeper. [Apple notarization](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution)
- **windows-publisher** uses a validated Microsoft Artifact Signing Public Trust profile. Grant the federated identity only the Certificate Profile Signer role on that profile. Use the GitHub OIDC subject `repo:promptadvisers/hover:environment:windows-publisher`. Set AZURE_CLIENT_ID, AZURE_TENANT_ID, AZURE_SUBSCRIPTION_ID, SIGN_ENDPOINT, SIGN_ACCOUNT and SIGN_PROFILE as environment variables in GitHub. The runner signs the executable and installer and verifies the repacked payload. [Microsoft setup](https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart)

# Release packaging

The `Release installers` GitHub Actions workflow builds these downloads:

- `ZagSIP-<version>-windows-x64-setup.exe`: a per-user Windows 10/11 installer with Start menu entry, optional desktop shortcut and uninstaller.
- `ZagSIP-<version>-windows-x64-portable.zip`: extract the entire archive and run `zagsip.exe`.
- `ZagSIP-<version>-macos-arm64.dmg`: Apple Silicon, macOS 15+.
- `ZagSIP-<version>-macos-x86_64.dmg`: Intel, macOS 15+.
- A SHA-256 checksum file beside each download.

Desktop packages include the embedded SIP engine, static OpenSSL, certificates, ring sounds and required license notices. Windows packages include the app-local Microsoft C++ runtime; end users do not need Rust, Node.js, Visual Studio or a separate baresip installation. The optional MCP adapter still needs the source checkout and Node dependencies described in [AI access](mcp.md); it is not bundled in these installers.

## Download a build

For a test build, open **Actions → Release installers → Run workflow**, select the branch, leave **bump** as **none**, and run it. After successful jobs, download the Windows or macOS artifact from the run's **Artifacts** section and extract it to get the installer. Build-only runs do not change versions, create tags, or create a GitHub Release.

## Create a versioned release

Merge the features and fixes you want to ship into `main`. Leave unfinished features on their own branches. Then:

1. Open **Actions → Release installers → Run workflow**.
2. Select the **main** branch.
3. Choose **bump**: **patch** for fixes (`0.1.0` → `0.1.1`), **minor** for new features (`0.1.1` → `0.2.0`), or **major** for a major release (`0.2.0` → `1.0.0`).
4. Run the workflow. It updates `package.json`, both root entries in `package-lock.json`, `native/Cargo.toml`, and the application entry in `native/Cargo.lock`, without changing dependencies. It commits and atomically pushes the version change and matching tag.
5. When all verification and platform builds pass, review and publish the draft GitHub Release.

The workflow file must be on the default branch before GitHub exposes the manual trigger. Version bumps only run on `main`; version tags must reference a commit on `main`. Every verification and packaging job uses the exact prepared commit, even if `main` advances while the run is building. The run builds the release itself: it does not rely on its bot-created tag starting another workflow.

The preparation job uses the built-in `GITHUB_TOKEN` with `contents: write`; no personal token is needed. Repository rules must permit its version commit on `main`. The workflow does not bypass branch protection. If direct bot pushes are blocked, prepare the version locally, merge the version change through your normal PR process, then push the matching tag from `main`.

To prepare a version locally, use:

```sh
npm run version:bump -- patch  # also accepts minor or major
npm run version:check          # checks all four files without changing them
npm run test:release           # versioning regression tests
```

After committing and merging the version change into `main`, push a matching tag, for example:

```sh
git tag -a v0.1.1 -m "ZagSIP 0.1.1"
git push origin v0.1.1
```

The workflow validates all version files and the tag, runs TypeScript, MCP and native fixture tests, verifies the embedded engine on each platform, and builds all packages. Only after Windows and both Mac builds succeed does it create a **draft** GitHub Release containing the downloads. Review the packages, add release notes and publish the draft when ready. Once a version has shipped, use a new version for further changes. If a build fails after preparation, re-run the failed jobs for that run rather than bumping again. Re-running a tag with an existing draft requires managing that draft first; the workflow does not overwrite published releases.

## Pinned build inputs

Everything downloaded for a release is pinned, so a changed upstream file fails the build instead of entering the package. Update pins on purpose, in a PR:

| Input | Where | How to update |
| --- | --- | --- |
| baresip and libre | `native/build.rs`, both `prepare-embedded-engine` scripts | Change the commit in all three |
| CA bundle | Both `prepare-embedded-engine` scripts | Take a date and SHA-256 from [curl.se](https://curl.se/docs/caextract.html) |
| OpenSSL on macOS | `scripts/build-openssl.sh` | Change the version and the SHA-256 from the OpenSSL release |
| OpenSSL and Inno Setup on Windows | `release.yml`, `windows-usable.yml` | Change the Chocolatey `--version`; the OpenSSL package checks the installer's hash |
| GitHub Actions | All workflows | Change the commit SHA and its version comment |
| cargo-audit | `pr-checks.yml` | Change the version and SHA-256 |

The OpenSSL Windows installer may disappear upstream after a newer release. The install step then fails until the pin is raised. Check for OpenSSL security releases before every release, because these copies are linked into the app.

The Rust compiler follows the `stable` channel and is not pinned.

## Build locally on Windows

Install the native prerequisites in [the engine guide](../engine/README.md), plus Inno Setup 6. Then:

```powershell
./scripts/prepare-embedded-engine.ps1
cargo build --manifest-path native/Cargo.toml --release --locked -j 2
./scripts/package-windows-release.ps1
```

The output is in `artifacts/releases/`. The packager can take `-Executable`, `-OutputDirectory`, `-Compiler` (the absolute path to `ISCC.exe`) and `-RuntimeDirectory` (Visual Studio's x64 `Microsoft.VC*.CRT` directory). The lower-level `package-native.ps1` requires an empty destination to prevent stale files entering a release.

The installer preserves the saved profile in `%LOCALAPPDATA%/com.zagsip.desktop` on upgrades and uninstall. Each package contains a copy of the Microsoft runtime, so rebuild and redistribute packages when updating that runtime.

## Build locally on macOS

Install Rust, Xcode command-line tools, CMake, and Homebrew `openssl@3`. Build each architecture on a matching Mac; the script does not create a universal binary.

```sh
export OPENSSL_ROOT_DIR="$(brew --prefix openssl@3)"
export MACOSX_DEPLOYMENT_TARGET=15.0
bash scripts/prepare-embedded-engine.sh
cargo build --manifest-path native/Cargo.toml --release --locked -j 2
bash scripts/package-macos-release.sh
```

Open the resulting DMG and drag ZagSIP into Applications. The bundle declares why it needs microphone access and keeps its engine assets in `Contents/Resources/engine`. Packaging rejects non-system dynamic library dependencies, verifies the ad-hoc signature and verifies the disk image.

## Validation and signing

The initial Windows packages are unsigned. macOS bundles use an ad-hoc signature for local execution, not an Apple Developer ID signature or notarization. Downloaded packages may be blocked or require an explicit OS security override. A DMG alone does not establish that the app passes Gatekeeper. Developer ID signing/notarization and Windows code signing are not configured.

macOS support must still be validated on a Mac, including microphone permission, physical audio, SIP registration and calls. Passwords currently persist only on Windows; on macOS enter the SIP password again after restarting the app. The workflow checks native engine lifecycle but does not establish provider interoperability, hardware audio or successful real-world calls.

Packaging references: [Inno Setup](https://jrsoftware.org/isinfo.php), [Microsoft app-local runtime deployment](https://learn.microsoft.com/en-us/cpp/windows/walkthrough-deploying-a-visual-cpp-application-to-an-application-local-folder), [Apple microphone usage description](https://developer.apple.com/documentation/bundleresources/information-property-list/nsmicrophoneusagedescription), and [GitHub runner platforms](https://docs.github.com/en/actions/how-tos/write-workflows/choose-where-workflows-run/choose-the-runner-for-a-job).

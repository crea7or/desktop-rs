# Desktop Native

Desktop Native is an unofficial port of [GitHub Desktop](https://github.com/desktop/desktop)
from Electron, TypeScript and React to [Rust](https://www.rust-lang.org/) and
[GPUI](https://www.gpui.rs/). It aims to look and work like GitHub Desktop 4 while running as a
native application.

<p align="center">
  <img src="native/crates/ui/assets/brand/app.png" alt="Desktop Native app icon" width="256">
</p>

> [!IMPORTANT]
> This project is not made, endorsed or supported by GitHub. Report problems with the port in
> [crea7or/desktop-rs](https://github.com/crea7or/desktop-rs/issues), not to the GitHub Desktop
> project.

> [!WARNING]
> Desktop Native is an early preview for Windows. See the platform table for build and test coverage.

## Platform status

| Platform | Status |
| --- | --- |
| Windows 10 and 11, x64 | Preview. Built, packaged and tested on screen with UI Automation. |
| Windows on ARM64 | Can be packaged (`-Architecture arm64`), not tested. |
| macOS | Not ported. The application is not built or tested, and it has no native menu bar yet. |
| Linux (X11 and Wayland) | Not ported. CI tests only the core, storage and platform crates; the application is not built. |

## What works

The Windows preview includes these features.

- **Repositories:** add a local repository, create one or clone by URL; a repository list with
  ahead/behind counts and selection from either Recent or the full list; repository settings
  for remotes, `.gitignore` and the commit identity.
- **Changes:** changed files with filters, a diff view (unified or split, with whitespace and
  context options), image diffs, line and hunk inclusion, discarding with recovery copies,
  stashes, and the commit form with Windows spell checking, co-authors, amend and Undo.
  File changes refresh the list and reload the selected diff when its file may have changed.
- **History:** compare branches, select one or more commits, and inspect their changed files
  and diffs.
- **Repository Graph:** follow branch and merge history in a dedicated Graph tab. Filter which
  branches appear, hide merged branches to follow first parents, or select a commit to inspect
  its changes.
- **Branches:** create, rename, delete and switch branches; merge, squash and rebase; fetch,
  pull, push and publish. Select a remote-tracking branch to check it out. During foreground
  sync, the app dims the view below the toolbar and shows progress on the toolbar.
- **Tags:** the toolbar offers to publish queued local tags. **Manage remotes…** shows the full
  tag comparison for a selected remote.
- **GitHub:** device sign-in for GitHub.com and GitHub Enterprise Server, pull requests with
  checks, publishing a repository and opening a pull request in the browser. Sign-in needs
  a separately registered OAuth application. See [account setup](native/README.md#github-pull-requests).
- **Custom commands:** save AI prompts and local executables with arguments. Insert the worktree path
  with `{{repo_path}}` or a selected file with `{{selected_path}}`. Local commands can show a
  persistent result window or run in an interactive terminal. See [command setup](native/README.md#commands).
- **Assisted Git workflows:** use existing Codex CLI or Claude Code logins directly, a custom
  executable, or the Copilot integration with GitHub Copilot or a compatible provider. Review
  commit proposals, suggested messages and conflict resolutions in the app. See
  [provider setup and workflows](native/README.md#assisted-commit-proposals).
- **Options:** Desktop's Accounts, Integrations, Copilot, Git, Appearance (light, dark, system
  and high-contrast themes), Notifications, Prompts, Advanced and Accessibility pages.

Fork behavior settings, release notes and automatic updates remain outside the preview.

## Build from source

Build the preview on Windows with PowerShell 7:

1. Install [Git](https://git-scm.com/) 2.48 or newer,
   [rustup](https://rustup.rs/), the MSVC C++ Build Tools and the Windows 10 or 11 SDK.
   The release build uses the SDK's `fxc.exe` for shader compilation.
   Rustup installs the pinned Rust toolchain from
   [`native/rust-toolchain.toml`](native/rust-toolchain.toml).
2. Build the standalone executable using the `optimized` profile.

   ```powershell
   cd native
   cargo build --profile optimized -p desktop-native --locked
   ```

3. Run `target/optimized/desktop-native.exe` when using Cargo's default target directory.
   If `CARGO_TARGET_DIR` is set, look for `optimized/desktop-native.exe` there.
   See the [build size measurements](native/README.md#windows-executable-size).

[`native/README.md`](native/README.md) covers the full feature guide, command-line options,
tests and the checks to run before a change. The
[Windows packaging guide](native/packaging/windows/README.md) covers release candidates with
bundled Git, the per-user install script, and importing a GitHub Desktop profile.

## Repository layout

| Path | Contents |
| --- | --- |
| [`native/`](native/) | The port: a Rust workspace with `core`, `storage`, `git`, `platform`, `diff`, `github`, `ui` and the `desktop` application. |
| [`app/`](app/) | GitHub Desktop's original Electron sources, kept as the reference the port is compared against. The port builds without them; one test compares its colors with the style sheets here. |
| [`docs/`](docs/) | GitHub Desktop's original documentation. It describes the Electron application, not the port. |

## Contributing

Open issues and pull requests in
[crea7or/desktop-rs](https://github.com/crea7or/desktop-rs). The
[contributing guide](.github/CONTRIBUTING.md) covers what to include and the checks to run, and
the [security policy](SECURITY.md) says how to report a vulnerability.

## License

The port and the reference sources use the MIT license. See
[`LICENSE_PORT`](LICENSE_PORT) for the port and [`LICENSE`](LICENSE) for GitHub Desktop.
Third-party code and assets used by the port are listed in
[`native/THIRD-PARTY.md`](native/THIRD-PARTY.md).

The port uses its own logo and icon. The MIT license does not grant rights to GitHub's
trademarks, which include the logos kept with the original sources in
[`app/static/logos`](app/static/logos). GitHub® and its stylized versions and the Invertocat
mark are GitHub's trademarks or registered trademarks; follow GitHub's
[logo guidelines](https://github.com/logos) when using them.

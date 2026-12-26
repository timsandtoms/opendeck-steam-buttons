# Development notes

Notes for working on Steam Buttons. Users don't need any of this; see [README.md](README.md).

All commands are run from the root of the repo (the folder with `README.md` in it), in VS Code's terminal.

## How it's built

- `com.github.timsandtoms.steam-buttons.sdPlugin/` is the plugin folder OpenDeck installs: the manifest, icons, and the settings page (`ui/`, plain HTML and JavaScript that OpenDeck shows).
- `rust/` is the plugin's background program, written in Rust. It is compiled into one file per platform, which goes into the plugin's `bin/` folder. Users need nothing else installed.
- `scripts/` are small Node.js helpers for building and releasing. Node is only needed on your computer for these, never by users.

## One-time setup (Windows)

1. **Install Rust.** Download `rustup-init.exe` (64-bit) from <https://rustup.rs> and run it.
   - If it says the **Visual Studio C++ build tools** are missing, let it install them (option 1). This downloads Visual Studio Build Tools with the "Desktop development with C++" workload, which Rust uses to link Windows programs. It is a large download; accept the defaults. If you'd rather install them yourself, get [Build Tools for Visual Studio](https://visualstudio.microsoft.com/visual-cpp-build-tools/) and tick **Desktop development with C++**.
   - Then choose **1) Proceed with standard installation**.
2. **Close VS Code completely and open it again**, so its terminal picks up Rust.
3. Check it worked: `cargo --version` and `rustc --version` should each print a version.
4. Optional: install the **rust-analyzer** extension in VS Code (VS Code suggests it when you open the folder). It adds error highlighting and "go to definition" for the Rust code.

To update Rust later: `rustup update`.

## Tests

The tests live next to the code in `rust/src/`. CI runs them on Windows, macOS and Linux on every push.

| Command | VS Code task |
| --- | --- |
| `cargo test --manifest-path rust/Cargo.toml` | *Test: run unit tests* |

The first run downloads and compiles the libraries the plugin uses, so it takes a few minutes. Later runs are quick.

## Building and testing locally: `scripts/package.js`

Builds the plugin zip, so you can try changes in OpenDeck without publishing anything.

| Command | VS Code task | What it does |
| --- | --- | --- |
| `node scripts/package.js` | *Build: local plugin zip* | Compiles the program and builds `dist/com.github.timsandtoms.steam-buttons.sdPlugin.zip` |

- Install the zip from OpenDeck's **Plugins** tab to try it.
- To run a VS Code task: *Terminal → Run Task…* and pick it from the list.
- A local zip contains only **this computer's** program (for example `steam-buttons-x86_64-pc-windows-msvc.exe`), so it only works on Windows. Release zips from GitHub contain the programs for every platform.
- `dist/` and `rust/target/` (Rust's build folder, which grows to a few hundred MB) are ignored by git. Delete either whenever you like; they're rebuilt as needed.
- Plugin log: OpenDeck keeps each plugin's output in its `logs/plugins` folder (Windows `%appdata%\opendeck\logs\plugins\`).

## Publishing a release: `scripts/release.js`

Bumps the version, commits, and tags. Pushing the tag makes GitHub Actions build the program for every platform (Windows, macOS on Apple Silicon and Intel, Linux on x64 and ARM64), pack the zip, and publish the release. The OpenDeck plugin list offers whatever GitHub marks as the **latest release**.

**Before you start:**

- [`CHANGELOG.md`](CHANGELOG.md) says what's new under `## Unreleased`. See [The changelog](#the-changelog).
- Commit or stash everything. The script refuses to run if there are uncommitted changes.

**Step 1: bump and tag.** VS Code task *Release: bump version and tag*, then pick from the list, or run:

| Command | Example | Use it for |
| --- | --- | --- |
| `node scripts/release.js patch` | 1.0.0 → 1.0.1 | Bug fixes |
| `node scripts/release.js minor` | 1.0.1 → 1.1.0 | New features |
| `node scripts/release.js major` | 1.1.0 → 2.0.0 | Big or breaking changes |
| `node scripts/release.js 1.2.3` | → 1.2.3 | An exact version (can't be lower than the current one) |
| `node scripts/release.js current` | tags 1.1.0 as is | Tagging the version already in the files, e.g. finishing a beta |

It updates the version in `manifest.json`, `rust/Cargo.toml` and `rust/Cargo.lock`, turns `## Unreleased` in the changelog into `## vX.Y.Z (date)`, commits all of that as "Release vX.Y.Z", and creates the tag `vX.Y.Z`. Then it prints the notes the release will show. Read them now: **nothing is published yet.**

**Step 2: push.** VS Code task *Release: push*, or:

```
git push --follow-tags
```

Then watch the **Actions** tab on GitHub. The Release run takes about 5 to 10 minutes. When it is green, the new release, with its notes and zip, appears on the Releases page.

### Beta (pre-release) builds

For a test build that people can download but that the OpenDeck plugin list **won't** offer:

| Command | Result |
| --- | --- |
| `node scripts/release.js minor-beta` | Files go to 1.1.0, tag `v1.1.0-beta.1` |
| `node scripts/release.js patch-beta` | Files go to 1.0.1, tag `v1.0.1-beta.1` |
| `node scripts/release.js beta` | Next beta of the current version: `v1.1.0-beta.2`, `-beta.3`, … (only the changelog changes) |

Push the same way. When the beta is good, run `node scripts/release.js current` and push to publish the final `v1.1.0`.

### The changelog

[`CHANGELOG.md`](CHANGELOG.md) is where the notes on every release come from.

- Every change that users notice gets a line under `## Unreleased`, in the same commit as the change. Use the headings `### Added`, `### Changed`, `### Fixed` and `### Removed`, and only the ones you need.
- Write for people who use the plugin: what they can do now, or what works again. Leave out changes to the code, scripts and docs that they won't notice.
- An entry for a beta lists what's new since the release before it. An entry for a stable release lists everything since the last **stable** release, because most people skip the betas. Before `node scripts/release.js current`, write that full list under `## Unreleased`.
- Leave the "Full Changelog" link out. [`scripts/changelog.js`](scripts/changelog.js) adds it.
- Links in an entry need the full `https://` address, because the text is also shown on the Releases page.

To see the notes for a release, run `node scripts/changelog.js v1.2.0`.

**Changing the notes of a release that's already out:**

1. Edit its entry in [`CHANGELOG.md`](CHANGELOG.md), commit and push.
2. On GitHub, open **Actions → Update release notes → Run workflow**, leave the mode on **preview**, and press the green button.
3. Open the run. Its summary shows the new text of each release that would change. Nothing has changed yet.
4. If it's right, run it again with the mode **publish**.

This replaces the whole text of those releases, so edit the file and not the release itself. It doesn't touch the zip, the tag, or which release is the latest.

### If something goes wrong

- **Made a tag but haven't pushed it yet, and want to undo:** first delete the tag, using the one you actually made:
  ```
  git tag -d v1.1.0
  ```
  Then look at what `release.js` printed:
  - **"Files already at … no release commit needed"**: you're done. There is no release commit, so don't undo anything else.
  - **Otherwise** it also made a commit. Run `git log -1 --oneline`. Only if that shows the "Release v…" commit you just made, remove it:
    ```
    git reset --hard HEAD~1
    ```
    This throws away the newest commit, whatever it is, so never run it if you see another commit there or have already pushed.
- **"The tag … already exists":** tags are never reused. Pick a higher version.
- **"CHANGELOG.md says nothing about …":** nothing was changed. Write the entry under `## Unreleased`, commit it, and run the script again.
- **Release run failed with "CHANGELOG.md has no entry":** the tag was made by hand. Nothing was published. Write the entry and use the script for the next version.
- **Release run failed with "Version mismatch":** the tag doesn't match the version in `manifest.json` / `rust/Cargo.toml`. That only happens if you tag by hand; use the script instead.
- **A Release run failed while building one platform:** click the failed job on the Actions page to read the error. Nothing is published unless every platform builds.
- **A Release run failed because of GitHub or the network** (a timeout or a failed download, for example): open the failed run on the Actions page and choose **Re-run jobs → Re-run failed jobs**. It builds the same tag again.
- **A Release run failed because of the code:** re-running won't help, because the tag still points at the old code. Fix and commit the problem, then release the next version: `node scripts/release.js patch`, or `node scripts/release.js beta` if it was a beta. Never delete or move the failed tag; it stays without a release, which is fine.

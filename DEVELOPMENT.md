# Development notes

For working on the plugin itself: building, testing, releasing, and how it works inside. To learn how to use the plugin, read the [README](README.md) and the [user guide](com.github.timsandtoms.steam-buttons.sdPlugin/README.md) instead.

All commands are run from the root of the repo (the folder with `README.md` in it), in VS Code's terminal.

- [Which document is for whom](#which-document-is-for-whom)
- [What's in the repo](#whats-in-the-repo)
- [One-time setup (Windows)](#one-time-setup-windows)
- [Tests](#tests)
- [Building and testing locally](#building-and-testing-locally-scriptspackagejs)
- [Publishing a release](#publishing-a-release-scriptsreleasejs)
- [How it works](#how-it-works)

## Which document is for whom

| Document | For | What belongs in it |
| --- | --- | --- |
| [`README.md`](README.md) | Users | What the plugin does, installing it, the first steps, privacy. OpenDeck shows this page to everyone who looks at the plugin, always the version on `main`. |
| [`com.github.timsandtoms.steam-buttons.sdPlugin/README.md`](com.github.timsandtoms.steam-buttons.sdPlugin/README.md) | Users | The user guide: every control and setting, and troubleshooting. It's also in the zip. |
| [`CHANGELOG.md`](CHANGELOG.md) | Users | What changed in each version. It's also the text of the releases. |
| [`com.github.timsandtoms.steam-buttons.sdPlugin/THIRD-PARTY-LICENSES.md`](com.github.timsandtoms.steam-buttons.sdPlugin/THIRD-PARTY-LICENSES.md) | Users | The licenses of the libraries, the font and the game art in the screenshots. It's also in the zip, because most of those licenses ask for that. |
| `DEVELOPMENT.md` | Developers | This page. |

- Say each thing in one place, and link to it from the others.
- Links in the first four need the full `https://` address, because they are also read outside GitHub's file view, where relative links don't work. Images are the exception: a relative path to a picture works on GitHub and in OpenDeck. Links to a heading on the same page (`#settings`) are fine.
- A change to the settings page usually needs a change to the user guide in the same commit.
- Screenshots only show games that share their art under a free license. Add each new game to [the list](com.github.timsandtoms.steam-buttons.sdPlugin/THIRD-PARTY-LICENSES.md#game-art-in-the-screenshots).
- Make a screenshot at least 1382 pixels wide. OpenDeck shows the README's pictures between about 690 and 960 pixels wide in the windows of common devices, so the details stay sharp, and there's no way to zoom in there.

## What's in the repo

- [`com.github.timsandtoms.steam-buttons.sdPlugin/`](com.github.timsandtoms.steam-buttons.sdPlugin) is the plugin folder OpenDeck installs: the [manifest](com.github.timsandtoms.steam-buttons.sdPlugin/manifest.json), the icons, and the settings page ([`ui/`](com.github.timsandtoms.steam-buttons.sdPlugin/ui), plain HTML and JavaScript that OpenDeck shows).
- [`rust/`](rust) is the plugin's background program, written in Rust. It is compiled into one file per platform, which goes into the plugin's `bin/` folder. Users need nothing else installed.
- [`scripts/`](scripts) has small Node.js helpers for building and releasing. Node is only needed on your computer for these, never by users.
- [`docs/images/`](docs/images) has the README's screenshots. Each one is there as a PNG, which the README uses, and as an SVG, which stays sharp at any size.
- [`.github/workflows/`](.github/workflows) has what GitHub runs: the tests on every push, the release build, and updating old release notes.
- [`.vscode/`](.vscode) has the tasks for VS Code's *Terminal → Run Task…* menu.

## One-time setup (Windows)

1. **Install Rust.** Download `rustup-init.exe` (64-bit) from <https://rustup.rs> and run it.
   - If it says the **Visual Studio C++ build tools** are missing, let it install them (option 1). This downloads Visual Studio Build Tools with the "Desktop development with C++" workload, which Rust uses to link Windows programs. It is a large download; accept the defaults. If you'd rather install them yourself, get [Build Tools for Visual Studio](https://visualstudio.microsoft.com/visual-cpp-build-tools/) and tick **Desktop development with C++**.
   - Then choose **1) Proceed with standard installation**.
2. **Close VS Code completely and open it again**, so its terminal picks up Rust.
3. Check it worked: `cargo --version` and `rustc --version` should each print a version.
4. Optional: install the **rust-analyzer** extension in VS Code (VS Code suggests it when you open the folder). It adds error highlighting and "go to definition" for the Rust code.

To update Rust later: `rustup update`.

## Tests

The tests live next to the code in [`rust/src/`](rust/src). GitHub runs them on Windows, macOS and Linux on every push. The settings page has no automatic tests, only a check for typing mistakes, so try it in OpenDeck after changing it.

| Command | VS Code task |
| --- | --- |
| `cargo test --manifest-path rust/Cargo.toml` | *Test: run unit tests* |

The first run downloads and compiles the libraries the plugin uses, so it takes a few minutes. Later runs are quick. It should end with `test result: ok.` and `0 failed`.

## Changing or updating a library

After you change [`rust/Cargo.toml`](rust/Cargo.toml) or run `cargo update`, write the list of licenses again, and commit it together with the change:

```
node scripts/licenses.js
```

It says that the list is up to date, or that it updated it. If you forget, the *check* job on GitHub fails and says so.

## Building and testing locally: `scripts/package.js`

Builds the plugin zip, so you can try changes in OpenDeck without publishing anything.

| Command | VS Code task | What it does |
| --- | --- | --- |
| `node scripts/package.js` | *Build: local plugin zip* | Compiles the program and builds `dist/com.github.timsandtoms.steam-buttons.sdPlugin.zip` |

- Install the zip from OpenDeck's **Plugins** tab to try it. It replaces the version you have; your buttons stay.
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

Push each release before you make the next one. GitHub ignores a push with more than three new tags, so nothing would be published.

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

## How it works

### The program and the settings page

OpenDeck starts the program and talks to it over a local WebSocket, with the messages of the Stream Deck plugin protocol. The settings page has its own connection to OpenDeck, and exchanges messages with the program through it (`sendToPlugin` and `sendToPropertyInspector`). The commands are in `command` in [`plugin.rs`](rust/src/plugin.rs).

| File | What it does |
| --- | --- |
| [`plugin.rs`](rust/src/plugin.rs) | The core: OpenDeck's messages, what each key shows, the settings page's commands. |
| [`steam.rs`](rust/src/steam.rs), [`vdf.rs`](rust/src/vdf.rs) | Finds Steam, and reads its library, play times and artwork files. |
| [`images.rs`](rust/src/images.rs), [`keyicon.rs`](rust/src/keyicon.rs) | Finds artwork and remembers it, and turns it into a picture for a key. |
| [`iconstore.rs`](rust/src/iconstore.rs) | The icons folder. |
| [`recent.rs`](rust/src/recent.rs), [`friends.rs`](rust/src/friends.rs), [`pools.rs`](rust/src/pools.rs) | What Launch Recent, Launch Friends and the pools show. |
| [`steamweb.rs`](rust/src/steamweb.rs), [`steamgriddb.rs`](rust/src/steamgriddb.rs), [`http.rs`](rust/src/http.rs) | Everything that goes online. |
| [`opener.rs`](rust/src/opener.rs), [`urltools.rs`](rust/src/urltools.rs) | Opens `steam://` URLs, and nothing else. |
| [`launch.html`](com.github.timsandtoms.steam-buttons.sdPlugin/ui/launch.html), [`launch.js`](com.github.timsandtoms.steam-buttons.sdPlugin/ui/launch.js) | The settings page. All five actions share it; each hides the parts it doesn't need. |

### What is read from Steam's files

| What | Where from |
| --- | --- |
| Installed games | `appmanifest_*.acf` in every library folder |
| Owned games that aren't installed | The app ids in `localconfig.vdf`, the collections and the library cache, named and filtered through `appcache/appinfo.vdf` |
| Non-Steam shortcuts | `userdata/<account>/config/shortcuts.vdf` |
| Play times | `LastPlayed` in `localconfig.vdf` and `appmanifest_*.acf`, and `LastPlayTime` in `shortcuts.vdf`. The newest wins. |
| The running game | `RunningAppID` in the Windows registry, or `registry.vdf` on Linux and macOS. It counts as played now, because Steam doesn't always save play times right away. So does a game launched from one of our keys. |

The library is read once and kept until the user presses Rescan. Launch Recent reads it again, at most once a minute, when a game was played that it doesn't know.

### Artwork

Artwork comes from Steam's library cache or the user's own custom artwork in Steam, and otherwise from Steam's servers. A failed search is remembered for 5 minutes. A key that has no picture looks again after pauses of 30 seconds, 2, 10 and 30 minutes, and when its panel opens. (A Launch key only does it when its panel opens, because the page makes its icon.)

Pictures are decoded and cropped in the program. If it can't read a picture that a browser may still be able to show, it passes the picture on inside an SVG, uncropped.

### Saved icons

An icon that isn't in the default style is saved in the icons folder as `<name> (Steam <appid>).jpg` or `<name> (non-Steam <appid>).jpg`. Only the part in brackets counts. `steam-buttons-icons.json` holds the style, crop and artwork behind each one. The folder is checked for changes every 10 seconds. The current pick of each pool is in `pool-state.json`, in the plugin's data folder (`%APPDATA%\steam-buttons` on Windows).

### Plugging in a device

When a device is plugged in or removed, OpenDeck draws the keys again from an older copy of the buttons. The program therefore sends every picture again 1, 4 and 10 seconds later (`on_devices_changed`). The settings page asks for the current settings when it opens (`getSettings`), instead of trusting the copy that OpenDeck passes along with the page.

### Limits on requests

| Request | How often |
| --- | --- |
| What the followed friends are playing | Every 30 seconds while a Launch Friends key is on screen, one request per 100 friends |
| The friend list | When a Launch Friends panel opens. Who your friends are is remembered for 10 minutes, or 30 seconds after **Refresh**. |
| Owned games | Every 30 minutes, or after a minute if it failed |
| Steam Web API, in total | At most 30 a minute and 20,000 a day. Steam allows 100,000 a day. When Steam asks to slow down, the plugin pauses for 2 minutes, doubling up to 30. |
| Store prices | At most once an hour per game, and 30 every 5 minutes. When the store refuses, prices pause for 10 minutes. |
| The store's currency | When the plugin's Settings open, at most every 6 hours |

API keys are part of the address of a Steam request, so never put an address in an error message or the log.

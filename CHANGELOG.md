# Changelog

What changed in each release of Steam Buttons, newest first.

## Unreleased

## v1.3.1 (2026-12-27)

### Fixed

- If OpenDeck was slow to answer when you opened a button's panel, changing a setting right away could erase your pools or put older settings back.
- The settings panel kept a second copy of your Steam and SteamGridDB API keys on your computer. They are now only kept in OpenDeck's plugin settings, and the old copy is removed the next time you open a button's panel.

## v1.3.0 (2026-12-27)

Everything new since v1.2.0, including the changes from the beta in between.

### Changed

- **Node.js is no longer needed.** The plugin's background program is now a single small native program, rewritten in Rust. All the features from v1.2.0 are still there.
- The zip includes programs for Windows (64-bit), macOS (Apple Silicon and Intel) and Linux (x64 and ARM64).
- Pressing a **Launch Recent** key always launches the game it shows.
- The plugin's **Settings** are in groups, and explain which buttons a change affects.
- The user guide covers all five actions and every setting, and is easier to look things up in.
- The zip includes the licenses of the libraries and the font that the plugin uses, in `THIRD-PARTY-LICENSES.md`.

### Fixed

- A key could stay without a picture until OpenDeck was restarted, if Steam's artwork couldn't be loaded the first time. The plugin now keeps looking, and looks again when you open the key's panel.
- After you plug in or remove a device, OpenDeck could put the same picture on every key. The plugin now puts the right ones back within about ten seconds.
- After you plug in or remove a device, opening a button's panel could bring back an older game or icon.
- A game's artwork that is slightly damaged or in an unusual format now shows on the key instead of nothing.
- **Launch Friends** could stop updating until OpenDeck was restarted. If you opened its panel while nobody was playing, it also didn't pick up a new game until you closed the panel.
- Your Steam Web API key could appear in error messages and in OpenDeck's log on your computer.
- Changing the default icon style no longer turns the icons of older buttons into saved icons.
- Saved icons are no longer forgotten when the icons folder is on a drive that isn't connected.
- Turning a knob quickly could leave an earlier game's picture on the key.
- **Clear unused custom entries** could forget games that a button on another profile uses. They are remembered again when you open that button's panel, and games in a pool are kept.
- In the crop editor, the arrow, zoom and rotate buttons work from the keyboard.
- Settings now says so when an API key you paste there can't be right.
- Clicking a launch option no longer drops parts of the URL that contain a `/`.

## v1.3.0-beta.1 (2026-12-20)

### Changed

- **Node.js is no longer needed.** The plugin's background program is now a single small native program, rewritten in Rust. All the features from v1.2.0 are still there.
- The zip includes programs for Windows (64-bit), macOS (Apple Silicon and Intel) and Linux (x64 and ARM64).

## v1.2.0 (2026-12-05)

Everything new since v1.0.0, including the changes from the betas in between.

### Added

- **Launch Recent**: a button that shows and launches one of your recently played games, from the most recent to the 50th. It updates by itself as you play.
- **Launch Friends**: a button that follows the friends you choose and launches the game one of them started most recently. If you don't own the game, it can open the store page instead and show the price on the icon, including sale prices. It needs your own free Steam Web API key.
- **Game pools**: make named lists of games, such as "Multiplayer". Browse a pool with a **Pool Knob**, in order or at random, and show and launch the current pick with a **Pool Display** key.
- **SteamGridDB art**: browse community grids, heroes, logos and icons, and put any of them on a button. It needs your own free SteamGridDB API key.
- **Saved icons**: a custom icon is now saved for its game and used on every button that shows that game. Icons are kept as pictures in a folder you can change in Settings.
- **Undo**, **Redo** and **Restore original** for icon changes.
- The crop editor can zoom out to 25%, so a wide logo fits on the key.

### Changed

- The default key icon now fits OpenDeck's rounded keys, without black corners.

### Removed

- The setting that listed owned games using your public Steam profile. If a game is missing from the list, add it with **Custom** and its AppID.

## v1.2.0-beta.2 (2026-12-04)

### Added

- **Launch Recent**: a button that shows and launches one of your five most recently played games, and updates by itself as you play.
- A **Load artwork** button in the SteamGridDB browser, for when the artwork didn't load. Opening the panel again now also retries.

### Changed

- The SteamGridDB settings for humorous and adult artwork now say that they include assets tagged as Humor and NSFW.

### Removed

- Animated SteamGridDB art, which was added in v1.2.0-beta.1. Playing it on the keys was too heavy for OpenDeck. Buttons that used it show a still picture instead.

## v1.2.0-beta.1 (2026-11-19)

### Added

- Animated SteamGridDB art, which plays on the key. A **Type** filter shows still art, animated art or both. (Removed again in v1.2.0-beta.2.)

### Changed

- The default key icon now fits OpenDeck's rounded keys, without black corners.
- **Restore original** is now a button next to Undo and Redo.

### Fixed

- **Restore original** now goes back to the icon the button had when you opened its panel, instead of the one it had when OpenDeck started.
- Messages from Undo, Redo and Restore original now appear right below those buttons, and are cleared when you open the panel again.

### Removed

- The setting that listed owned games using your public Steam profile. If a game is missing from the list, add it with **Custom** and its AppID.

## v1.1.1-beta.1 (2026-10-19)

### Fixed

- SteamGridDB icons that are `.ico` files now show on the key. Before, they could leave it black.

## v1.1.0-beta.1 (2026-10-19)

### Added

- **SteamGridDB art**: browse community grids, heroes, logos and icons, and put any of them on a button. It needs your own free SteamGridDB API key. Adult and humorous artwork is hidden unless you turn it on in Settings.
- **Undo**, **Redo** and **Restore original** for icon changes.
- The crop editor can zoom out to 25%, so a wide logo fits on the key.

## v1.0.0 (2026-10-18)

The first release. It needs Node.js 20 or newer.

### Added

- **Launch**: a button that starts a Steam game, a program or a non-Steam shortcut. Pick it from your Steam library and the button gets its icon.
- A searchable list of installed games, owned games that aren't installed, and non-Steam shortcuts. Add anything that's missing by its AppID.
- Icons from Steam's own artwork: cropped cover art, the whole cover or Steam's small icon.
- A crop editor to move, zoom and rotate the artwork.
- Launch options you can add with one click, such as `-novid` or `-windowed`.
- A choice of how each button starts its game: run, launch, or show Steam's launch-option picker.
- Works on Windows, macOS and Linux, including Flatpak Steam.

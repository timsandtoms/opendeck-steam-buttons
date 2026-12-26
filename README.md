# Steam Buttons for OpenDeck

Launch Steam games, programs and non-Steam shortcuts from an [OpenDeck](https://github.com/nekename/OpenDeck) button. Pick a title from your Steam library and the button gets its icon and the `steam://` link that starts it. Icons come from Steam's own artwork or from community art on [SteamGridDB](https://www.steamgriddb.com/).

## Features

- **Your whole library in one list**: installed games, games you own but haven't installed, and your non-Steam shortcuts, with filters and search.
- **Automatic button icons** from Steam's artwork: cropped cover art, the whole cover, or Steam's small icon.
- **Custom crop editor**: drag, zoom and rotate the art until it fits the key the way you want.
- **SteamGridDB art**: browse grids, heroes, logos and icons from the community and put any of them on a button (needs a free API key).
- **Launch options**: add options like `-novid` or `-windowed` to a button with one click.
- **Run, launch or show Steam's launch-option picker**, per button.
- **Undo / redo** for every icon change.
- **Launch Recent**: a button that always shows and launches your Nth most recently played game (up to the 50th), like the recent games in Steam's tray menu, and updates by itself.
- **Launch Friends**: a button that follows the friends you choose and launches whatever one of them just started (or opens its store page, with the price on the icon, if you don't own it). Needs a free Steam Web API key.
- **Pools of games on knobs**: make pools like "Multiplayer" or "Singleplayer", browse one with a knob (in order or at random), and launch from the knob or from a Pool Display key.
- **Icons are saved per game**: a custom icon follows its game to every button that shows it, and is kept as a picture in a folder you choose.
- Works on **Windows, macOS and Linux**, including Flatpak Steam.

## Requirements

- OpenDeck
- Windows 10 or newer (64-bit), macOS 10.15 or newer (Apple Silicon or Intel), or Linux (x64 or ARM64). Nothing else to install: the plugin is a single small program.
- Steam installed and signed in at least once

## Install

Install **Steam Buttons** from OpenDeck's plugin list.

Or download `com.github.timsandtoms.steam-buttons.sdPlugin.zip` from the [latest release](https://github.com/timsandtoms/opendeck-steam-buttons/releases/latest) and install it from OpenDeck's Plugins tab.

See the [changelog](https://github.com/timsandtoms/opendeck-steam-buttons/blob/main/CHANGELOG.md) for what's new in each version.

## Getting started

1. Drag **Steam Buttons → Launch** onto a key.
2. Click the search box and pick a game or program. The key takes its icon right away.
3. Optional: change the icon style, add launch options, or choose **SteamGridDB art…** for community artwork.

For your recently played games, drag **Steam Buttons → Launch Recent** onto a key and pick which one it shows (1 = most recent, up to 50). The key changes by itself when you play something else; while its panel is open it holds still so you can edit the icon.

## SteamGridDB

To use SteamGridDB art you need your own free API key: sign in at [steamgriddb.com](https://www.steamgriddb.com/), go to **Preferences → API**, and paste the key into the plugin's **Settings**. The key stays on your computer and is only ever sent to steamgriddb.com. Assets tagged as NSFW or Humor are hidden unless you turn them on in Settings.

## Privacy

The plugin reads your Steam library from the files on your computer. It only goes online to fetch missing artwork and names from Steam (which can be turned off in Settings), to fetch SteamGridDB art when you ask for it, and, for Launch Friends keys, to ask Steam what the friends you chose are playing (with your own Steam Web API key) and look up store prices.

## Troubleshooting

- **"Steam wasn't found"**: enter your Steam folder in Settings.
- **A Launch Recent key is slow to change after you start a game**: it usually updates within a few seconds, but Steam sometimes saves play times later. Games started from one of this plugin's keys move to the top straight away.
- **Nothing happens when you press the key**: check OpenDeck's plugin log. On Linux the plugin tries `xdg-open`, `gio open`, `flatpak-spawn --host xdg-open`, then `steam`.
- **SteamGridDB says the key was rejected**: copy it again from steamgriddb.com → Preferences → API (no spaces).
- **SteamGridDB has nothing for a title**: use the search box in the SteamGridDB panel to pick the right game. Non-Steam shortcuts are matched by name, so they often need this.
- **Launch options are ignored**: Steam decides whether to honour options passed this way, and some games ignore them.
- **An owned game is missing from the list**: Steam only mentions some uninstalled games in its local files. Press Rescan (↻), or add the game with **Custom** by typing its AppID.

Full details on every control are in the [plugin guide](https://github.com/timsandtoms/opendeck-steam-buttons/blob/main/com.github.timsandtoms.steam-buttons.sdPlugin/README.md).

## License

[MIT](https://github.com/timsandtoms/opendeck-steam-buttons/blob/main/LICENSE)

Not affiliated with or endorsed by Valve. Steam is a trademark of Valve Corporation.

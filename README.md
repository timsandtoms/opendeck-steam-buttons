# Steam Buttons for OpenDeck

Launch Steam games, programs and non-Steam shortcuts from an [OpenDeck](https://github.com/nekename/OpenDeck) button. Pick a title from your Steam library and the button gets its icon and the `steam://` link that starts it. Icons come from Steam's own artwork or from community art on [SteamGridDB](https://www.steamgriddb.com/).

**Using the plugin?** This page gets you started, and the [user guide](https://github.com/timsandtoms/opendeck-steam-buttons/blob/main/com.github.timsandtoms.steam-buttons.sdPlugin/README.md) explains every control. The [changelog](https://github.com/timsandtoms/opendeck-steam-buttons/blob/main/CHANGELOG.md) says what's new in each version.

![OpenDeck with a 15-key device. Eleven keys show the covers of games and one shows two friends. The settings of the selected key are below the keys, and the five Steam Buttons actions are in the list on the right.](docs/images/window-keys.png)

## Features

- **Your whole library in one list**: installed games, games you own but haven't installed, and your non-Steam shortcuts, with filters and search.
- **Automatic button icons** from Steam's artwork: cropped cover art, the whole cover, or Steam's small icon.
- **Custom crop editor**: drag, zoom and rotate the art until it fits the key the way you want.
- **SteamGridDB art**: browse grids, heroes, logos and icons from the community and put any of them on a button.
- **Launch options**: add options like `-novid` or `-windowed` to a button with one click.
- **Run, launch or show Steam's launch-option picker**, per button.
- **Undo / redo** for every icon change.
- **Launch Recent**: a button that always shows and launches your Nth most recently played game (up to the 50th), and updates by itself.
- **Launch Friends**: a button that follows the friends you choose and launches whatever one of them just started, or opens its store page if you don't own it.
- **Pools of games on knobs**: make pools like "Multiplayer" or "Singleplayer", browse one with a knob (in order or at random), and launch from the knob or from a Pool Display key.
- **Icons are saved per game**: a custom icon follows its game to every button that shows it, and is kept as a picture in a folder you choose.
- Works on **Windows, macOS and Linux**, including Flatpak Steam.

## Screenshots

**Browse games with knobs.** Give a knob a pool of games, turn it to go through them, and press it to launch the one it shows. A Pool Display key, like the one with the tower here, shows the latest pick.

![OpenDeck with a device that has ten keys and four knobs. Three knobs each show a game from their own pool, and the Pool Editor is open below them.](docs/images/window-knobs.png)

**Pick a game.** Type part of its name, or scroll through your library.

![The settings of a Launch key, with a search box and a list of games.](docs/images/panel-list.png)

**Crop the icon yourself.** Drag, zoom and rotate the art until it fits the key.

![The crop editor: a picture of a penguin, with controls to zoom, move and rotate it.](docs/images/panel-crop.png)

## Requirements

- OpenDeck.
- Windows 10 or newer (64-bit), macOS 10.15 or newer (Apple Silicon or Intel), or Linux (x64 or ARM64).
- Steam, installed and signed in at least once.

There is nothing else to install: the plugin is a single small program.

## Install

Install **Steam Buttons** from OpenDeck's plugin list.

Or download `com.github.timsandtoms.steam-buttons.sdPlugin.zip` from the [latest release](https://github.com/timsandtoms/opendeck-steam-buttons/releases/latest) and install it from OpenDeck's Plugins tab.

## Getting started

1. Drag **Steam Buttons → Launch** onto a key.
2. Click the search box and pick a game or program. The key takes its icon right away.
3. Optional: change the icon style, add launch options, or choose **SteamGridDB art…** for community artwork.

For your recently played games, drag **Steam Buttons → Launch Recent** onto a key and pick which one it shows (1 = most recent, up to 50).

Two features need a free key of your own. The panel asks for it the first time, and it's kept on your computer.

| Feature | Key | Where to get it |
| --- | --- | --- |
| SteamGridDB art | SteamGridDB API key | [steamgriddb.com](https://www.steamgriddb.com/) → **Preferences → API** |
| Launch Friends | Steam Web API key | [steamcommunity.com/dev/apikey](https://steamcommunity.com/dev/apikey) |

## Privacy

The plugin reads your Steam library from the files on your computer. It goes online only for these things:

- **Missing artwork and names**, from Steam. You can turn this off in Settings.
- **SteamGridDB art**, when you choose it. Your SteamGridDB key is only sent to steamgriddb.com.
- **Launch Friends**: what the friends you chose are playing, your friend list, the games you own, and store pages and prices. Your Steam Web API key is only sent to Steam.
- **The currency of the Steam store**, when you open the plugin's Settings, to say which prices you'll see.

## Help

Something not working? See [Troubleshooting](https://github.com/timsandtoms/opendeck-steam-buttons/blob/main/com.github.timsandtoms.steam-buttons.sdPlugin/README.md#troubleshooting) in the user guide.

## For developers

Building the plugin, testing it and publishing releases is described in [DEVELOPMENT.md](https://github.com/timsandtoms/opendeck-steam-buttons/blob/main/DEVELOPMENT.md). You don't need any of it to use the plugin.

## License

[MIT](https://github.com/timsandtoms/opendeck-steam-buttons/blob/main/LICENSE). The games in the screenshots aren't ours: they belong to their makers, and are only there as examples. See [licenses and credits](https://github.com/timsandtoms/opendeck-steam-buttons/blob/main/com.github.timsandtoms.steam-buttons.sdPlugin/THIRD-PARTY-LICENSES.md) for them, and for the libraries the plugin uses.

Not affiliated with or endorsed by Valve. Steam is a trademark of Valve Corporation.

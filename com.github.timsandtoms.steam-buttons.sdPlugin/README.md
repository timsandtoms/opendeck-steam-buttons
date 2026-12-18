# Steam Buttons for OpenDeck

One action, **Launch**. Pick a game or program from your Steam library and the button gets its icon and the `steam://` URL that starts it. Pressing the button opens that URL.

## Requirements

* OpenDeck on Windows (64-bit), macOS (Apple Silicon or Intel) or Linux (x64 or ARM64). Nothing else to install.
* Steam installed and signed in at least once

## Install

Copy the `com.github.timsandtoms.steam-buttons.sdPlugin` folder from a release zip (it includes the `bin` folder with the program) into OpenDeck's `plugins` folder and restart OpenDeck
(Linux `~/.config/opendeck/plugins/`, Windows `%appdata%\opendeck\plugins\`, macOS `~/Library/Application Support/opendeck/plugins/`),
or use the plugin install-from-file option in OpenDeck with the supplied `.zip` / `.streamDeckPlugin`.

## Using it

1. Drag **Steam Buttons → Launch** onto a key.
2. Click the search box and pick a title. The URL field fills in and the key takes the title's icon.
3. Optional: switch **run / launch / dialog**, click launch-option buttons, change the icon style, or edit the URL by hand.

| Control | What it does |
| --- | --- |
| **Steam URL** | What is opened when you press the key. Only `steam://` URLs are ever opened. |
| **run / launch / dialog** | Rewrites only the verb and mode segment; language and launch options are kept. `run` = `steam://run/<id>`, `launch` = `steam://launch/<id>`, `dialog` = `steam://launch/<id>/dialog` (Steam's launch-option picker). Hover a button for details. |
| **Make … the default?** | Sets which method new selections use. Also in Settings. |
| **Installed / Not installed / Custom / Everything** | Filter the list. The counts beside the buttons are installed / not installed / custom / total. |
| **Custom** | For an AppID that isn't listed: type it (or paste a store link) into the box. Artwork and, where available, the name are looked up. Entries you use are remembered; **Clear unused custom entries** forgets those no button is using. |
| **Rescan** (↻) | Re-reads Steam. The scan is otherwise done once per session and kept. |
| **Launch options** | Click to add/remove an option; highlighted = present. `-w 1280` replaces an existing `-w 1920` rather than duplicating it. **Edit list** lets you add, rename and remove buttons (shared by all keys). |
| **Button icon** | Icon style for *this* button: cover art cropped, whole cover art, Steam's small icon, **Custom crop…**, or **SteamGridDB art…** (see below). |
| **Undo / Redo / Restore original** | Under Button icon. Every icon change (a new style, a SteamGridDB pick, a whole crop-editing session) is one step, so a mis-click is one click to take back. **Restore original** jumps to the icon the button had when you opened the panel. Ctrl/Cmd+Z undoes, and Ctrl/Cmd+Y or Ctrl/Cmd+Shift+Z redoes (outside text boxes). History lasts while the panel is open and starts over when you pick a different title. |
| **Custom crop…** | Opens a square editor on the cover art. Drag the picture to move it, or use the arrow buttons — they move the picture itself, the same direction as dragging (press and hold to repeat, faster the longer you hold). Scroll, the slider, or the +/− buttons zoom (50%–400%; below 100% shows more of the art, with black around it). The rotate buttons and slider turn the picture (−180° to 180°); the square is always filled, with black in any corner the picture doesn't reach. The dot button re-centres both ways; **Center horizontally** / **Center vertically** re-centre just that one axis, handy for lining up a logo without disturbing the other axis or the zoom. None of the centering buttons touch zoom or rotation. The key updates as you go; **Reset** goes back to the automatic crop, **Done** closes the editor, and **Edit crop…** reopens it. The crop is kept per button and is cleared when you pick a different title. It is not offered as a default for new entries. Zoom goes down to 25% so a wide logo can be shown whole. |
| **SteamGridDB art…** | Browse community artwork from [steamgriddb.com](https://www.steamgriddb.com/) and put it on the button, laid out like the site: the game (found by its Steam app id; use the search box to switch to another), **Grids / Heroes / Logos / Icons** tabs, **Style** and **Size** filters, and a wall of artwork. **Load artwork** (or **Reload artwork**) fetches the wall again, e.g. if it didn't load when you opened the panel. Click any piece to preview it on the key straight away; click another to try it. **Adjust crop…** opens the crop editor above on that artwork (logos start fitted whole). Only still images are listed. Assets tagged as NSFW or Humor are hidden unless you allow them in Settings. Needs a free API key, see below. |
| **Settings → SteamGridDB API key** | Your own key, from steamgriddb.com → Preferences → API. The first time you choose SteamGridDB art the panel asks for it, or paste it here. It is kept in OpenDeck's plugin settings on your computer and is only ever sent to steamgriddb.com. |
| **Settings → Default button icon for new entries** | The style new selections start with. Changing it never affects buttons that already have a title. |

URL shapes produced:

```
steam://run/730                                   run
steam://run/730//-novid%20-windowed/              run + launch options
steam://launch/730                                launch
steam://launch/730/dialog                         dialog
steam://launch/730/dialog//-novid%20-windowed/    dialog + launch options
steam://rungameid/<64-bit id>                     non-Steam shortcuts
```

## Launch Recent

Drag **Steam Buttons → Launch Recent** onto a key. It shows and launches one of your recently played games, like the recent games in Steam's tray menu, and follows the list by itself as you play.

| Control | What it does |
| --- | --- |
| **Recently played game** | Which one the key shows: 1 is the most recent, up to 50. Clicking a game in the list below picks its number. Only the 50 most recent games are tracked, and a number past the end of the list leaves the key on its default icon until you have played that many. |
| **Button icon** | The full icon editor, as on a Launch button, for the game the key shows right now. The icon belongs to that game (see *Saved icons*). |
| **Show the game's name as the button title** | Puts the name on the key and keeps it up to date. Off, the plugin leaves the title alone, so one typed into OpenDeck stays. |
| **Check again** | Re-reads Steam now (it is otherwise checked every few seconds while the key is on screen). |

**While a Launch Recent key's panel is open, that key stays on the game it showed when you opened it**, so the icon you are editing doesn't change under you. It catches up as soon as you open another key or close the panel. Other Launch Recent keys keep moving.

Only installed games and non-Steam shortcuts are listed. The key launches with the default method from Settings (`run`, `launch` or `dialog`), and uses the same Steam folder and online-artwork settings.

Play times come from Steam's files: `LastPlayed` in `userdata/<you>/config/localconfig.vdf` and in each `appmanifest_*.acf`, and `LastPlayTime` in `shortcuts.vdf`; the newest wins. Steam doesn't always save these the moment a game starts, so the game Steam reports as running (`RunningAppID` in the Windows registry, or `registry.vdf` on Linux / macOS) and any game launched from one of this plugin's keys count as played right away.

## Launch Friends

Drag **Steam Buttons → Launch Friends** onto a key, tick the friends it should follow, and it shows and launches the game one of them most recently started.

It needs your own **Steam Web API key** (free at [steamcommunity.com/dev/apikey](https://steamcommunity.com/dev/apikey); no password). Steam doesn't keep friends' status on your computer, so the plugin asks Steam's servers, every 30 seconds while the key is on screen and only about the friends that key follows. The key is stored in OpenDeck's plugin settings and only sent to Steam. Notification settings in Steam make no difference.

What the key is used for, and how often:

| Use | How often |
| --- | --- |
| What the friends you follow are playing | Every 30 seconds while a Launch Friends key is on screen (one request per 100 friends) |
| Your friend list | When you open a Launch Friends panel (at most every 30 seconds) |
| Your list of owned games | Every 30 minutes |

Steam allows 100,000 Web API requests a day per key. The plugin never makes more than 30 a minute or 20,000 a day, and if Steam asks it to slow down it pauses (2 minutes, doubling up to 30). Store prices don't use the key: each game's price is looked up at most once an hour, no more than 30 prices every 5 minutes, and if the store refuses, prices pause for 10 minutes.

**Limitation:** Steam only reports a friend's current game when their profile's game details are visible to your key. Friends whose profile is private or friends-only (marked *hidden* in the list) may never show a game. Steam also doesn't say when a friend started playing, so "most recently started" means the plugin noticed it most recently (within about 30 seconds).

| Control | What it does |
| --- | --- |
| **Friends to follow** | Your friend list with their status; ticked friends come first. **Refresh** reloads it. |
| **Which games** | *Only games installed on this computer*, *Any game I own* (Steam's list of your games, plus what is on this computer), or *Any game*: games you don't own open their store page instead of launching. |
| **Show the price on games I don't own** | Appears under **Which games** only when *Any game* is chosen. Draws the store price on the icon. On sale, the sale price is shown in green above the normal price. Settings → **Prices for** picks the country; by default Steam picks a region from your connection, and the line below that setting says which currency it gives, so you can tell whether to change it. |
| **When nobody is playing** | Show the followed friend who is online (Online before Away before Busy; among equals, whoever came online most recently), or the action's default icon if nobody is; or **keep the last game**. |
| **Button icon** | The full icon editor, for the game the key shows right now; saved for that game like every other icon. |

Friends playing non-Steam games are ignored, unless you have a game or shortcut with the same name. Settings → **Store pages open in** chooses Steam or your web browser. While the key's panel is open the key holds still, as Launch Recent does.

## Pools: Pool Knob and Pool Display

A **pool** is a named list of games, such as *Multiplayer* or *Singleplayer*. Each pool has a current pick that knobs move and displays show.

* **Pool Knob** goes on a knob (dial). Each direction has its own setting: **next** or **previous** game in the pool, **a random game**, or **back to the previous pick** (retracing earlier picks one at a time; after going back, a turn set to random steps forward through those picks again before picking new ones). The defaults are next for clockwise and previous for counterclockwise. Pressing it launches the pick, picks at random, or does nothing; tapping its screen (on devices where knobs have one, like the Stream Deck +) does the same, separately configurable. If the knob has a screen strip, it shows the pick's icon there, without a title.
* **Pool Display** goes on any key with a screen (or a screen-strip slot). It shows the latest pick from the pools you tick (none ticked = all pools), whichever pool changed last, and pressing it launches that game. So knobs on one device (for example an Ajazz AKP03E) can drive a display on another (an AKP153E), and several knobs, one per pool, can share one display.

Pools are created, renamed, deleted and filled in the **Pool Editor** in either action's panel: **New pool**, **Current pool name**, and the search box (click a game to add it; click it again to take it out). Order them by hand (drag, or the arrows), A–Z, or recently played first. Pools are kept in the plugin's settings, so removing a knob or display doesn't delete its pool; picks are kept in `pool-state.json` in the plugin's data folder so they survive restarts. The icon editor in these panels edits the current pick's icon, saved for that game as usual.

## Saved icons

An icon that differs from the default (another built-in style, a custom crop, SteamGridDB art) is saved for its game, and used whenever that game is put on a key by any action. Changing it on one key changes it on every key showing that game; choosing the default style deletes the saved icon, and those keys go back to the default.

The icons are pictures in the **Icons folder** (Settings), named after the game so they are easy to find: `Half-Life 2 (Steam 220).jpg`, `My Emulator (non-Steam 2147483649).jpg`. The part in brackets links a file to its game; the name before it can be anything. You can replace a picture (`.jpg` or `.png`) or delete it, and keys follow within about ten seconds. `steam-buttons-icons.json` in the same folder remembers how each icon was made, so it can be edited again.

The folder defaults to the plugin's data folder: `%APPDATA%\steam-buttons\icons` on Windows, `~/Library/Application Support/steam-buttons/icons` on macOS, `~/.local/share/steam-buttons/icons` on Linux. When you change it, the panel offers to move the icons saved so far.

## How the library is found

* **Installed**: `appmanifest_*.acf` in every Steam library folder (Proton, Steam Linux Runtime, redistributables and other tools are hidden).
* **Owned, not installed**: app ids that Steam's local caches mention (your `localconfig.vdf`, collections, library cache), named and filtered through `appcache/appinfo.vdf`. A game Steam's caches don't mention can still be added with **Custom** and its AppID.
* **Non-Steam**: `userdata/<you>/config/shortcuts.vdf`.
* **Several Steam accounts on one PC**: only the account that signed in most recently is read (its shortcuts, collections and artwork). Installed games are machine-wide, so they appear whoever is signed in. After switching accounts in Steam, press Rescan.

The scan runs once per session (the first time an inspector opens) and is kept until you press Rescan or restart OpenDeck.

Icons come from Steam's local library cache (or your own custom artwork), or from SteamGridDB if you choose that option. Missing artwork and names for custom AppIDs are looked up from Steam's servers unless you turn that off in Settings. The plugin re-applies the icon it saved for a key whenever OpenDeck loads it.

## Troubleshooting

* **"Steam wasn't found"**: enter the Steam folder in Settings.
* **Nothing happens on press**: check the plugin log. On Linux the plugin tries `xdg-open`, `gio open`, `flatpak-spawn --host xdg-open`, then `steam`.
* **SteamGridDB says the key was rejected**: copy it again from steamgriddb.com → Preferences → API (no spaces) and paste it into Settings.
* **SteamGridDB has nothing for a title**: use the search box in the panel to pick the matching game; non-Steam shortcuts are matched by name, so they often need this.
* The SteamGridDB option needs internet access. Art already on a key keeps working offline, because the finished icon is stored with the button.
* Steam decides whether it honours launch options passed via URL; some titles ignore them.
* Flatpak Steam: the plugin looks in `~/.var/app/com.valvesoftware.Steam`. If OpenDeck itself is sandboxed it may need read access to that folder.

# Steam Buttons: user guide

Every action, control and setting of the plugin. To install it and set up a first button, start with the [main page](https://github.com/timsandtoms/opendeck-steam-buttons#readme).

- [The five actions](#the-five-actions)
- [Launch](#launch)
- [Button icons](#button-icons)
- [Launch Recent](#launch-recent)
- [Launch Friends](#launch-friends)
- [Pools: Pool Knob and Pool Display](#pools-pool-knob-and-pool-display)
- [Settings](#settings)
- [Which games are in the list](#which-games-are-in-the-list)
- [Troubleshooting](#troubleshooting)

## The five actions

| Action | Goes on | What it does |
| --- | --- | --- |
| **Launch** | A key | Launches the game or program you pick. |
| **Launch Recent** | A key | Shows and launches one of your recently played games, and follows along as you play. |
| **Launch Friends** | A key | Shows and launches the game one of your friends just started. |
| **Pool Knob** | A knob | Browses a pool (a list of games you made) and launches the pick. |
| **Pool Display** | A key, or the screen of a knob | Shows and launches the latest pick from your pools. |

## Launch

1. Drag **Steam Buttons → Launch** onto a key.
2. Click the search box and pick a title. The **Steam URL** fills in, and the key takes the title's icon.
3. Optional: switch between **run / launch / dialog**, click launch options, change the icon, or edit the URL by hand.

| Control | What it does |
| --- | --- |
| **Steam URL** | What is opened when you press the key. Only `steam://` URLs are ever opened. |
| **run / launch / dialog** | How Steam starts the game. **run** is the normal way. **launch** is another way to start it, to try if run doesn't do what you want. **dialog** asks Steam to show its launch-option picker, for games with several modes. Your launch options are kept when you switch. |
| **Make … the default?** | Makes this method the one that newly picked games get. It's also in Settings. |
| **Installed / Not installed / Custom / Everything** | Filters the list. The line below the buttons counts the titles in each group. |
| **Custom** | For a game that isn't in the list: type its AppID, or paste a link to its store page. The plugin looks up the artwork and, where possible, the name. The AppIDs you use are remembered. **Clear unused custom entries** forgets the ones no button uses. |
| **Rescan** (↻) | Reads your Steam library again, for example after you installed a game. |
| **Launch options** | Click one to add or remove it. A highlighted option is in the URL. `-w 1280` replaces `-w 1920` instead of adding a second one. **Edit list** adds, changes and removes the options offered here; every Launch button shares the list. |

These are the URLs the plugin makes, in case you want to edit one by hand:

| URL | What it is |
| --- | --- |
| `steam://run/730` | run |
| `steam://run/730//-novid%20-windowed/` | run, with launch options |
| `steam://launch/730` | launch |
| `steam://launch/730/dialog` | dialog |
| `steam://launch/730/dialog//-novid%20-windowed/` | dialog, with launch options |
| `steam://rungameid/<long number>` | a non-Steam shortcut |

## Button icons

Every action has the same **Button icon** controls. They change the icon of the game the key shows.

| Choice | What you get |
| --- | --- |
| **Cover art, cropped to a square** | A square from near the top of the cover, where the title usually is. |
| **Cover art, whole image** | The whole cover, with black beside it. |
| **Small game icon** | The small icon Steam shows in its library list. |
| **Custom crop…** | The cover, cropped the way you want. See below. |
| **SteamGridDB art…** | Artwork made by the community. See below. |

**Undo**, **Redo** and **Restore original** work on every icon change. A whole session in the crop editor counts as one change. **Restore original** goes back to the icon the button had when you opened the panel. Ctrl+Z undoes and Ctrl+Y redoes, as long as you aren't typing in a box (use Cmd on a Mac). The history starts over when you open the panel again or pick another title.

### Custom crop

- **Move**: drag the picture, or use the arrows. Hold an arrow to keep going. The dot in the middle centers the picture both ways; **Center horizontally** and **Center vertically** do one direction.
- **Zoom**: scroll over the picture, or use the slider or the − and + buttons, from 25% to 400%. 100% fills the square, and less shows more of the art.
- **Rotate**: use the slider or the buttons beside it.
- **Reset** goes back to the automatic crop. **Done** closes the editor, and **Edit crop…** opens it again.

The key changes as you go. Anything the picture doesn't reach is black.

### SteamGridDB art

This needs a free API key: sign in at [steamgriddb.com](https://www.steamgriddb.com/), open **Preferences → API**, copy the key, and paste it when the panel asks for it.

- The panel looks up your game by itself. If it finds the wrong one, use the search box to pick another.
- Choose **Grids**, **Heroes**, **Logos** or **Icons**, and filter by **Style** and **Size**.
- Click a picture to put it on the button. Click another to try that one.
- **Adjust crop…** opens the crop editor on that picture.
- **Load artwork** or **Reload artwork** asks SteamGridDB again, for example after your connection dropped.

Only still pictures are listed. Artwork tagged as Humor or NSFW is hidden unless you turn it on in Settings.

### Saved icons

An icon that differs from the default is saved for its game. Every key that shows the game uses it, whichever action the key has. Change it on one key and it changes on all of them. Go back to the default style and the saved icon is deleted.

The saved icons are pictures in the **Icons folder**, named after their game, such as `Half-Life 2 (Steam 220).jpg` or `My Emulator (non-Steam 2147483649).jpg`. The part in brackets links the file to its game. The name before it can be anything.

- You can replace a picture with your own `.jpg` or `.png`, or delete it. The keys follow within about ten seconds.
- Keep `steam-buttons-icons.json`. It remembers how each icon was made, so that you can edit it again.
- If the folder is on a drive that isn't connected, nothing is forgotten. The icons come back when the drive does.

Unless you choose another folder in Settings, the icons are here:

| System | Icons folder |
| --- | --- |
| Windows | `%APPDATA%\steam-buttons\icons` |
| macOS | `~/Library/Application Support/steam-buttons/icons` |
| Linux | `~/.local/share/steam-buttons/icons` |

## Launch Recent

Drag **Steam Buttons → Launch Recent** onto a key. It shows and launches one of your recently played games, like the recent games in Steam's tray menu.

| Control | What it does |
| --- | --- |
| **Recently played game** | Which game the key shows: 1 is the most recent, up to 50. You can also click a game in the list. |
| **Show the game's name as the button title** | Puts the name on the key and keeps it up to date. When it's off, the key keeps the title you typed in OpenDeck. |
| **Check again** | Reads the play times again now. The plugin also does this by itself every few seconds. |
| **Button icon** | Changes the icon of the game the key shows right now. |

**While the panel is open, the key stays on the same game**, so that you can edit its icon. It catches up when you open another key or close the panel.

Only installed games and non-Steam shortcuts are listed. If you ask for a game past the end of the list, the key shows its default icon until you have played that many.

## Launch Friends

1. Drag **Steam Buttons → Launch Friends** onto a key.
2. Paste your **Steam Web API key**. It's free at [steamcommunity.com/dev/apikey](https://steamcommunity.com/dev/apikey), and it isn't your password. The plugin needs it because Steam doesn't keep your friends' status on your computer.
3. Tick the friends the key should follow.

The key then shows and launches the game that one of them started most recently.

| Control | What it does |
| --- | --- |
| **Friends to follow** | Your friends and what they are doing. The ones you follow come first. **Refresh** loads the list again. |
| **Which games** | *Only games installed on this computer*, *Any game I own*, or *Any game*. A game you don't own opens its store page. |
| **Show the price on games I don't own** | Appears when you choose *Any game*. Puts the store price on the icon. On sale, the sale price is in green above the normal price. |
| **When nobody is playing** | *Show a friend who is online*: online friends come first, then Away, then Busy. If nobody is online, the key shows its default icon. *Keep the last game* leaves the last game on the key. |
| **Button icon** | Changes the icon of the game the key shows right now. |

Like Launch Recent, the key stays on the same game while its panel is open.

**What Steam doesn't tell:**

- Steam only says what a friend is playing if your key may see their game details. Friends marked *hidden* have a private or friends-only profile, and may never show a game.
- Steam doesn't say when a friend started a game. The plugin looks every 30 seconds, so the most recent game is the one it noticed last.
- A friend's non-Steam game only counts if you have a game or shortcut with the same name.

## Pools: Pool Knob and Pool Display

A **pool** is a list of games with a name, such as *Multiplayer*. Each pool has a current pick. Knobs change the pick, and displays show it.

**To set one up:**

1. Drag **Steam Buttons → Pool Knob** onto a knob.
2. Click **New pool** and give it a name.
3. Add games with the search box. Click a game in the list again to take it out.
4. If the knob has no screen of its own, drag **Pool Display** onto a key, on the same device or another one.

| Pool Knob | What it does |
| --- | --- |
| **This knob's pool** | The pool the knob browses. |
| **Turning clockwise** and **counterclockwise** | The next or previous game, a random game, or back to the previous pick. After going back, a turn set to random first steps forward through the same picks again. |
| **Pressing the knob** and **Tapping its screen** | Launches the pick, picks at random, or does nothing. |

| Pool Display | What it does |
| --- | --- |
| **Show the latest pick from** | The pools this key follows. It shows the pick of the pool that changed last. Tick none to follow every pool. |
| Pressing the key | Launches the game it shows. |

| Pool Editor (in both panels) | What it does |
| --- | --- |
| **New pool / Delete** | Makes a new pool, or deletes this one after you click a second time. |
| **Current pool name** | Renames the pool. |
| **Order** | *Your order* (drag the games, or use the arrows), *A–Z*, or *Recently played first*. |

Any number of knobs and displays can use the same pool. Removing a knob or display doesn't delete its pool, and the picks are still there after a restart. **Button icon** changes the icon of the current pick.

## Settings

Open **Settings** at the bottom of any Steam Buttons panel. They apply to every key.

| Setting | What it does |
| --- | --- |
| **Default for new selections** | How a newly picked game is started. Launch buttons you already have don't change. Launch Recent, Launch Friends and the pools always use this one. |
| **Default button icon for new entries** | The icon style a newly picked game gets. Launch buttons you already have don't change. Launch Recent, Launch Friends and the pools use it for every game without a saved icon. |
| **Steam folder** | Only needed if the plugin doesn't find Steam by itself. |
| **Icons folder** | Where the [saved icons](#saved-icons) are kept. When you change it, the panel asks whether to move them. |
| **Look up missing artwork and names online** | Asks Steam's servers when your computer doesn't have a cover or a name. |
| **Steam Web API key** | For [Launch Friends](#launch-friends). Kept in OpenDeck's plugin settings on your computer, and only sent to Steam. **How often Steam is asked** has the details. |
| **Store pages open in** | Steam or your web browser. |
| **Prices for** | The country whose prices are shown. If you don't choose one, Steam goes by your connection, and the line below says which currency that gives. |
| **SteamGridDB API key** | For [SteamGridDB art](#steamgriddb-art). Kept in OpenDeck's plugin settings on your computer, and only sent to steamgriddb.com. |
| **Include artwork tagged as Humor / NSFW** | Also shows that artwork when you browse SteamGridDB. |
| **Scan details** | Which Steam folder and account the plugin read, and what it found. |

## Which games are in the list

- **Installed**: everything Steam has installed, in all your Steam library folders. Tools such as Proton and redistributables are left out.
- **Not installed**: games you own that Steam's files on this computer mention. Steam doesn't mention all of them. Add a missing one with **Custom** and its AppID.
- **Non-Steam shortcuts**: the ones you added to Steam yourself.
- **Custom**: the AppIDs you typed in.

If several people use Steam on this computer, the plugin reads the account that signed in last. Press Rescan (↻) after you switch accounts.

The plugin reads your library once and keeps it until you press Rescan or restart OpenDeck. Launch Recent also notices a game you installed and played since then.

## Troubleshooting

- **"Steam wasn't found"**: enter your Steam folder in Settings.
- **A key has no picture**: Steam had no artwork for the game, or couldn't be reached. Open the key's panel to look again. Launch Recent, Launch Friends and pool keys also try again by themselves. If it stays empty, choose **SteamGridDB art…**.
- **Every key shows the same picture after you plug in or remove a device**: the plugin puts the right pictures back within about ten seconds. If one stays wrong, switch to another profile and back.
- **A Launch Recent key is slow to change after you start a game**: it usually takes a few seconds, but Steam sometimes saves play times later. Games started from one of this plugin's keys move to the top straight away.
- **Nothing happens when you press the key**: check that Steam starts by itself, then look in OpenDeck's log for this plugin. On Linux, the plugin tries `xdg-open`, `gio open`, `flatpak-spawn --host xdg-open` and then `steam`.
- **Launch options are ignored**: Steam decides whether to pass them on, and some games ignore them.
- **A game you own is missing from the list**: press Rescan (↻), or add it with **Custom** and its AppID.
- **SteamGridDB says the key was rejected**: copy it again from steamgriddb.com → **Preferences → API**, without spaces.
- **SteamGridDB has nothing for a title**: use the search box in the SteamGridDB panel to pick the right game. Non-Steam shortcuts are looked up by name, so they often need this.
- **Flatpak Steam isn't found**: the plugin looks in `~/.var/app/com.valvesoftware.Steam`. If OpenDeck itself runs in a sandbox, it may need permission to read that folder.

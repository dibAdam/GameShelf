# GameShelf

A full-screen, console-style game launcher for Windows, made to be used from the couch with a PlayStation 4 DualShock 4 controller (or a keyboard).

GameShelf finds your PC games, shows them on one smooth shelf with artwork, and launches them with the right controller setup. It works together with [DS4Windows](https://github.com/Ryochan7/DS4Windows): most games get the controller as an Xbox pad, and games that support PlayStation controllers natively can be switched to **PS4 mode** per game. GameShelf switches back by itself when you quit.

## Features

**Library**
- Finds Steam, Epic Games and Riot games, plus any folders you add (Library → Game folders)
- New installs show up by themselves; removed games disappear (games on a disconnected drive are kept)
- Cover art, background art, logos and game info (genres, developer, year) from the Steam store
- Search with an on-screen keyboard, or just start typing on the home screen
- Sort & filter: recently played, most played, biggest, not played yet, or by genre
- Hide games, rename them, or change their cover, background or game file

**Playing**
- Xbox mode / PS4 mode per game (via DS4Windows profiles)
- Games run on your dedicated graphics card (for example an RTX laptop GPU) instead of integrated graphics
- Windows switches to *Best performance* while you play (when plugged in) and goes back afterwards, with a reminder when you're on battery
- GameShelf closes its window while a game runs; a tiny watcher process (about 40 MB) waits for the game to end, then reverts everything and brings GameShelf back
- Play time and last played are tracked

**Controller**
- The DS4 light bar takes the colour of the selected game (picked from its cover and corrected for the LEDs)
- Controller battery level in the top bar, with a low-battery warning
- A short rumble when you select something
- Open GameShelf from anywhere with a controller button combination or a keyboard shortcut (Settings)

**Home screen**
- Trailer previews play behind the home screen when you rest on a game (from the Steam store, downloaded once and kept, up to 600 MB)
- Original, generated sound effects and ambient music, with a volume setting

**Storage and uninstalling**
- Storage page: free space per drive, games by size with when you last played them
- Uninstall a game completely: its files, saves and settings folders, shortcuts and registry entries. Steam, Riot and games with their own uninstaller are removed through those
- Saves are backed up to a zip before uninstalling and can be restored later (Storage → Save backups, or Options → Restore saves on the reinstalled game)
- Safety checks refuse to touch system folders, store library roots, other games, or anything outside the game's own folders

**Versions**
- Every installed version is kept. Switch back to an earlier one from **Settings → Version** or the Start-menu shortcut **GameShelf - Switch version**. Your library, play time and save backups stay, and Windows settings a newer version changed (graphics card choices, power mode) are put back first

## Requirements

- Windows 10 or 11
- .NET Framework 4.8 (included with Windows)
- [DS4Windows](https://github.com/Ryochan7/DS4Windows) for the DualShock 4 (optional; without it GameShelf works with any Xbox-compatible controller, keyboard and mouse)

No SDK, Visual Studio or downloads are needed to build: it uses the C# compiler that ships with Windows.

## Build and install

```powershell
.\build.ps1      # compiles to .\out\GameShelf.exe
.\install.ps1    # installs for the current user
```

`install.ps1` copies GameShelf to `%LOCALAPPDATA%\Programs\GameShelf`, keeps each version in `versions\<n>`, creates Desktop and Start-menu shortcuts, and restarts the background helper if it was running. It is safe to run again.

User data (library, artwork, trailers, save backups, logs) lives in `%LOCALAPPDATA%\GameShelf`.

## Controls

| Controller | Keyboard | Action |
|---|---|---|
| ✕ | Enter | Play / select |
| ○ | Esc / Backspace | Back |
| △ | Y | Switch Xbox / PS4 mode |
| □ | O | Game options |
| Options or Share | Esc on the home screen | Menu |
| D-pad / stick ↓ | ↓ | Game info |
| L1 / R1 | Page Up / Page Down | Jump 5 games |
| | F11 | Full screen / window |
| | F3, Ctrl+F or typing | Search |

## Privacy

With **Download artwork & game info** turned on (Settings), GameShelf sends game names and Steam app IDs to the Steam store to fetch artwork, game info and trailers. Turn it off to keep everything offline. Nothing else is sent anywhere.

## Project layout

| Path | What it is |
|---|---|
| `src/Program.cs` | Entry point and command-line modes (background helper, game watcher, tests) |
| `src/MainWindow*.cs` | The interface: shelf, game page, menus, settings, storage, search, trailers |
| `src/Scanner.cs` | Finding games (Steam, Epic, Riot, folders) |
| `src/Artwork.cs`, `src/Details.cs`, `src/Trailers.cs` | Steam store artwork, game info and trailer previews |
| `src/Ds4.cs`, `src/Controller.cs` | DS4Windows modes, light bar, battery and rumble |
| `src/PcBoost.cs` | Graphics card and power mode while playing, and undoing them |
| `src/Uninstaller.cs`, `src/SaveBackups.cs` | Uninstalling games and backing up saves |
| `src/Background.cs` | Background helper: tray icon and open-GameShelf shortcuts |
| `src/Sound.cs` | Generated sound effects and music |
| `build.ps1`, `install.ps1` | Build and install |
| `Switch-GameShelfVersion.ps1` | Switch between installed versions |
| `perf.ps1` | Smoothness and CPU/GPU measurement |

## Testing

```powershell
.\out\GameShelf.exe --uninstall-selftest report.txt workdir   # uninstall + save backup safety checks on fake games
.\perf.ps1 -Out perf.txt                                      # frame times, CPU and GPU while browsing and idle
.\perf.ps1 -Out idle.txt -Mode perf-idle                      # CPU and memory while idle
.\out\GameShelf.exe --accent-test colours.png                 # every cover next to its light bar colour
```

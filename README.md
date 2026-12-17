# GPlus

**Per-game colour profiles for Windows.** Set up the picture you want for each game, then let GPlus switch it in when that game is focused. When you switch away, your desktop profile comes back.

> **Version 1.0.** The first official release of GPlus.

<p align="center">
  <img src="assets/logo.png" alt="GPlus logo" width="72">
</p>

<p align="center"><strong>Shape the picture on your display, game by game.</strong></p>

[Profile controls](#profiles-that-follow-your-games) · [See it in action](#see-it-in-action) · [How it works](#how-it-works) · [Build](#run-it-or-build-it)

---

## Profiles that follow your games

GPlus lets you tune gamma, brightness, contrast, vibrance, hue, sharpening, and colour filters separately for each game. Drag a slider or click its value to type an exact number. Add a game by entering its executable name, browsing to it, or selecting a running app. **Auto-switch** applies its profile when the app is focused; **Live preview** lets you try the selected profile from GPlus.

Quick Looks are handy starting points, and every setting can be fine-tuned. Profiles save automatically. Pick a violet, blue, mint, rose, or amber theme in Settings; the whole interface takes on that colour. A short logo reveal welcomes you on launch; it stays out of the way when GPlus starts minimized to the tray.

Click **Find** in the sidebar to scan installed games from Steam and Epic Games. Add profiles one at a time or all at once; GPlus reads each launcher's local game records and attaches available cover art automatically.

## See it in action

### Profile editor

Set up a game, preview changes, and tune the picture with Quick Looks and individual controls.

![GPlus profile editor showing an Escape from Tarkov profile, Quick Looks, and picture controls](assets/screenshots/profile.png)

### Before and after

The Visualize tab renders the profile into a comparison you can record. Choose the built-in test scene, Tarkov art, or one of your own screenshots; drag the divider or switch to side-by-side. Sharpen is shown here too, so you can see it before launching the game. Gamma and NVIDIA vibrance changes aren't captured by typical screen recorders, so the comparison is rendered inside the app. While Visualize is open, the real display stays neutral.

![Before and after comparison in the Visualize tab](assets/screenshots/visualize.png)

### Settings and monitor choices

Choose which monitors receive gamma, brightness, and NVIDIA vibrance. Hue, colour filters, and vibrance on other graphics cards use a Windows-wide filter and therefore apply to every display. Settings also include tray behavior, launch at sign-in, and performance information.

![GPlus settings showing monitor selection, startup and tray options, and performance details](assets/screenshots/settings.png)

### Quiet in the background

When hidden or minimized, GPlus uses Windows 11 Efficiency mode. On systems with enough CPU threads, it also keeps itself off core 0.

![Windows Task Manager showing GPlus at 0 percent CPU](assets/screenshots/efficiency.png)

## Why this is not a cheat

GPlus changes **how Windows displays the image**. It does not alter the game or its rules. The app identifies the foreground program so it can choose the right profile, then adjusts Windows display gamma, NVIDIA Digital Vibrance (when available), or a Windows colour filter.

It does not inject code into a game, read or write game memory, change game files, automate gameplay or input, reveal hidden game information, or communicate with game servers. The game itself keeps running normally; only the colours on the display change.

## What the controls do

| Control | Effect |
|---|---|
| **Gamma** | Changes the display's tonal curve. `1.00` is neutral; higher settings lift darker tones. |
| **Brightness** | Adjusts brightness through the display gamma ramp. `0` is neutral. |
| **Contrast** | Deepens shadows and brightens highlights (or flattens the picture) through the display gamma ramp. Pure black and white are kept. `0` is neutral. |
| **Vibrance** | Changes colour intensity. On NVIDIA, `50` preserves the current driver setting and higher values raise it. Other graphics cards use the Windows colour filter. |
| **Hue Color** | Rotates the screen's colour palette from `−180°` to `+180°`. `0°` is neutral; the Windows colour matrix applies it across displays. |
| **Sharpen** | NVIDIA driver image sharpening, set per game in the driver profile for that game's .exe. It runs inside the game, so it costs GPlus nothing, and applies the next time the game starts. Needs an NVIDIA card; if the driver refuses the change, run GPlus as administrator once. |
| **Colour filter** | Choose Protan (red-weak), Deutan (green-weak), Tritan (blue-weak), or Mono. **Correct** shifts colour differences to help distinguish them; **Simulate** previews how that vision type sees colour. Severity and strength tune the effect. |

## How it works

GPlus has a small interface and a separate colour-engine thread. Windows wakes the engine when the focused app changes or a setting is edited. The engine checks the app's executable name, picks the matching profile, and applies only changed display settings. It sleeps between updates and periodically reasserts gamma in case a game resets it.

Gamma, brightness, and contrast use the Windows display gamma ramp. NVIDIA vibrance goes through the NVIDIA driver API. Hue and colour filters use a Windows screen-wide colour matrix. Sharpen is written to the NVIDIA driver profile for each game (the same place as NVIDIA Control Panel's Program Settings); setting it to 0 or removing the game clears it again. When GPlus exits, it restores the display's original colour settings.

## Run it or build it

Download the ready-to-run Windows build from [Releases](https://github.com/antoniovcs/GPlus/releases):

1. Download `GPlus.exe` from the latest release.
2. Run `GPlus.exe`.
3. Add a game from the left sidebar and set its executable, such as `EscapeFromTarkov.exe`.
4. Choose a Quick Look or adjust the controls. Keep Auto-switch on to activate profiles as you change apps.

To build the app yourself, install Rust with `rustup` and double-click `build.bat`. The script builds a release executable and copies it to `GPlus.exe`. Visual Studio Build Tools may be needed if Rust requests them. Without the Windows SDK, the build still works but may omit the embedded icon.

## Tray, monitors, and compatibility

- The close button hides the app in the tray by default, so profiles continue switching. Click the tray icon to reopen it; choose **Exit** in the tray menu to quit and restore the original colours.
- **Settings → Monitors** controls which displays receive gamma, brightness, and NVIDIA vibrance.
- Colour filters and non-NVIDIA vibrance are applied by Windows across all displays.
- Gamma and brightness are unavailable while Windows HDR is enabled. Exclusive fullscreen games may bypass Windows colour filters.
- If Windows limits the gamma range, `Unlock-Wider-Gamma-Range.reg` can widen it. Applying the registry file requires administrator approval and a restart.
- Turn off Windows' own **Accessibility → Colour filters** if you do not want them to stack.

## Project files

| Path | What it is |
|---|---|
| `src/` | Rust application, colour engine, Windows integration, and image preview |
| `assets/` | App icon, logo, Tarkov artwork, and README screenshots |
| `vendor/` | Patched `eframe` source; see `vendor/PATCHES.md` for details |
| `build.bat` | Release build script |
| `Unlock-Wider-Gamma-Range.reg` | Optional Windows gamma-range setting |

Settings are saved as `%AppData%\GameColorProfiles\profiles.json` (with migration support for earlier `profiles.xml` settings).

---

*Made for a better-looking game and a more comfortable picture.*

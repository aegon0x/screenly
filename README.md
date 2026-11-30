<p align="center">
  <img src="docs/logo.png" width="112" alt="Screenly logo">
</p>

<h1 align="center">Screenly</h1>

<p align="center">
  <b>Take screenshots from any video and post them anywhere.</b><br>
  A fast, dark-themed Windows desktop app that grabs evenly spaced frames from a video,<br>
  uploads them to one of 22 image hosts and hands you ready-to-paste forum BBCode.
</p>

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-egui-8b5cf6?logo=rust&logoColor=white">
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows-6d28d9">
  <img alt="Hosts" src="https://img.shields.io/badge/image%20hosts-22-a78bfa">
  <img alt="Version" src="https://img.shields.io/badge/version-0.6.0-4c1d95">
</p>

---

<p align="center">
  <img src="docs/screenshots.png" width="860" alt="Screenshots page: video info, capture options and captured frames">
</p>

## Download

Grab **`Screenly-v0.6.0-windows-x64.exe`** from the
[latest release](https://github.com/aegon0x/screenly/releases/latest) – a single portable exe,
no installer, no extra DLLs. For screenshots also install FFmpeg: `winget install Gyan.FFmpeg`.

## Why Screenly?

Posting a release usually means: open the video in a player, hunt for good frames, save them,
open an image host, upload one by one, then glue the BBCode together. Screenly does all of it
in one window:

1. **Drop a video** – any format, from MKV/MP4/M2TS to raw `.264` / `.hevc` streams.
2. **Take screenshots** – evenly spaced across the runtime, HDR tone-mapped, blank frames retaken.
3. **Upload** – to the host you picked, several files in parallel.
4. **Paste** – the BBCode is already on your clipboard.

## Features

### 🎞 Screenshots from video
- Frames spread evenly from **5 % to 90 %** of the runtime (skips intros and credits).
- **HDR10 / HLG → SDR tone-mapping** with correct BT.2020 → BT.709 colours.
- **Black / blank frames are retaken** automatically (+5 s, +10 s, −10 s, +100 s, −100 s),
  and so are frames bigger than the selected host's size limit.
- **Anamorphic** sources are scaled to the right shape; optional **frame-number overlay**.
- Works with **any video ffmpeg can read** – including raw elementary streams
  (`.264`, `.h264`, `.265`, `.hevc`, `.vc1`…) that have no index or duration.
- Files are named after the video and the frame time:
  `Movie.Name.2026.1080p.WEB-DL.mkv,02_06_34.png`
- Thumbnail gallery – pick the frames you like and send them to Upload in one click.

### ⬆ Upload & BBCode
- **22 image hosts** with the right sign-in method for each (see below).
- **Thumbnail choice per host** – the host's own thumbnail / small / medium preview,
  the full image, or a **custom size** that Screenly resizes and uploads for you.
- BBCode styles: *thumbnail → full image*, *thumbnail → viewer page* or *full image only*.
- **Wide thumbnails (> 350 px) automatically go one per line.**
- Parallel uploads, per-file progress, *Copy link* per image, retry for failed files.
- Long file names scroll instead of overlapping the controls.

<p align="center">
  <img src="docs/upload.png" width="860" alt="Upload page with host picker and file list">
</p>

### ⚙ Settings
- Searchable host list with a live **Ready / Setup** badge for every host.
- **Login, API-key or anonymous** methods – only the ones a host really supports are enabled.
- **Test connection** button for every host.
- ffmpeg / ffprobe auto-detected (or set your own paths), output folder, PNG compression,
  tone-map algorithm and parallel captures.

<p align="center">
  <img src="docs/settings.png" width="860" alt="Settings page with host list and authentication methods">
</p>

## Supported image hosts

| Sign-in | Hosts |
|---|---|
| **No account needed** | Pixhost · Catbox (optional userhash) · Imgbox (anonymous mode) |
| **Account login** | Imgbox · HDBits img (username + passkey) |
| **API key** | Lostimg · ImgBB · PTPimg · PTScreens · OnlyImage · Lensdump · Dalexni · UTPPM · PassTheImage · Reelflix · THR img · LuminaPix · Seedpool CDN · Samaritano · MidnightScene · BiOMA |
| **Your own server** | Zipline · any ShareX-style endpoint |

Plus a combined **Pixhost + Lostimg** mode: thumbnail on Pixhost, full-size original on Lostimg.

## Getting started

### Requirements
- Windows 10 / 11
- [FFmpeg](https://www.gyan.dev/ffmpeg/builds/) for screenshots – `winget install Gyan.FFmpeg`
  (Screenly finds it automatically, also when it isn't on `PATH`).

### Build from source
Screenly is written in Rust with [egui](https://github.com/emilk/egui).

```powershell
# Rust (GNU toolchain) + MinGW binutils, once:
winget install Rustlang.Rustup
rustup default stable-x86_64-pc-windows-gnu
winget install BrechtSanders.WinLibs.POSIX.UCRT

# Build (the script puts MinGW's dlltool/windres on PATH for you)
.\build.ps1          # release build → target\release\screenly.exe
.\build.ps1 run      # build and launch
```

The MSVC toolchain works too: `cargo build --release`.

### Command line
```text
screenly.exe movie.mkv              open the video on the Screenshots page
screenly.exe --capture movie.mkv    …and start taking screenshots right away
screenly.exe a.png b.jpg            add images to the upload list
screenly.exe --settings             open Settings
```
Handy for Explorer's *Open with* / *Send to* menus.

## Where things are stored

| What | Where |
|---|---|
| Settings, logins, API keys | `%APPDATA%\Screenly\config\settings.json` (plain JSON, only on your PC) |
| Screenshots | `%TEMP%\Screenly\<video name>\` – temporary, cleaned up automatically (below) – or a folder you choose in Settings (kept) |

**Temporary screenshots never pile up.** ffmpeg needs a real file to write each frame to,
so captures land in `%TEMP%\Screenly` and are deleted:

- right after they upload successfully,
- when you remove them from the list, *Clear all*, or open another video,
- when you retake screenshots (frames you didn't send to Upload),
- when you close the app – including captures that were still running,
- and at the next start if the app ever crashed.

Failed uploads keep their file until one of the above, so *Retry failed* still works.
Screenshots saved to your own output folder are never deleted.

Set the `SCREENLY_SETTINGS` environment variable to use a different settings file
(portable setup or separate profiles).

## Tests

```powershell
cargo test --release                    # unit tests
cargo test --release -- --ignored      # + real ffmpeg captures and a live Imgbox check
```

## Project layout

```text
src/
  main.rs      window setup and icon
  app.rs       UI: Upload, Screenshots and Settings pages
  hosts.rs     image host clients and BBCode
  screens.rs   ffprobe/ffmpeg screenshot engine
  config.rs    hosts, auth methods and saved settings
  theme.rs     dark theme and widgets
assets/logo.svg   app logo (rendered to the .exe icon at build time)
```

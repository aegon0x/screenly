<p align="center">
  <img src="docs/logo.png" width="112" alt="Screenly logo">
</p>

<h1 align="center">Screenly</h1>

<p align="center">
  <b>Take screenshots from any video and post them anywhere.</b><br>
  A fast, dark-themed Windows desktop app: drop in images or a video, get evenly spaced<br>
  screenshots, upload to one of 22 image hosts and paste ready-made forum BBCode.
</p>

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-egui-8b5cf6?logo=rust&logoColor=white">
  <img alt="Platform" src="https://img.shields.io/badge/platform-Windows-6d28d9">
  <img alt="Hosts" src="https://img.shields.io/badge/image%20hosts-22-a78bfa">
  <img alt="Version" src="https://img.shields.io/badge/version-1.0.1-4c1d95">
</p>

---

<p align="center">
  <img src="docs/screenshots.png" width="860" alt="Screenly upload page with a video turned into screenshots">
</p>

## Download

Grab **`Screenly-v1.0.1-windows-x64.exe`** from the
[latest release](https://github.com/aegon0x/screenly/releases/latest) – a single portable exe,
no installer, no extra DLLs. For screenshots also install FFmpeg: `winget install Gyan.FFmpeg`.

## How it works

Everything happens on one page:

1. **Add files** – images from your PC, **or a video**. Drag & drop or *Add images or video…*.
2. **A video becomes screenshots automatically** – evenly spaced, HDR tone-mapped, blank frames
   retaken – and the frames land straight in the upload list. Click a frame to leave it out.
3. **Upload** to the host you picked, several files in parallel. *Cancel* any time.
4. **Paste** – the BBCode is already on your clipboard. Want the same files on another host?
   Pick it and press **Upload again** – no need to add anything twice.

## Features

### 🎞 Screenshots from video
- Frames spread evenly from **5 % to 90 %** of the runtime (skips intros and credits).
- **HDR10 / HLG → SDR tone-mapping** with correct BT.2020 → BT.709 colours.
- **Black / blank frames are retaken** automatically (+5 s, +10 s, −10 s, +100 s, −100 s),
  and so are frames bigger than the selected host's size limit.
- **Anamorphic** sources are scaled to the right shape; optional **frame-number overlay**.
- Works with **any video ffmpeg can read** – MKV, MP4, M2TS, AVI… and raw elementary
  streams (`.264`, `.265`, `.hevc`, `.vc1`…) that have no index or duration.
- Files are named after the video and the frame time:
  `Movie.Name.2026.1080p.WEB-DL.mkv,02_06_34.png`
- *Retake* for a fresh set; click thumbnails to include or exclude frames.

### ⬆ Upload & BBCode
- **22 image hosts** with the right sign-in method for each (see below).
- **Thumbnail choice per host** – the host's own thumbnail / small / medium preview,
  the full image, or a **custom size** that Screenly resizes and uploads for you.
- BBCode styles: *thumbnail → full image*, *thumbnail → viewer page* or *full image only*.
- **Wide thumbnails (> 350 px) automatically go one per line.**
- Parallel uploads, per-file progress, *Copy link* per image, *Retry failed*, **Cancel**,
  and **Upload again** to another host without re-adding files.
- Long file names scroll instead of overlapping the controls.

### ⚙ Settings
- Searchable host list with a live **Ready / Setup** badge for every host.
- **Login, API-key or anonymous** methods – only the ones a host really supports are enabled.
- **Test connection** button for every host.
- Lostimg: optional **auto-delete** (1 hour … 1 year) and automatic retry on rate limits.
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

## Build from source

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
screenly.exe movie.mkv         open the video and take screenshots
screenly.exe a.png b.jpg       add images to the upload list
screenly.exe --settings        open Settings
```
Handy for Explorer's *Open with* / *Send to* menus.

## Where things are stored

| What | Where |
|---|---|
| Settings, logins, API keys | `%APPDATA%\Screenly\config\settings.json` (plain JSON, only on your PC) |
| Screenshots | `%TEMP%\Screenly\<video name>\` – temporary (below) – or a folder you choose in Settings (kept) |

**Temporary screenshots never pile up.** ffmpeg needs a real file to write each frame to, so
captures land in `%TEMP%\Screenly`. They stay while they're in your list – so you can upload
them to another host – and are deleted when you *Clear all*, remove the video, open another
video, retake, or close the app (including captures still running). Leftovers from a crash are
removed at the next start. Screenshots saved to your own output folder are never deleted.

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
  app.rs       UI: Upload page (images + video screenshots) and Settings
  hosts.rs     image host clients and BBCode
  screens.rs   ffprobe/ffmpeg screenshot engine
  config.rs    hosts, auth methods and saved settings
  theme.rs     dark theme and widgets
assets/logo.svg   app logo (rendered to the .exe icon at build time)
```

## Credits

Screenly's screenshot method and several image-host integrations are based on how these
projects do it:

- [**Upload-Assistant**](https://github.com/Audionut/Upload-Assistant) by Audionut & wastaken7
  ([UAPL v1.0](https://github.com/Audionut/Upload-Assistant/blob/master/LICENSE)) – screenshot
  timing (5 %–90 % of the runtime), HDR tone-mapping, retaking blank or oversized frames, and the
  upload APIs of the tracker image hosts (PTPimg, HDBits img, Seedpool, …).
- [**upbrr**](https://github.com/autobrr/upbrr) by autobrr (GPL-2.0) – the Imgbox upload flow.

Screenly is an independent program written from scratch in Rust. It contains no source code,
keys or branding from those projects. It is **not** a fork or an official version of either, and
it is **not affiliated with or endorsed by** Audionut, wastaken7 or autobrr.

Uploading to a tracker's image host (HDBits, PTP, Seedpool, …) needs your own account on that
tracker and its API key or passkey. Follow each site's rules.

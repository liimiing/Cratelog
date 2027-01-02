# Cratelog

**English** · [简体中文](README.zh-CN.md) · [Download for Windows and macOS](https://github.com/liimiing/Cratelog/releases/latest)

Cratelog is a Rust and GPUI desktop player for people who organize music by album folder. Open a collection, listen to a record, and keep the artwork, track selections, ratings and notes alongside the music. Local playback works without an account or server.

![Cratelog in turntable view with album artwork and a live stereo spectrum](docs/Cratelog1.png)

![Cratelog showing an album folder, stereo spectrum, artwork and track list](docs/Cratelog.png)

**[New in 1.0.1](https://github.com/liimiing/Cratelog/releases/tag/v1.0.1)** — Save ratings and comments on external drives that do not support hard links. Cratelog now keeps local recovery copies while writing and checks the saved file before removing them. When editing tags in a batch, allow extra temporary space on your computer for the audio files.

## Install

| Platform | What to download | How to start |
| --- | --- | --- |
| Windows x64 | **Cratelog-1.0.1-win64.zip** | Extract the whole folder to a writable location. Add the two media tools described below and launch `Cratelog.exe`. |
| Windows x64 update | **Cratelog-1.0.1-win64.exe** | Quit Cratelog and replace `Cratelog.exe` in an existing Rust installation. Keep `assets`, `runtime` and `state`. |
| Apple silicon | **Cratelog-1.0.1-arm64.dmg** | Drag Cratelog into Applications. Install mpv and FFmpeg with the included media setup command or `brew install mpv ffmpeg`. |
| Intel Mac | [Build from source](#build-from-source) | Build on an Intel Mac with its native toolchain. |

On Windows, place the x64 builds of [mpv](https://mpv.io/installation/) and [FFmpeg](https://ffmpeg.org/download.html) in `runtime` next to the application. The player looks for `runtime/mpv.exe` and `runtime/ffmpeg.exe`. Keep any DLLs required by your builds. The ZIP includes the interface assets. The EXE alone is intended for updates.

The macOS build uses an ad hoc signature and has no Apple notarization. macOS may block it. You can also build it locally from this repository.

## Listen and organize

1. Choose **Music folder**, then select an album in the folder tree. Double-click a track to play it. Switch between filenames and tag titles from the track header.
2. Click the turntable button to switch views. Use the stereo spectrum to follow the music or seek within a track. Double-click the cover to browse, pan and zoom the artwork.
3. Select tracks with Ctrl or Command, or Shift for a range. Press **Alt+3** on Windows or **Option+3** on Mac to edit tags. Batch edits preserve individual track numbers and titles.
4. Give an album a half-star rating, write a comment, or mark tracks as highlights and selections. Use **Discogs organizer** to search one album or a selection of folders.

**Before editing a collection**, back up your files. Tag edits write to audio files. Discogs downloads replace matching `cover.jpg` and `image_XX.jpg` files after validation. Album details and personal marks are stored in `album_info.json` and `.cratelog.json`.

## Optional services

- **Discogs** uses your personal token for release searches and artwork. **Last.fm** can record listening history after authorization.
- **AI album notes** use your configured OpenAI-compatible, Responses, Anthropic or Gemini endpoint. The album query goes to your provider. The Markdown reader opens the resulting `AI-Info.md` locally. Search availability and cost depend on your provider and model.
- **Self-hosted catalog** syncs metadata, track flags, comments, artwork and documents. Review conflicts before merging. See [the PHP setup guide](docs/WEB.md).
- **Language** is under Settings → General. Choose English or another of the 12 interface languages. Existing preferences are kept in `state/` on Windows and `~/Library/Application Support/Cratelog GPUI/` on macOS. Keep those directories private.

## Build from source

Use stable Rust with the 2024 edition and the checked-in Cargo lockfile. The first build downloads dependencies.

**Windows** — Open a Developer PowerShell with Visual Studio C++ Build Tools, Windows SDK and Rust MSVC. Put the media tools in `runtime/` first.

```powershell
.\build.ps1
cargo test --locked
.\portable.ps1
```

The build script produces a development executable. The portable script copies the program, assets and media tools to `portable/`. Reusing a portable directory preserves any personal settings already there.

**macOS** — Install Xcode Command Line Tools, Rust, mpv and FFmpeg. From the repository root, run `bash build.sh` for a DMG or `bash build.sh --install` for local installation. The Finder equivalents are `Build-DMG.command` and `Build-Mac.command`. If a file transfer lost execute permissions, run the Bash command first. [Mac build notes](macOS/README.md)

## License

Copyright 2026 HITLIKE. Cratelog is licensed under [GPL-3.0-only](LICENSE). See [third-party notices](THIRD_PARTY_NOTICES.md). Music, album artwork and third-party metadata retain their respective rights. Cratelog is independent of Discogs and Last.fm.

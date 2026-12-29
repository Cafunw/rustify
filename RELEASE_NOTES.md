# Rustify 0.3.0

The first release of this fork: everything of Rustify 0.2.2 by [Davidonchik](https://github.com/Davidonchik/rustify), with 76 new features on top.

## What’s new

- **Lists that work for you:** Smart playlists that keep themselves up to date, stars, tags and notes for songs, earlier versions of a playlist, and playlists saved to files and back.
- **Sound in your hands:** Exclusive mode, headphone correction, crossfeed, quieter vocals, a playback speed that keeps the key, and a light that shows the way of the signal.
- **More of the music around you:** Jam (beta), a map of every song, a path between two songs, concerts, listening stats with your Spotify history, and a visualizer with five scenes.

## Playback and queue

- Shuffle repeats less, and **Smart Shuffle** mixes in songs that fit. A guest DJ adds similar songs to a list.
- A song can keep a start and an end of its own, be made longer or shorter, and come in on the beat.
- The queue has parts, says how long it goes on, takes songs after the album that plays, becomes a playlist, and goes back to what was there before.
- Playlists remember where you were. Silence and kinds of songs you choose are skipped.
- The music stops when the headphones leave, makes room for other programs, and can move into the next room.
- **Normalize volume** has three levels, and the signal path tells what happens to the sound.
- Speakers and televisions with DLNA/UPnP, and simple AirPlay speakers.

## Playlists and library

- Songs are dragged, copied, cut and pasted between playlists, and thrown out of a playlist by dragging them out of the window.
- More columns and orders, among them your own plays. Songs can be sorted so that tempo and key fit.
- Songs that are there twice or cannot be played any more are found and removed.
- The menu of a song says in which playlists it is. Suggestions stand below your own playlists.
- Friends can be invited to a playlist, and a blend is made of several tastes.

## Lyrics, windows and looks

- Translations below the lines, lyrics over other windows, and chosen lines that repeat.
- The player in a window of its own, a card with the next song, and progress in the taskbar.
- The waveform of the song as the progress bar, with marks at the places you return to.
- Every motion and color follows the look: Liquid Glass, Spotify and Apple Music.

## Your data and other programs

- Last.fm and ListenBrainz, monthly and yearly recaps, goals, and what you heard a year ago.
- A command line, and a local API with an MCP server that are off until you turn them on.
- All settings move to another computer in one file.

## Fixes

- A chosen playback speed was lost when a song returned to its usual speed.
- Colors and the background of a backup only came back after a restart.
- Adding a song to the queue with the keyboard could pick its album in the Apple Music look.
- The search field had no room left in small windows with an open panel.

## Good to know

- The Windows files of this fork are not signed, so Windows may ask before it starts them.
- Jam, friend activity, Last.fm, ListenBrainz and saving an album before its release were tested with a simulated service only.
- HomePod, Apple TV and other speakers with AirPlay 2 are not supported.
- Rustify checks this repository for updates.

## Downloads

| Platform | Files |
| --- | --- |
| Windows x64 | `Rustify-0.3.0-windows-x86_64-Setup.exe` (installer) or `Rustify-0.3.0-windows-x86_64.exe` (portable) |
| macOS 12+ (Apple Silicon and Intel) | `Rustify-0.3.0-macos-universal.dmg` or `.zip` |
| Linux x86_64 (glibc 2.39+) | `.deb`, `.rpm`, Arch `.pkg.tar.zst`, AppImage, `.tar.gz`, or the standalone binary |
| NixOS / Nix | `nix run github:Cafunw/rustify` or `nix profile install github:Cafunw/rustify` |

The macOS app is ad-hoc signed. See the [macOS guide](https://github.com/Cafunw/rustify/blob/v0.3.0/MACOS.md#running-on-a-mac) for first-launch instructions.

[Full changelog](https://github.com/Cafunw/rustify/compare/v0.2.2...v0.3.0) · [License and third-party resources](https://github.com/Cafunw/rustify/tree/v0.3.0#license-and-third-party-resources)

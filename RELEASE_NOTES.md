# Rustify 0.3.1

Brings everything new in Rustify 0.2.3 by [Davidonchik](https://github.com/Davidonchik/rustify) to this fork, next to the features of 0.3.0.

## What’s new

- **Canvas in every theme:** The Now Playing view shows the Canvas video of a song in Liquid Glass, Spotify and Apple Music, with the title and artists over it.
- **Mix and tempo:** Playlists with Mix enabled on Spotify bring their transitions along, and your own changes stay on this computer. The tempo of all songs can be a percentage or a target in BPM.
- **Queue and window:** Songs can be removed from the queue, and Rustify opens with the size and place its window had.

## Interface and themes

- Liked songs have a check mark and other songs a plus, in the symbols of each theme.
- The button of Mix has a name.
- Liquid Glass stays dark over bright covers.
- Scroll bars stay clear of covers and rows, and lists do not bounce at their ends when the wheel turns on.
- The pointer no longer reaches what lies below an open panel.

## Playback and Connect

- Songs that stall while loading are skipped, and so are songs in the queue that cannot be played.
- The sleep timer also stops a song that is still loading.
- The place in a song is kept when nothing comes after it.
- Plays are no longer lost when a song is paused, moved or cut off.
- Failed lookups of Connect are tried again, and empty or wrong answers are rejected.
- Speed and key say why they cannot be changed while another device plays.
- 5.1 sound keeps its center and surround channels in stereo.
- Rustify no longer crashes at the start on some AMD graphics cards, and opens again after the graphics driver crashed.

## Library, downloads and lyrics

- Liked Songs follow changes made on other devices.
- Sorting by the date added respects time zones.
- Search goes on loading songs after a page that only has videos.
- Saved files keep long and non-Latin names, and never replace another file.
- Removing downloads no longer holds up the window, and a failed replacement keeps the earlier copy.
- Local files show their own covers.
- OpenLyrics files and the timing of single words are read more reliably.
- Damaged settings are kept when their backup fails.
- Backups leave out the size and place of the window.

## Good to know

- The Windows files of this fork are not signed, so Windows may ask before it starts them.
- There are no macOS files in this release.
- Later changes of the original project are under a license that does not allow their use in a fork, so they are not part of this release.

## Downloads

| Platform | Files |
| --- | --- |
| Windows x64 | `Rustify-0.3.1-windows-x86_64-Setup.exe` (installer) or `Rustify-0.3.1-windows-x86_64.exe` (portable) |
| Linux x86_64 (glibc 2.39+) | `.deb`, `.rpm`, Arch `.pkg.tar.zst`, AppImage, Flatpak, Snap, `.tar.gz`, or the standalone binary |
| NixOS / Nix | `nix run github:Cafunw/rustify` or `nix profile install github:Cafunw/rustify` |

[Full changelog](https://github.com/Cafunw/rustify/compare/v0.3.0...v0.3.1) · [License and third-party resources](https://github.com/Cafunw/rustify/tree/v0.3.1#license-and-third-party-resources)

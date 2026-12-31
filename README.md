# GCP Player
## Setup
- Windows: install Rust and ffmpeg, `cargo build --release`, copy `libmpv-2.dll` next to `target\release\gcpplayer.exe`.
- macOS: `brew install rust mpv ffmpeg`, then `cargo run --release`.

## Cloud drives (Google Drive, rclone)
Right-click the drive or folder in the tree and tick **Cloud drive**. No thumbnails are read from it and playback buffers further ahead.
For rclone, mount with `--vfs-cache-mode full`. A mounted file has one quality; it cannot be lowered by the player.

## Keys
Ctrl+K search · Space pause · arrows seek/volume · F full screen · Esc back · M mute · N/P next/previous

## Video drawing and installer
Video is drawn on the GPU. If it stays black or flickers, untick **Tools > GPU video** and restart, or create an empty file `%APPDATA%\rustplayer\cpu-video`.
Installer: build, put `libmpv-2.dll` in `target\release`, then open `installer\gcpplayer.iss` in Inno Setup and press Compile. ffmpeg is installed separately.

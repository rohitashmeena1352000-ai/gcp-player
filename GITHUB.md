# Publishing GCP Player
1. Create an empty repository on github.com named `gcp-player`.
2. In this folder: `git init`, `git add .`, `git commit -m "GCP Player"`, `git branch -M main`,
   `git remote add origin https://github.com/rohitashmeena1352000-ai/gcp-player.git`, `git push -u origin main`.
3. Open the Actions tab: it builds for Windows, macOS and Linux. Download the programs from the run page.
4. Before sharing releases: add a LICENSE, a screenshot, and notes that users need ffmpeg and libmpv.

## Windows installer
Open `installer\gcpplayer.iss` in Inno Setup and press Compile. libmpv is GPL/LGPL software: check its licence terms before you share the installer.

## One-click installers
Each push builds them. Open **Actions**, pick the newest run and download from **Artifacts**:
- `GCPPlayer-Windows`: unzip, run `GCPPlayer-Setup.exe` (includes libmpv and ffmpeg).
- `GCPPlayer-macOS`: unzip, open the `.dmg`, drag the app to Applications. Run `brew install mpv ffmpeg` once.

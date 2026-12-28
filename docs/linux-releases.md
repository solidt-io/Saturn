# Linux desktop releases

Download the x86-64 AppImage from [Saturn releases](https://github.com/solidt-io/Saturn/releases). Check the file against the release's `SHA256SUMS`. Keep it in a writable directory and use a fixed filename such as `Saturn.AppImage` so updates can replace it in place. Mark it executable with `chmod +x Saturn.AppImage`.

On Arch Linux install `fuse2` for the AppImage runtime. A minimal system also needs a desktop session, GTK 3, NSS, ALSA, fonts and Git. On NixOS enable AppImage support or use `appimage-run ./Saturn.AppImage`. Use a modern x86-64 distribution with glibc. The packaged daemon is built on Ubuntu 24.04.

## Standalone

Run the AppImage. The desktop starts a private local daemon and stops it when the last window closes. Under **Updates → Desktop app**, select Stable or Nightly. Updates require confirmation. Nightly builds can break. Returning to Stable waits for a newer version.

## Keep a Linux service installation

Use this option to keep projects, remote environments, shells and the command-line tools in a pre-existing systemd installation. The service and desktop have separate update controls. The service follows Git tags and the desktop downloads AppImages from GitHub Releases.

1. Update the service installation to a version with the new launcher (`saturn update stable` for v0.1.0 or later). This restarts the service, so save active work first.
2. Install the verified AppImage under the service data directory.

   ```sh
   install -Dm755 Saturn.AppImage "${XDG_DATA_HOME:-$HOME/.local/share}/saturn/desktop/Saturn.AppImage"
   ```

3. Open Saturn from the app menu or run `saturn-desktop`. The launcher starts the user service if needed and connects on loopback. The first launch imports missing Saturn preferences from the native WebKit profile. The native profile stays intact. IndexedDB attachments and unsaved session storage stay with the native client.
4. To open the native Linux client for browser, capture or voice features, run `SATURN_NATIVE=1 saturn-desktop`. Move the AppImage out of the directory above to make that client the default again.

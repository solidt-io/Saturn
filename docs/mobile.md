# Phone app

The Expo companion app, pairing, Android releases, notifications, and iPhone setup. Talking to the orchestrator and voice dictation are in [workspace.md](workspace.md).

### On the phone

`packages/mobile` is a phone app, built with Expo and React Native, for the chats on your machines. It lists the sessions with what each is doing, follows a chat live, answers approvals, sends messages (a message waits while the agent works, as on the desktop), stops the agent and starts a new chat in a project. Terminal sessions show in the list but open on the desktop, since the phone has no terminal; a Claude or Codex CLI can be opened as a chat from there.

The phone connects directly to saturnd. Bind the daemon to the server's Tailscale IP and restrict access to port 7317 to your devices in the tailnet's access rules. The phone uses a plain WebSocket inside the encrypted tailnet connection.

```toml
[daemon]
host = "100.x.y.z"
```

Then open **Settings › Phone** in the desktop app, or run `saturn pair` on that machine. Both show a QR code that the app scans, and the same `saturn://pair` link to open on the phone. Both contain the daemon token, so keep them private. Use `--url ws://100.x.y.z:7317` to override the address from config.toml. The app saves the token in the phone's secure storage. Use **Machines** to list or forget paired machines.

```sh
nix develop .#mobile             # the Android SDK, NDK and JDK the build needs
cd packages/mobile
bunx expo prebuild --platform android
cd android && ./gradlew assembleDebug    # app/build/outputs/apk/debug/app-debug.apk
bun run start                    # Metro for the development build, from packages/mobile
```

For a standalone Android test build with bundled JavaScript, run `NODE_ENV=production ./gradlew assembleRelease -PreactNativeArchitectures=arm64-v8a` inside the generated Android directory. The generated Expo configuration uses the debug signing key. Keep this build for local testing.

Outside Nix, `bun run android` in `packages/mobile` builds and installs it with your own Android SDK. iOS needs a Mac: `bun run ios`.

#### Android releases on GitHub

Install the ARM64 APK from the [Android releases](https://github.com/solidt-io/Saturn/releases?q=android-). Under **Machines → Android updates**, choose **Use GitHub Releases**. Stable is the default. **Try Nightly** also includes prereleases, which may break. Switching back waits for a stable version with a higher build number. The app checks hourly while open and can resume interrupted downloads. It checks the SHA-256 digest, package name, version and Android signing certificate before offering installation. Earlier builds need a one-time manual upgrade using the same signing key. Keep using a paired server for apps signed with another key.

For maintainers, the **Android release** workflow checks for new commits daily at 03:40 UTC. Run it manually on main with the stable channel for a public stable release. Forks can configure an environment named `android-release` restricted to main. Store a base64-encoded PKCS12 keystore with alias `saturn` in `ANDROID_KEYSTORE_BASE64` and its password in `ANDROID_KEYSTORE_PASSWORD`. The signing runner receives the built APK and has no project checkout. The build embeds the public repository name from GitHub Actions.

#### Self-hosted Android updates

Use the privately signed ARM64 build on Android phones and tablets. An existing Expo debug build uses another certificate. Android may require uninstalling that build first, which removes local pairings, drafts and settings. Save any local work and make sure you can pair again. The server keeps its sessions. These instructions are for direct distribution outside the Play Store.

1. From the repository root, run `nix develop .#mobile -c scripts/android-release.sh`. On the first build it creates a private keystore and password under `$XDG_CONFIG_HOME/saturn-android` (normally `~/.config/saturn-android`). Back up both securely. Reuse this directory on the signing machine for every release. Set `SATURN_ANDROID_KEYS` to an existing protected directory to choose another location. Never copy the key or password to the distribution server. The default build number counts seconds since January 2020. Override it with a higher `SATURN_ANDROID_CODE` if needed.
2. Install `target/android-release/saturn.apk` once. To publish on the build machine, run `python3 scripts/publish-android.py` as the daemon owner. For a separate Hub, transfer only `latest.json` and the actual file behind the `saturn.apk` symlink into a staging directory. On that host run `python3 scripts/publish-android.py /path/to/staging` with the daemon’s `SATURN_HOME` or XDG environment. Requires Python 3.11+. The script verifies size, digest and increasing build number, then atomically switches the manifest under the daemon's state directory. No restart is required after publishing. Older APKs stay there until removed. For a local test against a temporary daemon, run `bun tests/android-release.mjs`.
3. Pair an updated daemon or Hub. Choose **Machines › Use for Android updates** on one direct connection. While Saturn is open it checks the selected server on connection and hourly, including on mobile data. **Check now** checks immediately. A newer build downloads over the paired socket. Saturn verifies the file digest, package name, signing certificate and version before offering **Install**. After a connection failure, the next check resumes from the last complete block if the cached file is still available. A different digest or size starts a fresh download.
4. On Android 12 and later, **Enable automatic installation** also requests installation when Saturn moves to the background. Grant the Android install permission and repeat the action if prompted. This can close the app and discard unsent drafts. Saturn requests automatic installation once per build. If Android still needs approval, use **Install** in Machines. Android 9–11 use the manual installer after downloading. The [Android PackageInstaller rules](https://developer.android.com/reference/android/content/pm/PackageInstaller.SessionParams#setRequireUserAction(int)) determine when confirmation is required.

#### Notifications

**Direct from Hub** is the default for new Android setups. Your phone connects directly to one paired Saturn machine and creates local notifications for approvals and completed turns. No central service, Google account or distributor app is required.

1. Update both the Android app and the daemon on your Hub. Pair that machine under **Machines**. Use WSS or a trusted private network. Enable hosting on the Hub to include its other environments.
2. Open **Machines → Notifications → Direct from Hub**. Saturn suggests the only paired Hub with relayed environments, or the only paired machine. Select the connection you want, turn on notifications and allow them in Android.
3. **Test local notification** checks Android separately. Once connected, **Send a test from Hub** checks the round trip. Tap a chat alert to open its session. Normal alerts are suppressed while Saturn is in the foreground. Previews are off by default.

Android shows an ongoing connection notification while the [foreground service](https://developer.android.com/develop/background-work/services/fgs/service-types#special-use) runs. Keeping the socket open can use extra battery. Network loss and Android power management can delay alerts. Reopen Saturn after a force stop or reboot. On reconnect the Hub can replay the most recent state per chat for up to 256 chats and 24 hours. Replays always omit chat text. A new connection without a saved cursor or a restarted Hub only replays outstanding approvals.

**UnifiedPush** remains optional. Existing enabled subscriptions keep using it. Switching delivery methods turns alerts off until you enable the new method.

1. Install a distributor, such as the [ntfy app](https://ntfy.sh) (F-Droid or Play). Point it at your own ntfy server under **Settings → Default server**, or keep ntfy.sh. Allow it to run in the background when it asks, or messages wait until it is opened.
2. In Saturn, select **Machines → Notifications → UnifiedPush** and turn on notifications. Each paired machine registers the phone by itself the next time it connects, and **Send a test** shows that the path works.

saturnd encrypts each message for the phone (RFC 8291) and signs it with its own VAPID key (RFC 8292), so the push server only sees ciphertext. The key and the registered phones are kept in `state/push.json`. A notification opens its chat, goes away when the approval is answered elsewhere, and is not shown while the app is open. Delegated tasks report to the chat that started them, not to the phone. **Machines › Notifications › Privacy** hides chat previews by default. Android applies this setting locally even before an updated server acknowledges it. With previews off, updated servers send generic text as well.

#### iPhone and iPad

Saturn uses [the native APNs device token](https://docs.expo.dev/push-notifications/sending-notifications-custom/) and a direct HTTP/2 request from the paired daemon to Apple. A personally hosted Hub can handle all configured machines with one device registration. Apple receives a generic alert and an opaque route id. No chat title, command, machine name or answer is included. Tapping the alert resolves its route on an authenticated connection. The daemon keeps up to 2,048 routes in memory for 24 hours. An expired route or a daemon restart can leave you on Sessions. A completed turn uses the same collapse id as its approval. A dismissal alone cannot remove an alert already displayed on iOS.

1. Enable Push Notifications on the Apple App ID matching the iOS bundle identifier and sign the app with that capability. The app configuration requests the development entitlement. Use a matching distribution profile for production.
2. Follow [Apple’s provider key setup](https://developer.apple.com/documentation/usernotifications/establishing-a-token-based-connection-to-apns). Keep the private key on the paired daemon, readable only by its OS account. Set these environment variables for that daemon and restart it.

```sh
SATURN_APNS_KEY_FILE=/private/path/AuthKey.p8
SATURN_APNS_KEY_ID=YOUR_KEY_ID
SATURN_APNS_TEAM_ID=YOUR_TEAM_ID
SATURN_APNS_TOPIC=dev.saturn.mobile
SATURN_APNS_ENV=sandbox
```

3. Use `production` for distribution builds, including TestFlight. The daemon supports one APNs environment and app topic at a time. Open **Machines › Notifications**, allow notifications, then use **Send a test**. Server acceptance does not guarantee delivery. See [Apple’s APNs request guide](https://developer.apple.com/documentation/usernotifications/sending-notification-requests-to-apns).


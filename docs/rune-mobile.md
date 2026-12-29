# Saturn on phones and tablets

[Native mobile](../clients/mobile/) is an opt-in implementation of M1 and M2. It shares the [Rust client](rune-client.md), [design renderer](../clients/design/) and pinned Anomaly Rune UI revision with desktop. The app ships its own touch layouts. The daemon owns agent runs and access control. The phone receives data and invokes named actions. It cannot download or execute Rune scripts.

**Release status** — Android ARM64 has a locally verified debug APK. The iOS bundle and development entitlements are prepared. Real Android and iOS interaction, signed upgrades, push delivery and rollback remain open. Keep the [Expo client](../packages/mobile/) and current signing and publishing jobs available. A debug APK shares the production package name and uses a separate key. Use a disposable test profile or device. Uninstalling an existing installation to get around a signature mismatch can destroy its stored data.

For a team that only needs shared issues and documents, use [standalone Spaces](../clients/spaces/README.md#native-mobile). It connects directly to a Spaces server using a member key.

## Keep a desktop and a phone on the same daemon

The desktop and CLI use 127.0.0.1 by default. A phone needs a reachable address. To keep both clients on one instance, run saturnd on the computer’s private VPN address and opt into a second listener on 127.0.0.1. Use the actual VPN IP in both terminals. Stop any previous instance using the same Saturn home first.

```sh
# On the computer, with access restricted to your own devices.
saturnd --host 100.x.y.z --also-loopback
```

```sh
# In another terminal on the same computer, using the same Saturn home.
saturn pair --url ws://100.x.y.z:7317
```

Choose **Scan with camera**, verify the address and choose **Connect**. The private network must encrypt this connection. The pairing link contains a token with full access to the machine through Saturn. Keep it private and keep port 7317 off the public internet. If your port differs, specify it in the URL. The URL only changes the QR code. It does not configure a listener.

Both addresses use the same port, token, projects and conversations. Both must be available before startup succeeds. Set `host` under `[daemon]` in `config.toml` if you want `saturn pair` to pick the private address automatically. Continue to start the daemon with `--also-loopback` when using that configuration. Without the flag, only the configured address is bound.

## Build and test

Run from the repository root. Sharing the desktop build cache is optional.

```sh
export CARGO_TARGET_DIR="$PWD/prototypes/rune/target"
cargo test --locked -p saturn-client
cargo test --locked --manifest-path clients/design/Cargo.toml
cargo test --locked --manifest-path clients/mobile/Cargo.toml --all-targets
cargo clippy --locked --manifest-path clients/mobile/Cargo.toml --all-targets -- -D warnings
cargo run --locked --manifest-path clients/mobile/Cargo.toml --bin saturn-mobile
```

The desktop runner stores pairings only in memory. It can render without a visible window with `--snap /tmp/saturn-phone.png --size 390x844 --scale 1 --time 1 --dark`. This checks the renderer on the host. It cannot verify system keyboards, screen readers, permissions or mobile lifecycle behavior.

### Isolated mobile and daemon test

On a Unix host, build the real daemon and run the [mobile integration test](../clients/mobile/src/tests/daemon.rs). The test starts its own loopback server and [streaming CLI fixture](../crates/saturn-client/fixtures/mobile-agent.sh) in a private temporary home. It creates a project, edits a task with subtasks, creates a bot and starts a chat. It disconnects during an approval, resumes a Danish draft and confirms one decision. It interrupts a partial reply and checks that the next queued message reaches the CLI exactly once.

The [tablet phase](../clients/mobile/src/tests/daemon/design.rs) opens the same project in a second connection. It checks conditional refresh, simultaneous sketch additions reaching 500 strokes, a conflicting purpose edit and the explicit confirmation before publishing. See [Project design in Rune](rune-design.md) for merge choices and limits.

```sh
cargo build --locked -p saturn-daemon --bin saturnd
SATURN_TEST_DAEMON="${CARGO_TARGET_DIR:-$PWD/target}/debug/saturnd" \
  cargo test --locked --manifest-path clients/mobile/Cargo.toml --lib \
  tests::daemon::mobile_widget_tree_against_saturnd -- --ignored --exact
```

The test is marked ignored in ordinary mobile runs so those builds do not need a daemon dependency.

### Android

Use JDK 21, Gradle 9.4.1, Android SDK 36 with build tools 36.0.0, NDK 29.0.14206865 and a Rust toolchain with the ARM64 Android standard library. The project pins Android Gradle Plugin 9.2.1, Kotlin dependencies and UnifiedPush 3.3.6. Set `GRADLE` to the executable if it is outside PATH.

```sh
rustup target add aarch64-linux-android
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/29.0.14206865"
bash clients/mobile/android/build.sh
```

The [builder](../clients/mobile/android/build.sh) compiles the Rust shared library, checks the JNI exports and native page alignment, adds the pinned Rune activity sources, and invokes Gradle. It checks APK alignment, package identity and signature. It never installs or publishes. The output is `$CARGO_TARGET_DIR/saturn-mobile/android/saturn-arm64-debug.apk`. Keep the generated local debug key private. The Gradle release variant is disabled during migration.

The Linux validation used the locally available Nix SDK, an isolated ARM64 standard library verified against the local Rust distribution manifest, and an offline Gradle cache. Where a packaged SDK must supply its own aapt2, the builder forwards Gradle options such as `--offline -Pandroid.aapt2FromMavenOverride="$ANDROID_HOME/build-tools/36.0.0/aapt2"`.

### iOS

Use Xcode and its iOS SDK on macOS with the Rust targets for the simulator and device. The device command needs a development signing identity and a matching provisioning profile for `dev.saturn.mobile` with APNs enabled.

```sh
rustup target add aarch64-apple-ios-sim aarch64-apple-ios
bash clients/mobile/ios/build.sh sim
IOS_SIGN_IDENTITY="$SIGN_IDENTITY" IOS_PROFILE="$MOBILEPROVISION" bash clients/mobile/ios/build.sh device
```

The [wrapper](../clients/mobile/ios/build.sh) uses the pinned renderer’s bundle tool. The [manifest](../clients/mobile/ios/Info.plist) targets iOS 15, supports tablets and keeps the `saturn` URL scheme. The [entitlements](../clients/mobile/ios/Saturn.entitlements) select development APNs. On the Linux validation host, manifest and script checks passed. The iOS cross-check stopped when the TLS dependency needed `xcrun`. A Mac build, provisioning and delivery test are still required.

## Workflows and limits

Use **Workspace** from the session list or **Conversation actions** from a chat. The selected pairing and optional Hub environment stay visible. A form response is accepted only for its original machine and request.

| Workflow | Native implementation | Remaining evidence |
| --- | --- | --- |
| Connect | Scan a QR code with the live camera, decode a photo locally, paste a masked pairing link or follow a private `saturn://pair` URL. The camera stops before confirmation. | Real camera rotation, denied permissions and photo providers. |
| Sessions | Switch between direct pairings and Hub environments, browse and search threads, choose a project and chat agent, stream Markdown, request optional next-prompt suggestions, interrupt, answer questions and review approvals. | Test multiple real providers, text selection and accessibility. |
| History | Search settled conversations and continue from a summary and branch. Read an offline environment's saved Hub copy from its directly paired Hub. Exclusion, resuming future saves and switching terminal sessions to chat require confirmation. | Check across independently versioned Hubs. |
| Tasks and issues | Create projects, filter and edit tasks, blockers, labels and subtasks. Show Hub issues, subissues, comments and activity. An open task draft survives a board event. Saving rechecks the task and rejects stale data. Issue edits carry their version and the expected Hub URL. | Exercise concurrent edits and permissions on physical devices. Task freshness checks and writes are separate RPCs. |
| Bots | Manage instructions, memory, model, schedule and run history. Confirm runs, deletions and orchestrator access. Open active bot chats or dictate the next task for review. | Check scheduled runs and offline changes. |
| Code review and usage | Browse pull requests, patches, comments, checks and reviewer candidates. Recheck the head before approving. Inspect usage windows, spend and model totals. | Verify real forge accounts. Head validation and approval are separate requests. Estimates depend on available price data. |
| Design | Review static HTML, CSS, purposes and freehand strokes without running scripts or loading resources. Compare revisions, merge independent edits, resolve overlapping fields, filter purposes, annotate sketches and prepare requests for a chat. Publishing and dismissing require confirmation. | Verify pen interaction on tablets. Unpublished design edits are held in memory. |
| Settings | Choose system, light or dark appearance, compact list rows, tool and reasoning visibility, queue behavior, voice locale, alerts and Android release source. | Check keyboard navigation, color contrast and large text on devices. |

The Hub relay determines which methods a linked machine can receive. Bot management, settled search and settling run on a directly paired machine. Shared issues and saved history use the direct Hub connection. Mobile does not extend the relay allowlist.

### Agents and models

The [agent picker](../clients/mobile/src/view/models.rs) reads the selected daemon's `agents.list`. The built-in Vibe ACP agent and the optional Mistral Vibe provider can both start chats. The phone needs no provider executable, plugin or credentials. Refresh the catalog after signing in on the paired computer. The picker shows availability, discovery errors and model labels, filters labels and IDs, and sends the selected ID. An unavailable provider alias blocks submission. Choosing another agent resets the model, reasoning level and access. Provider chats offer Ask plus the daemon's supported Auto and Full modes. Reasoning options come from the selected model. Bot profiles choose an agent and model. The daemon starts bots with Ask access.

### Drafts, attachments and recovery

The [queue](../clients/mobile/src/outbox.rs) stores up to 32 text messages with the local encrypted account. Queue waits for the current turn. Steer interrupts it first when supported. Review, reorder, edit, remove or pause queued messages above the composer. Leaving the chat or reconnecting pauses delivery. A restored queue always starts paused. A send without a reliable acknowledgement remains visible for manual review. Moving it to the draft lets the user decide whether to send again. The SDK checks the route revision, open history, idle state and approval list under the same lock as submission.

Each saved draft, queue entry and approval is scoped to the pairing, environment and session. The renderer suspends ordinary sockets in the background and reconciles snapshots on resume. Pending image bytes stay in memory. The app automatically requests at most four recent stored attachment previews, bounds image decoding and releases cached pixels on a memory warning. Opening a local path embedded in assistant Markdown requires a tap. External image URLs are skipped.

The encrypted account has a 60 KiB budget. Failed writes preserve the last successful record and show an error. On Android, **Recover saved machines** reads Saturn's old Expo SecureStore records with the original Android Keystore key before the first pairing. iOS checks the previous generic-password services when the new account is absent. Unsupported or locked records remain unchanged. The importer keeps valid locale tags and accepts the old Android update source only for the expected GitHub repository or an unambiguous machine name and URL. It never imports consent for network speech or automatic installation. Previous records remain available for rollback.

### Voice and scanning

**Voice** offers paired transcription, on-device recognition and the phone's speech service. Only a selected paired destination receives microphone audio from Saturn. A Hub chat can use its own machine or the direct Hub. The phone service may send audio to the system speech provider. On-device mode fails closed when the locale is unavailable. Android's separate system dictation shortcut requests offline recognition as a preference. Use the on-device mode for a strict local request.

Dictation edits a draft. Hands-free mode needs a separate start action, sends spoken turns, reads replies in sequence and then listens again. Stop, backgrounding, a disconnected machine, a changed chat or an approval cancels capture. Recordings use a private temporary file, at most one minute and 1,920,000 bytes. Live scanner frames are processed locally and never stored as photos.

The [Android host](../clients/mobile/android/src/Capture.kt) uses [MediaRecorder](https://developer.android.com/media/platform/mediarecorder), [ImageReader](https://developer.android.com/reference/android/media/ImageReader) and [SpeechRecognizer](https://developer.android.com/reference/android/speech/SpeechRecognizer). On-device recognition requires API 31 or later. Refreshing language support and requesting offline models require API 33 and a compatible recognizer. The [iOS bridge](../clients/mobile/ios/Capture.m) uses [AVAudioRecorder](https://developer.apple.com/documentation/avfaudio/avaudiorecorder), [AVCaptureVideoDataOutput](https://developer.apple.com/documentation/avfoundation/avcapturevideodataoutput) and [Speech requests](https://developer.apple.com/documentation/speech/sfspeechurlrecognitionrequest) with [on-device recognition](https://developer.apple.com/documentation/speech/sfspeechrecognitionrequest/requiresondevicerecognition) when selected. Playback uses Android TextToSpeech or Rune Speech on iOS. Device audio focus, permission prompts, actual recordings and speech services still need hardware testing.

### Notifications and updates

Push is initially off. Choose approval and completion alerts independently. Message previews require a separate confirmation. The test control can post a direct Android notification or call `push.test` for the selected registration. Taps navigate only. The client must reconnect and the user must answer the current approval. Disabling delivery attempts to unregister each endpoint. An offline machine can require later server-side cleanup.

Android direct alerts use a user-enabled foreground service with a separate receive-only SDK connection and cursor while the task lives. UnifiedPush accepts decrypted messages for registered pairings. APNs registers and rotates the device token with directly paired machines and resolves opaque notification routes against authenticated sockets. Test distributor rotation, Doze, signed APNs delivery, cold starts, lock-screen privacy and dismissal on real devices.

Android can check a paired machine or stable and nightly GitHub releases once. **Follow** enables hourly checks and resumable downloads while the app is open. The [platform verifier](../clients/mobile/android/src/Updates.kt) checks size, SHA-256, package identity, increasing version and the complete signer certificate before enabling and opening the installer. A public Expo debug key is rejected. Automatic installation requires explicit consent for the selected source and Android installation permission. Changing sources clears consent. On API 31 and later the app can request an update of itself when the user leaves. Android can require [additional user action](https://developer.android.com/reference/android/content/pm/PackageInstaller.SessionParams#setRequireUserAction(int)). A private [result receiver](../clients/mobile/android/src/Automatic.kt) abandons that attempt and leaves the foreground Install action available. Use a disposable installation signed with the original key to verify these paths.

### Release gate

1. Keep the current Expo release, signing configuration, app IDs and a rollback build available. Use a disposable installation with real encrypted profiles, a pending approval and local drafts.
2. Build the replacement with the same private signing identity and a higher build number. Install in place. Recover the profiles and open two machines with colliding local session IDs.
3. Exercise direct and Hub chat, attachments, Danish input, caret movement, selection, screen reader focus, rotation, tablet split, suspension and low-memory recovery. Verify that an offline draft survives and a background agent keeps running.
4. Trigger an approval through each supported notification transport. Tap from a cold start, reconnect twice, and confirm a single server-side decision. Test token rotation, dismissal, revoked permission and disabled alerts.
5. Interrupt a download. Verify resume, rejection of a wrong signer, a normal upgrade and an in-place rollback signed with the same key and an accepted build number. Check profiles, drafts, notification privacy and local data after each step.

The [interaction tests](../clients/mobile/src/tests.rs) drive Rune’s real widget tree against the SDK’s shared wire fixture. They check phone and tablet navigation, approval freshness, keyboard avoidance, Danish text, draft preservation, APNs-shaped callback handling and design review. The [daemon harness](../crates/saturn-daemon/tests/client.rs) separately exercises real sockets and agent processes. Neither suite substitutes for the signed device gate.

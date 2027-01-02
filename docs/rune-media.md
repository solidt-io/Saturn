# Screen capture and voice in Rune

In a live session, choose **More → Snapshots** or press **Ctrl+Alt+S**. The command palette offers Snapshots and Dictation. During a recording, you can bind `recording.mark`, `recording.draw`, `recording.keep` or `recording.stop` in [your own keymap](rune-keyboard.md#personal-mappings). The available controls depend on the recorder and the delivery mode. A custom [layout](../prototypes/rune/ui.rn) can put the same action directly on the toolbar.

```rune
ui::tool("camera", "Snapshots", "snapshots");
```

Opening the panel lists local targets. Choosing a source does not start capture. The sample workspace never opens a microphone or reads a desktop. The recording confirmation names the target, thread, machine, length limit and microphone state.

## Pictures and history

Choose **Capture** to review a still. The separate **Capture to draft** or **Capture and keep** button applies the selected action immediately, skipping review. **Area** lets you drag a rectangle and crop the image or use that rectangle for a recording. **Import** opens the platform file picker for a PNG, JPEG or WebP of up to 36 MiB. Add arrows, boxes or freehand strokes, undo or redo edits and use **Mask** to paint opaque black into the exported pixels. The selected rectangle must be cropped before sharing. Check the result for sensitive content, including notifications outside the intended window.

- **Attach to draft** adds a PNG and an optional note to the current chat. It does not send the message.
- **Keep in Snapshots** saves a copy on the session machine. **Keep and attach** also updates the draft while the original thread is active.
- **History** lists captures in the selected thread. Pick a sibling thread on the same machine and in the same project to recover a picture into the current draft. Copy a path, insert it into a terminal without pressing Enter, review it again or confirm deletion. Local video playback uses `ffplay` and requires a regular file in the corresponding local snapshot directory. Remote paths are never passed to the local player.

The daemon stores captures under its state directory at `tmp/<session>/snapshots/`. Settling the session removes its temporary files. This is media history. It cannot restore a previous checkout or undo a sent message.

## Record a demonstration

1. Keep the chosen window and area visible. Capturing a display can include other apps and notifications. Set **Mic on** only for narration. The default is off.
2. **Record** saves a video. **Record for chat** asks to send sampled frames and optionally narration to the agent in the original thread after stopping. Confirm **Start recording**.
3. **Mark** records a timestamp for sampling. On Linux, **Draw** adds a pen, arrow, box or ten-second highlight. Finishing a stroke marks its timestamp. **Interact** returns pointer input to the underlying desktop. The Hyprland toolbar appears at the bottom of the transparent layer on hover and can be visible in the video. X11 opens a still from the selected stream. Drawing there applies to subsequent frames. Choose **Draw** again to refresh the still. Undo and clear affect future frames only.
4. Switch sessions if needed. The capture remains bound to its starting machine, project and thread. Use **Ctrl+Alt+R** or the stop button. **Keep only** cancels automatic delivery and retains the recording. **Discard** cancels the recorder and removes its temporary copy. Closing the original session cancels pending capture work.
5. Interrupted transfers show **Retry**, the time remaining and **Discard**. The same file can be retried for 15 minutes from the first upload attempt while the window stays open. Delivery is never repeated automatically after losing an acknowledgement. Check chat before sending again.

The recorder starts finalizing near 252 MiB to leave room for the container index and final frames. The desktop rejects files larger than 256 MiB or shorter than 1 KiB. When ffprobe is installed it also checks that a video stream contains frames. High-motion video can reach the size limit before the selected duration. Transfers use contiguous 3 MiB chunks. The session daemon needs `ffmpeg` and `ffprobe` to extract up to eight sampled frames. Automatic delivery prioritizes marked moments and asks the daemon to remove the video after acceptance. History actions **Send frames** and **Frames and narration** retain the original. A failed delivery after a successful upload leaves the video available in History. The window remembers timestamps for up to 64 recent videos so you can sample marked moments again. Restarting the app clears these local timestamps.

With ffprobe available, Saturn also checks for a microphone track. If a requested track is missing, the video stays in Snapshots and no automatic message is sent. **Send frames** still works. If the track starts or ends more than half a second away from the video, Saturn shows a warning. A timing warning does not cancel a requested send. These checks cover container timestamps. They cannot detect silence or measure lip sync within a track. A muted recording with an unexpected audio track is rejected before upload.

On Linux, **Global controls** requests system-wide Stop and Draw from the [desktop portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.GlobalShortcuts.html). The preferred bindings are Ctrl+Alt+R and Ctrl+Alt+Shift+D. The panel reports the bindings actually assigned. Neither can start a recording. Click the control again or close the panel to release registration.

## Dictation and playback

Use the microphone beside the composer or **Ctrl+Alt+V**. Review the destination, select the primary daemon or the active session machine, then start dictation. Stop with the same shortcut. Saturn buffers up to one minute of mono 16 kHz signed 16-bit PCM in memory and sends it to the selected daemon through `voice.transcribe`. The transcript enters the original draft. Discard before stopping to skip transcription. Changing threads cancels the active dictation and ignores late replies.

For transcription and recording narration install `whisper-cli` and configure `SATURN_WHISPER_MODEL` with a local multilingual model on the chosen daemon. **Settings → Snapshots** includes speech language, countdown, frame rate, duration, pen width, colour and the preferred review action. **Read aloud** on an assistant reply uses local speech. Pause, resume, adjust the rate or stop from the status bar. Resume repeats the current short passage.

## Desktop providers

| Desktop | Pictures and video | Voice |
| --- | --- | --- |
| X11 | Rust reads the selected drawable. FFmpeg encodes raw frames with optional PulseAudio. Keep the target visible and at its original size. | `parec` or FFmpeg with PulseAudio, `espeak-ng` or `espeak` |
| Hyprland | `hyprctl` resolves a visible window or display, `grim` captures stills and `wf-recorder` records a fixed region. Rune places its drawing layer on the matched output. | Same Linux audio providers |
| Other Wayland desktops | Interactive screenshot portal where available, or `grim` on supported compositors. Video needs a supported recording provider. | Same Linux audio providers |
| macOS | [screencapture](https://www.manpagez.com/man/1/screencapture/) for interactive stills and [FFmpeg AVFoundation](https://ffmpeg.org/ffmpeg-devices.html#avfoundation) for screen devices | AVFoundation and `say` |
| Windows | [FFmpeg gdigrab](https://ffmpeg.org/ffmpeg-devices.html#gdigrab) for a window or the desktop | FFmpeg DirectShow and [System.Speech](https://learn.microsoft.com/en-us/dotnet/api/system.speech.synthesis.speechsynthesizer.speak) |

### Linux recording behavior

- X11 uses MIT-SHM 1.2 when available and falls back to GetImage. Three reusable frame buffers and a private Unix socket pair keep capture and encoding separate. If the encoder is busy, capture skips a frame to bound latency and memory. The faster encoder preset activates above the pixel rate of 3840 × 2160 at 30 fps. When recording the microphone, Saturn timestamps audio by sample count and limits FFmpeg’s audio/video synchronization queue to 200 ms when supported. This avoids buffering seconds of uncompressed 4K video.
- On Hyprland, check the selected rectangle before starting. The recorder rounds edges inward and rejects invalid regions to prevent a provider from silently recording the entire output. Its 32 Mbit/s encoder target and low-latency presets trade some detail during rapid motion for smoother capture and smaller files. Moving or resizing the window during capture does not move the rectangle.
- Use 1080p60 or 1440p60 for motion and 4K30 for fine text on a high-resolution display. Even when the display updates at 60 Hz, CPU encoding can drop frames at 4K60. Record a short sample with the intended microphone to check audio timing.

## Verification

Build `saturnd` from the repository root, then run from `prototypes/rune` with the native benchmark dependencies, Pillow, FFmpeg and ffprobe available.

```sh
cargo test --locked --bin saturn-rune-demo
cargo build --locked --bin saturn-rune-demo
python3 -B bench/media.py
python3 -B bench/x11.py --no-shm
python3 -B bench/x11.py --size 2560x1440 --fps 60
python3 -B bench/x11.py --size 3840x2160 --fps 60 --seconds 65
python3 -B bench/x11.py --synthetic-audio --seconds 12
```

The [motion test](../prototypes/rune/bench/x11.py) also needs python-xlib and a host fast enough for the target frame rate. It renders a changing time code on a synthetic X display and checks the decoded recording for lost motion, timestamp gaps, clock drift and freezes. With `--synthetic-audio`, install `pulseaudio`, `pactl` and FFmpeg with PulseAudio input. The test starts its own server without hardware modules. It checks the timing of decoded noise bursts against the motion marker and reads the encoder’s memory high-water mark on Linux before stopping. It never uses the system audio server.

The [native harness](../prototypes/rune/bench/media.py) uses a private Xvfb display, temporary profiles, a real local daemon and controlled socket fixtures. It decodes the resulting PNG and MP4, checks history across restarts and exercises delivery, retry and machine isolation. Silent helpers replace microphone and speech services. The tests inject a synthetic audio stream and separately simulate a missing track. Real compositor placement, global portal bindings, physical audio, transcription models, macOS and Windows require separate platform checks.

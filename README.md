# GlassDesk

A Windows remote-desktop host with a browser viewer. Rust handles pairing and serves the viewer; FFmpeg captures the desktop and uses NVIDIA NVENC to encode it. No client installation is required. WebSocket is the default; WebRTC is an experimental video transport.

![GlassDesk viewer showing a Windows desktop with File Explorer, Chrome, and the taskbar with live WebRTC stats](docs/media/live.png)

**[Watch the 10-second walkthrough](https://github.com/dustycupboardcompany/glassdesk/blob/main/docs/media/glassdesk-walkthrough.mp4)** · [Direct MP4](https://raw.githubusercontent.com/dustycupboardcompany/glassdesk/main/docs/media/glassdesk-walkthrough.mp4)

The screenshots and walkthrough show real Windows 11 File Explorer and Chrome windows staged on a clean desktop with a simplified taskbar. The files and browser content are for the demo; no personal desktop or browser profile is shown. The built-in demo below uses a test pattern instead.

## Quick start on Windows

1. Install a stable Rust toolchain. Put FFmpeg with the `libx264` encoder on PATH, or set `GLASSDESK_FFMPEG` to its executable path.
2. Run this from the repository:

   ```powershell
   cargo run --release --locked -- --demo
   ```

3. Open **http://127.0.0.1:8878/**. In the **Power** menu, enter the session key printed in the host terminal and choose **Connect**. The moving test pattern and a **LIVE** status confirm playback. Keep the key private. A restart rotates it.
4. To try WebRTC, disconnect, choose **Power → Transport → WebRTC (experimental)**, then reconnect. Use **WebSocket (default)** if WebRTC cannot connect.

![Power menu with an empty session-key field and WebRTC selected](docs/media/connection.png)

## Share your desktop

Desktop capture requires an NVIDIA GPU and driver and an FFmpeg build with **ddagrab**, **h264_nvenc**, and **hevc_nvenc**. Demo mode needs none of those GPU features and always blocks remote input.

```powershell
cargo run --release --locked                 # view only
cargo run --release --locked -- --control   # allow opted-in mouse and keyboard input
```

1. Pair from the browser as above. GlassDesk accepts one connected viewer at a time.
2. If the host allows input, choose **Control** in the viewer. On touchscreens, swipe to move the pointer and tap to click. Toggle **Click and drag** to drag with the left button held, or arm **Right click** for the next tap.
3. Use **+ / −** to zoom. **1:1** means one CSS pixel per video pixel, and zoom can go to **2:1**. Open **Navigate** after zooming: tap the map to jump, drag its view box to pan, or drag the lower handle to adjust the viewing-window height. Under **More**, use **Fit**, **Full screen**, or **Icon legend**.
4. Use **Power → Disconnect** to end the browser session. **Ctrl+C** in the host terminal stops sharing entirely.

<img src="docs/media/mobile-navigation.png" alt="Portrait browser viewer zoomed into the Windows workspace with its navigation map visible" width="340">

## Private network setup

The HTTP and WebSocket listener binds to loopback. To reach it from another device, use a trusted private tunnel or private HTTPS reverse proxy that forwards WebSocket upgrades. Pass the exact browser origin using `--origin=https://your-private-host` (including a non-default port). **Do not expose this prototype to the public internet or use Tailscale Funnel.**

For WebRTC, use the host's exact numeric private IPv4 address in the viewer URL. Use HTTPS on the LAN; the browser must also reach that host address directly on UDP **8896**, or the port set in `GLASSDESK_RTC_PORT`. There is no public STUN/TURN service or relay. WebSocket remains available when you use a hostname or cannot reach UDP. If **Native (HEVC)** does not play, try **Wide HD (H.264)**, **Compatibility**, or the default transport. WebRTC and MP4 playback can support different codecs in the same browser.

To allow **Remember this browser**, set `GLASSDESK_PAIRINGS` to a private directory writable by the host user. A remembered browser stays paired for that origin until you revoke it via **Power → Forget this browser**. Protect the session key and pairing directory.

## Tests and limits

```powershell
cargo test --locked
npm ci --prefix qa
node qa/touch-modes.cjs
cargo build --release --locked
node qa/webrtc.cjs
```

The WebRTC test checks both transports in Chrome using the loopback-only H.264 demo. The optional `node qa/css-two-times-zoom.cjs` checks zoom geometry using live Windows capture and requires Chrome, FFmpeg, and NVENC. Run that test only on a host where you intend to capture the desktop.

This is an experimental tool for an active Windows desktop session. It does not provide audio, clipboard sync, multi-monitor selection, or access to the Windows lock screen or secure desktop.

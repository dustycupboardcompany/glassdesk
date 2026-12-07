# GlassDesk

A small Windows remote-desktop host with a browser viewer. Rust serves the interface and handles pairing; FFmpeg captures the desktop and encodes it with NVIDIA NVENC. The viewer plays fragmented MP4 over WebSocket. No client installation is required.

- Native-resolution HEVC where supported, with H.264 modes for compatibility.
- Mouse and keyboard control is optional. On touchscreens, swipe to move the pointer, tap to click, or turn on click-and-drag. The right-click button applies to the next tap.
- Zoom through 1:1 to 2:1 in CSS pixels, with a navigation map for panning.
- One connected viewer at a time.

## Run locally on Windows

Install a current stable Rust toolchain and put a current FFmpeg build on PATH. Desktop capture needs a build with the **ddagrab** filter and the **h264_nvenc** and **hevc_nvenc** encoders, plus a compatible NVIDIA GPU and driver. You can set **GLASSDESK_FFMPEG** to override the executable path.

    cargo run --release --locked

Open **http://127.0.0.1:8878/** in your browser. Open the power menu, paste the session key printed in the host terminal, and connect. The host starts view-only; run with **--control** after the **--** to permit input, then enable Control in the viewer. Ctrl+C in the host terminal stops sharing. A restart rotates the session key.

To try a synthetic video pattern without sharing your desktop, use:

    cargo run --release --locked -- --demo

Demo mode needs FFmpeg with **libx264**, not NVENC, and always blocks remote input. Run with **--help** for the other flags.

## Private network use

The host binds to loopback only. For remote access, use a trusted private tunnel or private HTTPS reverse proxy. Configure the viewer's exact origin via **--origin=https://your-private-host** (include the port if non-default), and have the proxy forward WebSocket upgrades. Do not expose this prototype to the public internet or use Tailscale Funnel. A public GitHub repository does not publish your running desktop.

To enable **Remember this browser**, set **GLASSDESK_PAIRINGS** to a private directory writable by the host user. A remembered browser stays paired for that origin until revoked. Protect the session key, paired browsers, and the pairing directory. The viewer has a **Forget this browser** action to revoke its credential.

## Test

    cargo test --locked
    npm ci --prefix qa
    node qa/touch-modes.cjs

The optional **node qa/css-two-times-zoom.cjs** test uses local Windows desktop capture and needs Chrome, FFmpeg, and NVENC. It checks the viewer's zoom geometry without saving the display.

GlassDesk is an experimental, interactive-session tool. It does not provide audio, clipboard sync, multi-monitor selection, or access to the Windows lock screen or secure desktop. Browser support depends on the supported codecs, and latency varies by connection and client.

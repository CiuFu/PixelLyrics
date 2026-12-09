# Third Party Notices

PixelLyrics includes portions of code and protocol knowledge derived from third-party open source projects.

This file documents third-party components, their original authors, license information, and the parts used in PixelLyrics.

---

## halo-pixelbar-mcp

- Repository: `Seraph310/halo-pixelbar-mcp`
- License: MIT License (`Copyright (c) 2026 Seraph310`)
- Usage in PixelLyrics:
  - `app/src-tauri/src/halo/constants.rs`
  - `app/src-tauri/src/halo/packets.rs`
  - `app/src-tauri/src/halo/device.rs` (device identification and filtering logic)
- Adapted parts: device identification constants, HID packet construction, checksum calculation, layout/scene protocol definitions, UTF-8 text packet handling.

---

## watch-heart-desktop

- Repository: `HDZ123321/watch-heart-desktop`
- License declaration: MIT License (declared by upstream documentation; no standalone LICENSE file was present in the reviewed source snapshot)
- Usage in PixelLyrics:
  - `app/src-tauri/assets/soda-lyrics-inject.js`
  - `app/src-tauri/src/lyrics/soda.rs`
- Adapted parts: Soda Music bridge communication, local HTTP bridge handling, token generation/validation, asar extraction/injection workflow, Soda Music process/path detection.

---

## Runtime & Build Dependencies

PixelLyrics uses open-source Rust crates and Tauri tooling distributed under their respective licenses, including:

- Tauri v2 (`tauri`, `tauri-build`, `@tauri-apps/cli`)
- `hidapi`
- `windows` (Microsoft Windows for Rust)
- `axum`, `tokio`
- `serde`, `serde_json`
- `unicode-segmentation`, `sha2`, `rand`, `base64`, `winreg`

For complete license texts, please refer to the original upstream repositories.

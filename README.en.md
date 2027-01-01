<div align="center">

<img src="assets/jie.png" width="88" alt="">

# Jie 截

A small, fast screenshot tool for Windows, macOS and Linux

[中文](README.md)

<img src="docs/windows-en.jpg" width="820" alt="Drawing on a screenshot right where it was taken">

</div>

One file: 1.3 MB on Windows, 2 MB on Linux, 2.5 MB on a Mac with both chips inside. Nothing to install, no interface framework, never goes online. Pure Rust, and every pixel of the interface is its own.

> This is the first version and few people have used it. It has run for real on all three systems; [what was tried where](#systems) is listed below.

## What it does

- **Finds edges by itself**: windows, pictures, buttons and paragraphs are outlined as you point at them. It looks at the picture, so it needs no accessibility permission.
- **Drawings stay editable**: box, ellipse, arrow, pen, marker, text, numbers, mosaic, spotlight. Select, move, resize or recolour them at any time.
- **Long screenshots**: scroll yourself or let it scroll. Fixed headers and footers appear once, and it goes back by itself when the page moved too far.
- **Pins**: float a picture above other windows; zoom, turn, mirror, fade, click through, or keep drawing on it.
- **Reads text and QR codes** with the recogniser of Windows or macOS, or tesseract on Linux. Pictures stay on your computer.
- **Colour picker**: C copies the colour under the magnifier, Shift changes the format.
- **Mosaic that cannot be undone**: detail is thrown away before anything is drawn, and saved files hold no cropped parts or hidden data.

## Size and speed

Measured on one Linux machine at 1920 × 1080 on 1 January 2027:

| | Program | Idle memory | Start to ready | Already running |
|---|---|---|---|---|
| **Jie 0.1.0** | **1.98 MB** | **5.7 MB** | **52 ms** | **26 ms** |
| Flameshot 12.1.0 | 3 MB plus 22 MB of Qt | 34 MB | 97 ms | 100 ms |
| ksnip 1.10.1 | 2.9 MB plus Qt | 113 MB | 84 ms | 54 ms |

The other two come from the system's package source and are not their newest versions. Jie for Windows is 1.31 MB.

## What others do better

Going by their own web pages on 1 January 2027, PixPin and ShareX record the screen, ShareX uploads by itself, and Snipaste groups pins and brings them back. Jie is brand new, few people have used it, and it does nothing special for HDR screens yet.

## Use

Run `jie` and it waits in the tray. Ctrl+Shift+1 takes a screenshot, Ctrl+Shift+2 pins the clipboard, F1 shows every key while choosing. `jie --help` lists the commands.

## Systems

- **Windows 10 and 11**: reads text with the system's own recogniser, in the languages installed there. Run for real on Windows Server 2025, the same generation as Windows 11. Not tried: reading Chinese (that machine had no Chinese), scaled high-resolution screens, several screens, input methods.
- **macOS 12 and later**: asks for the Screen Recording permission once. Run for real on macOS 26. Not tried: older systems, Intel chips, Retina screens, several screens.
- **Linux, X11**: install tesseract to read text.
- **Linux, Wayland**: everything works on desktops such as Sway and Hyprland. GNOME and KDE hand out one picture at a time and do not let programs watch the screen, so there are no long screenshots there, and the desktop manages the shortcuts. Run for real on Sway only; the stricter desktops were tried with a stand-in service.

## Build

```sh
cargo build --release
```

`cargo test` includes random hands on the editor: nothing they do may crash it or leave stale pixels behind.

## Licence

Jie is offered under [GPL-3.0-only](LICENSE) or a [commercial license](COMMERCIAL.md). The pictures you take are yours. Third-party parts stay under their own licenses; see [NOTICE](NOTICE) and [THIRD-PARTY.txt](THIRD-PARTY.txt).

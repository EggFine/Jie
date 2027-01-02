<div align="center">

<img src="assets/jie.png" width="88" alt="">

# Jie 截

A small, fast screenshot tool for Windows, macOS and Linux

[中文](README.md)

<img src="docs/windows-en.jpg" width="820" alt="Drawing on a screenshot right where it was taken">

</div>

One file: 1.5 MB on Windows, 2.3 MB on Linux, 3 MB on a Mac with both chips inside. Nothing to install, no interface framework, never goes online. Pure Rust, and every pixel of the interface is its own.

> It is brand new and few people have used it. It has run for real on all three systems; [what was tried where](#systems) is listed below.

## What it does

- **Finds edges by itself**: windows, pictures, buttons and paragraphs are outlined as you point at them. It looks at the picture, so it needs no accessibility permission.
- **Drawings stay editable**: box, ellipse, straight and curved arrows, pen, marker, text, numbers, mosaic, spotlight, magnifier. Select, move, resize or recolour them at any time.
- **Covers private things for you**: press A and mail addresses, phone and card numbers, identity numbers and keys are covered. Recognisers make mistakes, so look again before you send it.
- **Finished looks**: F adds round corners, a shadow and a backdrop: a gradient, your wallpaper or a picture of yours. Keep them as presets.
- **History**: what you captured stays on this computer, can be found by program, title and the words in the picture, and can be edited again. Choose how long, how much, and which programs never; or turn it off.
- **A small picture in the corner** for a few seconds: drag it into another program, copy, save, pin or share it, or click to go on drawing.
- **Ruler**: M measures from one edge to the next.
- **Long screenshots**: scroll yourself or let it scroll. Fixed headers and footers appear once, and it goes back by itself when the page moved too far.
- **Pins**: float a picture above other windows; zoom, turn, mirror, fade, click through, or keep drawing on it.
- **Reads text and QR codes** with the recogniser of Windows or macOS, or tesseract on Linux. Pictures stay on your computer.
- **Colour picker**: C copies the colour under the magnifier, Shift changes the format.
- **Saves as** PNG, JPG, WebP, TIFF and PDF, and as HEIC or AVIF where the system can write them. File names follow your pattern, folders by program or date included.
- **Mosaic that cannot be undone**: detail is thrown away before anything is drawn, and saved files hold no cropped parts or hidden data.

## Size and speed

Measured on one Linux machine at 1920 × 1080 on 2 January 2027; times are the middle of three to five tries:

| | Program | Idle memory | Start to ready | Already running |
|---|---|---|---|---|
| **Jie** | **2.26 MB** | **5.4 MB** | **54 ms** | **31 ms** |
| Flameshot 12.1.0 | 3 MB plus 22 MB of Qt | 34 MB | 120 ms | 110 ms |
| ksnip 1.10.1 | 2.9 MB plus Qt | 108 MB | 111 ms | 55 ms |

The other two come from the system's package source and are not their newest versions. Jie for Windows is 1.5 MB and takes 11 MB while it waits; on a Mac 3 MB and 10 MB. Every change is measured and fails above a limit; see [docs/SIZE.md](docs/SIZE.md).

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

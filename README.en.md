<div align="center">

<img src="assets/jie.png" width="88" alt="">

# Jie 截

A small, fast tool for screenshots and screen recordings on Windows, macOS and Linux

[中文](README.md)

<img src="docs/windows-en.jpg" width="820" alt="Drawing on a screenshot right where it was taken">

</div>

One file: 2.04 MB on Windows, 3.09 MB on Linux, 4.20 MB on a Mac with both chips inside. Windows and Linux have an ARM build too. Nothing to install, no interface framework. It stays offline unless you turn translation on, and then goes online only when you translate. Pure Rust, and every pixel of the interface is its own.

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
- **Recordings** of an area, a window that it follows, or the whole screen. What the computer plays and the microphone each get a track. A small camera window, rings at clicks, the keys you press, drawing on the screen while it records. Pause or begin anew; the bar itself is never in the picture.
- **Cut right away**: trim, crop, change speed and loudness, add round corners and a backdrop, and save as MP4, MOV, GIF, WebP, APNG or sound only, under 10 or 25 MB if you like.
- **Missed it?** Jie can keep the last 15 to 60 seconds in memory and write them to a file only when you ask.
- **Pins**: float a picture above other windows; zoom, turn, mirror, fade, click through, or keep drawing on it.
- **Reads text and QR codes** with the recogniser of Windows or macOS, or tesseract on Linux. Pictures stay on your computer.
- **Translates in place**: T takes the text out and puts the translation where it was, in the same size and colour. Hold Alt for the original, click a text to change or copy it, or keep both side by side. 21 languages, Arabic from right to left included. Simplified and Traditional Chinese turn into each other offline. [How it works and what leaves your computer](#translation).
- **Colour picker**: C copies the colour under the magnifier, Shift changes the format.
- **Works by keyboard alone**: Tab goes to every button, the arrows choose, Enter presses. Screen readers (Narrator, VoiceOver, Orca) say what each button is. It follows the system's dark mode, high contrast and reduced motion, in English, Japanese, and simplified and traditional Chinese.
- **HDR screens**: colours come out right instead of washed out. Turn it on under Save, and JPG files (HEIC too on a Mac) keep what was brighter than white: bright again on an HDR screen, as usual on any other.
- **Saves as** PNG, JPG, WebP, TIFF and PDF, and as HEIC or AVIF where the system can write them. File names follow your pattern, folders by program or date included.
- **Mosaic that cannot be undone**: detail is thrown away before anything is drawn, and saved files hold no cropped parts or hidden data.

## Size and speed

Measured on one Linux machine at 1920 × 1080 on 2 January 2027; times are the middle of three to five tries:

| | Program | Idle memory | Start to ready | Already running |
|---|---|---|---|---|
| **Jie** | **3.09 MB** | **6.1 MB** | **55 ms** | **29 ms** |
| Flameshot 12.1.0 | 3 MB plus 22 MB of Qt | 34 MB | 120 ms | 110 ms |
| ksnip 1.10.1 | 2.9 MB plus Qt | 108 MB | 111 ms | 55 ms |

The other two come from the system's package source and are not their newest versions. Jie for Windows is 2.04 MB and takes 10.9 MB while it waits; on a Mac 4.20 MB and 9.9 MB. Recording and cutting run in a second copy of the program that ends afterwards, so the waiting one stays small. Every change is measured and fails above a limit; see [docs/SIZE.md](docs/SIZE.md).

## What others do better

Going by their own web pages on 1 January 2027, ShareX uploads by itself, and Snipaste groups pins and brings them back. Jie is brand new, and few people have used it.

## Use

Run `jie` and it waits in the tray. Ctrl+Shift+1 takes a screenshot, Ctrl+Shift+2 pins the clipboard, F1 shows every key while choosing. `jie --help` lists the commands.

## Translation

It is off at first, and while it is off Jie connects to nothing. Turn it on in the settings and choose who translates:

- **A model on the net, with your own key**: DeepSeek, Qwen, Kimi, GLM, Doubao, MiniMax, SiliconFlow, OpenAI, Claude, Gemini, Grok, Mistral, OpenRouter, or any address that speaks the same language.
- **A model on your computer**: Ollama or LM Studio. Nothing leaves.
- **A command-line tool you have installed**: Codex, Qwen Code, DeepSeek Harness or Antigravity, with the account you signed in to. Jie lets them read only, and they answer in an empty folder.
- **The translator of macOS**: offline, from macOS 26 on, once you have fetched the languages in System Settings.

Only the text that was read is sent. Mail addresses, phone and card numbers, identity numbers and keys are replaced by marks first and put back afterwards; they stay on your computer. Turn on “Let it see the picture” and the picture goes along, with those places covered. Recognisers make mistakes, so pictures of password managers are never sent, and you can add programs of your own.

Keys are kept in the system's keyring (Windows Credential Manager, macOS Keychain, the Secret Service on Linux), never in a file, and go only to the address you entered. Without such a service on Linux a key is remembered until Jie quits. On a Mac the keychain asks again after each update, as Jie is not signed.

None of this has been tried with a real account yet: asking and answering ran against a test service of our own and stand-ins for the command line tools, while going online, keeping keys and laying out the text ran on all three systems for real. If a service does not work for you, please open an issue.

## Systems

- **Windows 10 and 11**: reads text with the system's own recogniser, in the languages installed there. Run for real on Windows Server 2025, the same generation as Windows 11, and on Windows 11 for ARM. Recordings use the system's encoders; HEVC is offered where there is one. Not tried: a real HDR screen (a grey was taken for white on a usual one instead), reading Chinese (that machine had no Chinese), a real camera and microphone, encoders in graphics cards, scaled high-resolution screens, several screens, input methods.
- **macOS 12 and later**: asks for the Screen Recording permission once. Recording needs 12.3, and 13 for what the Mac plays; microphone, camera and showing keys are asked for when you turn them on. Keeping what is brighter than white needs macOS 15 and Apple's own chips. Run for real on macOS 15 and 26. Not tried: a real HDR screen (the system was asked for the picture as such a screen would show it), older systems, Intel chips, Retina screens, several screens, a real camera.
- **Linux, X11**: install tesseract to read text. Recording needs nothing else; with ffmpeg installed sound becomes AAC, which plays everywhere, and HEVC is offered. Without it sound is FLAC, which some players do not know. Linux has no common way to hand an HDR picture to programs yet, so what is brighter than white is lost.
- **Linux, Wayland**: everything works on desktops such as Sway and Hyprland. GNOME and KDE hand out one picture at a time, so there are no long screenshots there, and the desktop manages the shortcuts; recording works, and the desktop asks once. Wayland does not tell programs where other windows are or which keys are pressed: a recording cannot follow a window, and showing clicks and keys needs your user in the `input` group. Desktops such as Sway do not say where the pointer is either, so there keys are shown but clicks have no rings. Run for real on Sway and GNOME; KDE was not tried.

## Build

```sh
cargo build --release
```

`cargo test` includes random hands on the editor: nothing they do may crash it or leave stale pixels behind.

## Licence

Jie is offered under [GPL-3.0-only](LICENSE) or a [commercial license](COMMERCIAL.md). The pictures you take are yours. Third-party parts stay under their own licenses; see [NOTICE](NOTICE) and [THIRD-PARTY.txt](THIRD-PARTY.txt).

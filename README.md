<p align="center"><img src=".github/readme/icon.png" width="120" alt="Photal"></p>

<h1 align="center">Photal</h1>

<p align="center"><b>A free photo editor and design studio for Windows and Mac, in English and Arabic. It opens PSD files, and everything stays on your computer.</b></p>

<p align="center"><a href="https://youtu.be/J-0x8YQ-CFA"><img src=".github/readme/demo.gif" width="760" alt="Photal in one minute (watch on YouTube)"></a></p>

<p align="center"><a href="https://photal-app.pages.dev">Website</a> · <a href="https://youtu.be/J-0x8YQ-CFA">Watch the video on YouTube</a></p>

<p align="center">
  <a href="https://github.com/ibnkabed/photal-desktop/releases/latest/download/Photal-Setup.exe"><img src="https://img.shields.io/badge/Download-Windows-7A1257?style=for-the-badge" alt="Download Photal for Windows"></a>
  <a href="https://github.com/ibnkabed/photal-desktop/releases/latest/download/Photal-Mac.dmg"><img src="https://img.shields.io/badge/Download-Mac-111111?style=for-the-badge&logo=apple&logoColor=white" alt="Download Photal for Mac"></a>
</p>

No account, no ads, no tracking, and nothing is uploaded.

## What it does

- **Edits photos:** [69 tools](docs/tools.md), layers, masks, adjustment layers, smart objects, layer styles, selections, healing and clone, brushes, over a hundred filters, camera RAW.
- **Opens and saves what you have:** PSD, PSB, PNG, JPEG, TIFF, WebP, SVG, PDF, OpenEXR, GIF and more. A PSD keeps its layers, text and effects.
- **Writes Arabic properly:** joined letters, right-to-left text beside Latin, and a full Arabic interface with the panels mirrored. It comes with free Arabic and Latin fonts.
- **AI tools that run on your computer:** remove a background, select a thing by clicking it, erase a thing, extend the canvas, enlarge a picture. The first time you use one, Photal asks before it downloads that tool's free model (70 to 225 MB). After that the tool works without a network, and your picture never leaves your computer.
- **Designs and films from the command line:** `photal-cli` makes posters, slides, icons and store shots from a small text file, with ready templates in English and Arabic, and cuts finished videos with titles, subtitles and music.

<p align="center"><img src=".github/readme/window.png" width="760" alt="Photal's window with a poster open"></p>
<p align="center"><img src=".github/readme/window-ar.png" width="760" alt="The same window in Arabic"></p>

## Install

**Windows 10 and 11 (64-bit):** [download Photal-Setup.exe](https://github.com/ibnkabed/photal-desktop/releases/latest/download/Photal-Setup.exe) and open it. It installs for your user alone and asks for no administrator rights. Photal is not signed with a paid certificate, so Windows may say it protected your PC: press **More info**, then **Run anyway**.

**Mac with Apple silicon (macOS 14 or later):** [download Photal-Mac.dmg](https://github.com/ibnkabed/photal-desktop/releases/latest/download/Photal-Mac.dmg), open it and drag **Photal** to **Applications**. The first time, macOS says it can't check the app: open **System Settings › Privacy & Security**, scroll down and press **Open Anyway** beside Photal. You do this once.

**Arabic:** Photal follows your system's language. To change it: **Edit › Preferences › Interface**, or the Photal menu on a Mac.

**A new version:** **Help › Check for Updates…** opens the page of the releases. Photal never checks by itself.

## The command line

`photal-cli` comes with the program. On Windows, tick **Let command windows find photal-cli** in the installer. On a Mac it is `/Applications/Photal.app/Contents/MacOS/photal-cli`.

```
photal-cli guide                                                   which command for which task, with examples
photal-cli design --template event-poster --set title="Open day" --out poster.png --save poster.psd
photal-cli convert picture.psd picture.png
photal-cli models get cutout
photal-cli cutout photo.jpg --out subject.png
photal-cli montage --spec film.json --out film.mp4
```

The guide is also here: [start](docs/guide/start.md), [design](docs/guide/design.md), [icons](docs/guide/icons.md), [montage](docs/guide/montage.md). Films need [FFmpeg](https://ffmpeg.org/download.html), which is not part of Photal. AI assistants can drive the editor through [MCP](docs/mcp.md).

## Privacy

Photal keeps your settings and the recovery copies of open documents in your user folder (`%APPDATA%\IbnKabed\Photal` and `%LOCALAPPDATA%\IbnKabed\Photal`, or `~/Library/Application Support/io.github.ibnkabed.photal`). It uses the network only when you agree to download a model, which comes from Hugging Face, or when you open a link from its menus. The models can be deleted in **Edit › Preferences › Performance**.

## Support

A problem or a question? Write on the [support page](https://ibnkabed-support.pages.dev/?app=photal&lang=en), or choose **Help › Support…** in the program.

## Build it

Photal is written in Rust. With Rust 1.95 or later:

```
pwsh packaging\windows\build.ps1      Windows, with Inno Setup 6: makes dist\Photal-Setup.exe
bash packaging/macos/build.sh         Mac, with the Xcode command line tools: makes dist/Photal-Mac.dmg
cargo test --workspace                the tests
```

Tests that draw other scripts need `CRAFT_FONTS_DIR` set to a checkout of [craft-fonts](https://github.com/storytold/craft-fonts); the build scripts put one in `target/craft-fonts`.

`crates/` holds the engine and the interface, `apps/photal` the window, `apps/photal-cli` the command tool.

## License

Copyright (c) 2026 IbnKabed. Free and open source under the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), at your option.

Photal is a modified version of [PhotoCraft](https://github.com/storytold/photocraft), copyright (c) 2026 ArtCraft Team and the PhotoCraft contributors, under the same licenses. It is a separate project, not made or endorsed by them. The fonts, icons, translations and models keep their own licenses: see [NOTICE](NOTICE) and [ATTRIBUTION.md](ATTRIBUTION.md).

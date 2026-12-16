<div align="center">

<img src="assets/screenshots/hero.png" alt="Rigvane widgets on a desktop: two Card widgets with network graph, CPU, GPU, RAM, VRAM, ping and server status, and two Compact widgets. Network per app, CPU temperature and watts, FPS in games, volume per program, speed test, ping and server uptime">

Network speed and which programs use it, CPU, GPU, RAM and VRAM, CPU and GPU
temperatures and power, FPS in your games, a speed test, ping, the volume of
each program, and whether your servers are up. Right on your desktop, from a
single native exe.

[![Latest release](https://img.shields.io/github/v/release/PericlesBogris/rigvane?label=download&color=4fc3f7)](https://github.com/PericlesBogris/rigvane/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/PericlesBogris/rigvane/total?color=4cd964)](https://github.com/PericlesBogris/rigvane/releases)
[![Windows 10 / 11](https://img.shields.io/badge/Windows-10%20%7C%2011-0078d4)](#download)
[![License: MIT](https://img.shields.io/github/license/PericlesBogris/rigvane)](LICENSE)
[![Build](https://img.shields.io/github/actions/workflow/status/PericlesBogris/rigvane/release.yml?label=build)](https://github.com/PericlesBogris/rigvane/actions)

<a href="https://www.producthunt.com/products/rigvane"><picture><source media="(prefers-color-scheme: dark)" srcset="https://api.producthunt.com/widgets/embed-image/v1/featured.svg?post_id=1347939&theme=dark"><img src="https://api.producthunt.com/widgets/embed-image/v1/featured.svg?post_id=1347939&theme=light" alt="Rigvane on Product Hunt" width="250" height="54"></picture></a>

[**Download Rigvane.exe**](https://github.com/PericlesBogris/rigvane/releases/latest) · [Features](#features) · [Send to PC](#send-to-pc) · [CPU temperature](#cpu-temperature) · [Build](#build-from-source)

</div>

---

## Why Rigvane

- **One file, no installer.** Download `Rigvane.exe` (about 13 MB), run it, done.
- **One widget instead of three tools.** What usually takes a Rainmeter skin, a hardware monitor running in the background and an FPS overlay.
- **Real CPU temperature and power on AMD Ryzen and Intel Core** without keeping LibreHardwareMonitor running in the background.
- **FPS in your games.** Frame rate and 1% low of the full-screen game in front, with no overlay injected into the game.
- **See who is using your connection.** Hover over the network speed for the programs downloading and uploading the most.
- **Speed test built in**, with your earlier results kept.
- **Volume for each program.** A volume mixer in the settings and, if you want it, on the widget: turn the mouse wheel over a program to change its volume.
- **Copy here, paste on your other PC.** Text, pictures and files of any size, with one shortcut or from the right-click menu, straight over your own network. [How it works](#send-to-pc).
- **Server monitoring built in.** Watch your sites over HTTP, TCP or ping and get a Windows notification when one goes down.
- **Stays out of the way.** Transparent, optionally click-through, always on top, lives in the tray.
- **Native and light.** Rust and egui. No Electron, no browser engine.
- **Private.** No account and no telemetry. It connects only to what you set up (your servers, the ping host, your notifications), to GitHub for updates (and for the PawnIO driver if you install the sensor), and to Cloudflare when you run a speed test. It accepts connections only if you turn on [Send to PC](#send-to-pc), which is off at first.
- **Open source**, MIT licensed, built and released by GitHub Actions from this repository.

<p align="center">
  <img src="assets/screenshots/live.gif" width="300" alt="The Card widget live: a download rising and falling on the network graph, CPU and GPU with temperature and watts, RAM, VRAM, drives, ping, the frame rate of the game in front and server status">
  &nbsp;&nbsp;
  <img src="assets/screenshots/hover-net.png" width="300" alt="Hovering the network speed shows the programs using the network most and the last speed test">
</p>
<p align="center"><sub>Live, with a game in front &nbsp;·&nbsp; Hover over the network speed for the programs using it and your last speed test</sub></p>

## Styles and themes

<table>
  <tr>
    <td align="center"><img src="assets/screenshots/card.png" width="260" alt="Card style, Glass theme"><br><sub><b>Card</b> · Glass</sub></td>
    <td align="center"><img src="assets/screenshots/card-neon.png" width="260" alt="Card style, Neon theme"><br><sub><b>Card</b> · Neon</sub></td>
    <td align="center"><img src="assets/screenshots/card-light.png" width="260" alt="Card style, Light theme"><br><sub><b>Card</b> · Light</sub></td>
  </tr>
  <tr>
    <td align="center"><img src="assets/screenshots/compact.png" width="190" alt="Compact style, Midnight theme"><br><sub><b>Compact</b> · Midnight</sub></td>
    <td align="center" colspan="2"><img src="assets/screenshots/hover.png" width="260" alt="Hovering SRV in the Compact style shows which servers are up and which are down"><br><sub>Hover over <b>SRV</b> to see which servers are up or down</sub></td>
  </tr>
</table>

<p align="center">
  <img src="assets/screenshots/minimal.png" alt="Minimal style, Forge theme: one line"><br><sub><b>Minimal</b> · Forge</sub><br><br>
  <img src="assets/screenshots/strip.png" alt="Strip style, Glass theme: a thin bar for a screen edge"><br><sub><b>Strip</b> · Glass</sub>
</p>

<p align="center">
  <img src="assets/screenshots/mixer.png" width="320" alt="The volume mixer panel: the output device and each program playing sound, with a volume slider, a mute button and a level meter for each"><br><sub><b>Volume mixer</b> · opens from its own tray icon or the "Rigvane volume" shortcut</sub>
</p>

## Features

| | |
|---|---|
| **Network** | Live download and upload with a graph, session totals and peaks, MB/s or Mbps, adapter choice (virtual adapters skipped automatically) |
| **System** | CPU, GPU (NVIDIA, AMD and Intel), RAM and VRAM usage, every drive (hide the ones you do not want) and disk speed, battery on laptops |
| **Games** | Frames per second and the 1% low of the full-screen game in front, counted from Windows' own event log (nothing is injected into the game, so anti-cheat has nothing to see). Shown in borderless and windowed games: exclusive full screen hides every window on top |
| **Who is using it** | Hover over CPU, RAM or GPU to see the five busiest programs, over the network speed for the programs using the network most, over a drive for free space and speed |
| **Volume mixer** | Volume and mute for each program playing sound and for the output device, with a level meter. In the settings (also from the tray menu) and, optionally, on the widget: the mouse wheel on a row changes its volume, a click on the speaker mutes it. An optional speaker icon in the tray (put on the taskbar, not among the hidden icons) opens it as a small panel next to the clock, and a "Rigvane volume" shortcut opens the same panel from a dock, the desktop or a folder. Uses Windows' own audio sessions |
| **Send to PC** | Copy text or a picture, or select files, press <kbd>Win</kbd>+<kbd>Alt</kbd>+<kbd>C</kbd>, and paste on your other PC that runs Rigvane on the same network. Or right-click files and choose the PC. Whole folders and files of any size, encrypted, and an interrupted transfer goes on where it stopped |
| **Speed test** | Download, upload and ping against Cloudflare's speed test servers, run when you ask, with your earlier results kept |
| **Temperatures and power** | CPU temperature and power in watts on AMD Ryzen and Intel Core through the optional Rigvane Sensor; GPU temperature and power on NVIDIA cards |
| **History** | Graphs of network, CPU, GPU, RAM, temperatures, CPU power, ping and game frame rate over the last 5 minutes to 24 hours |
| **Ping** | Latency graph and packet loss to any host |
| **Servers & sites** | HTTP, TCP (`host:port`) and ping checks, notifications when a site goes down or comes back, uptime and reply times of the last 24 hours, days left on each site's TLS certificate |
| **Alerts** | High CPU or GPU temperature, high ping or packet loss |
| **On your phone** | The same notifications on Telegram, Discord or any webhook (ntfy, Slack, Home Assistant…). Tokens are stored encrypted for your Windows account |
| **Looks** | Styles: Minimal, Compact, Card, Strip. Themes: Glass, Midnight, Neon, Forge, Mono, Light, or Auto to follow Windows. Your own graph colours and your own order of the items |
| **Placement** | 9 preset positions (taskbar aware) or drag it anywhere |
| **Control** | Opacity, size, corners, always on top, click-through, start with Windows, global shortcuts |
| **Languages** | English, Deutsch, Ελληνικά, Español, Français, Italiano, Polski, Português (Brasil), Русский, Türkçe, Українська. A first start follows the Windows display language |
| **Updates** | Checks GitHub Releases and updates itself from inside the app |

Right-click or double-click the widget to open the settings.
Shortcuts: <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>N</kbd> shows or hides the widget, <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>M</kbd> opens the settings.
With Send to PC on, <kbd>Win</kbd>+<kbd>Alt</kbd>+<kbd>C</kbd> (you can change it) sends the files selected in Explorer, or else what you copied.

## Download

1. Get **`Rigvane.exe`** from the [latest release](https://github.com/PericlesBogris/rigvane/releases/latest).
2. Run it. It appears in the bottom-right corner and in the tray.

Or install it with [Scoop](https://scoop.sh):

```powershell
scoop bucket add rigvane https://github.com/PericlesBogris/rigvane
scoop install rigvane/rigvane
```

Scoop then keeps it up to date with `scoop update rigvane`.

On a Windows on ARM PC (Snapdragon), take **`Rigvane-arm64.exe`** instead. It is the
same app built natively; it has no CPU temperature sensor, because the sensor reads x86 CPUs.

Rigvane draws with OpenGL, and with DirectX 12 where OpenGL is too old or missing (a virtual
machine, a PC without a graphics driver). If the widget opens but looks wrong, start it as
`Rigvane.exe --directx`. On a PC with no graphics card at all, Windows draws it with the CPU,
which takes a few percent of it.

Each release lists the file's **SHA-256**. Check it with `Get-FileHash .\Rigvane.exe` in PowerShell.

The exe is not code-signed yet, so Windows SmartScreen may say it comes from an
unknown publisher. Choose **More info → Run anyway** if you trust this
repository, or [build it yourself](#build-from-source).

## Send to PC

For two or more PCs on the same network, for example a desktop and a laptop.

1. On each: **Settings → Send to PC**, turn it on. When Windows Firewall asks, allow Rigvane on private networks. If Windows has your home network as public, set it to private first (Windows **Settings → Network & internet →** your connection); the page tells you.
2. On one, **Show a code**. On the other, **Enter a code**, pick the PC and type it. You do this once for every two PCs that send to each other.
3. Copy text or a picture, or select files in Explorer, press <kbd>Win</kbd>+<kbd>Alt</kbd>+<kbd>C</kbd>, and paste on the other PC.

Files and folders also go from Explorer's right-click menu: **Send to LAPTOP with Rigvane**, or **Send with Rigvane** and the PC if you have several. Windows 11 has it under **Show more options**; <kbd>Shift</kbd> and a right click open that at once. You can turn the entry off on the page; do that before you delete Rigvane, so that it does not stay behind.

- <kbd>Ctrl</kbd>+<kbd>C</kbd> works as always. Nothing leaves your PC by itself.
- With several PCs, the shortcut asks where to send, or always sends to the one you choose on the page.
- Files and folders arrive in `Downloads\Rigvane` (you can change it) and are ready to paste. A name that is already there gets a number; nothing is overwritten.
- There is no size limit for files, only the free space on the other PC. If the connection breaks or the receiving PC restarts, the transfer goes on by itself where it stopped; after a restart of the sending PC, press **Continue** on the page. Each file is checked with SHA-256 at the end.
- While a full-screen program is open, files go at 20 MB/s at most, so that an online game keeps its ping. You can turn that off.
- A file that is deleted before its turn is left out, and Rigvane tells you. One that changes while it is sent is sent again.
- Text goes without its formatting. Links to other folders (junctions and symbolic links) are skipped.

What goes over the network is encrypted with the [Noise protocol](https://noiseprotocol.org), through
the [snow](https://github.com/mcginty/snow) library, which has had no formal audit. The code pairs two PCs: it
works once, for two minutes, and after that each PC accepts only the keys of the PCs it is paired with.
There is no server in between and no account. Rigvane listens on TCP and UDP port 47820, only while Send to PC is on.

## CPU temperature

Windows does not give normal programs the CPU temperature of Ryzen or Intel Core processors.
Reading it takes a kernel driver and administrator rights. Rigvane keeps the
widget itself unprivileged and moves that one job into a tiny Windows service:

In Rigvane: **Settings → What it shows → Enable CPU temperature**, then approve the one UAC prompt.

The driver it uses is [PawnIO](https://pawnio.eu), signed and open source. If PawnIO
is not on your PC yet, Rigvane downloads its official installer (3.4 MB) from the
[author's GitHub releases](https://github.com/namazso/PawnIO.Setup/releases), and the
elevated step runs it only if it is exactly the release Rigvane was built for
(SHA-256) and carries the author's valid digital signature. You can also install PawnIO yourself first; then nothing is downloaded.

Enabling then copies `RigvaneSensor.exe` and the PawnIO modules `AMDFamily17.bin` and
`IntelMSR.bin` to `C:\Program Files\Rigvane\` and registers the `RigvaneSensor` service
(LocalSystem, starts with Windows, restarts itself if it fails). The service
reads the CPU temperature and energy registers (AMD family 17h to 1Ah: Ryzen,
Threadripper; Intel Core and newer). From Windows' own event log (ETW) it counts, per
program, the frames shown on screen and the bytes sent and received; it reads only the
process ID, the time and the byte count of those events, never addresses or contents.
It writes the numbers to a local, read-only named pipe. It makes no
network connections and accepts no input. It loads only Windows' own DLLs and PawnIO.
The frame rate, the CPU power and the network use per program need the sensor.
(The PawnIO download above is done by the widget, not by the service.)

**Uninstall** on the same page removes the service and the files Rigvane
copied (the folder too, if nothing else is left in it). Uninstall the sensor
before you delete `Rigvane.exe`. PawnIO stays, because other
programs may use it; remove it from Windows' **Installed apps** if you want. To remove it by hand, run as administrator:

```powershell
sc.exe stop RigvaneSensor
sc.exe delete RigvaneSensor
Remove-Item "$env:ProgramFiles\Rigvane" -Recurse
```

Other CPUs and PCs without the sensor: Rigvane reads the CPU temperature from
LibreHardwareMonitor or OpenHardwareMonitor when one of them is running.

Intel support is new in 1.2.0 and was written without an Intel PC at hand. If the
temperature looks wrong on yours, please [open an issue](https://github.com/PericlesBogris/rigvane/issues/new/choose)
with your CPU model.

## Build from source

Needs Rust (stable, MSVC toolchain) and the Visual Studio C++ Build Tools.

```powershell
.\build.ps1
```

This builds the sensor, embeds it in the app and writes `dist\Rigvane.exe`.
A plain `cargo build -p rigvane` also works, but that exe cannot install the sensor.

Tests: `cargo test --workspace`

Releases: push a tag `vX.Y.Z` matching `version` in `Cargo.toml`. GitHub Actions
builds `Rigvane.exe` and `Rigvane-arm64.exe` and attaches them, with their SHA-256, to the release,
then points the Scoop manifest in `bucket/` at the new version.

## Contributing

Bug reports are welcome in [Issues](https://github.com/PericlesBogris/rigvane/issues),
questions and ideas in [Discussions](https://github.com/PericlesBogris/rigvane/discussions).
Want to help with code or a translation? Start with [CONTRIBUTING.md](CONTRIBUTING.md) and the
[good first issues](https://github.com/PericlesBogris/rigvane/labels/good%20first%20issue).
If Rigvane is useful to you, a ⭐ helps other people find it.

## License

MIT, see [LICENSE](LICENSE).

Third-party components:

- `third_party/PawnIO/AMDFamily17.bin` and `IntelMSR.bin`: PawnIO modules, LGPL-2.1-or-later, see
  [third_party/PawnIO](third_party/PawnIO). The PawnIO driver itself is not included: it is
  downloaded from its author when you enable the sensor.
- Rust crates (egui, eframe, sysinfo, windows-rs and others) under their own licenses,
  listed in `Cargo.lock`.

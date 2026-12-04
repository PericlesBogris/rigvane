# VitalPane

A small, transparent widget for Windows that shows your PC's vital signs:
network speed, CPU, GPU, RAM and VRAM usage, temperatures, ping, and the
status of servers and sites you watch. Written in Rust with egui.

> The app's interface is in Greek. An English translation may come later.

## Features

- Network download/upload speed with a graph, session totals and peaks
- CPU, GPU (NVIDIA), RAM and VRAM usage
- CPU temperature on AMD Ryzen through the optional **VitalPane Sensor** (see below);
  GPU temperature through the NVIDIA driver
- Ping / latency graph with packet loss
- Server and site monitoring (HTTP, TCP, ping) with notifications when they go down or come back
- Alerts for high CPU/GPU temperature and high ping
- Styles: Minimal, Compact, Card, Strip. Themes: Glass, Midnight, Neon, Forge, Mono, Light
- 9 preset positions (taskbar aware) or free placement by dragging
- Opacity, size, corners, MB/s or Mbps, network adapter choice
- Always on top, click-through, start with Windows, tray icon, global shortcuts
- Checks GitHub Releases for updates and installs them from inside the app

Right-click or double-click the widget to open the settings.

## Download

Get `VitalPane.exe` from the [Releases](../../releases) page and run it. No installer is needed.

The exe is not code-signed, so Windows SmartScreen may warn that it comes from
an unknown publisher. Choose **More info → Run anyway** if you trust this
repository. You can also build it yourself (see below).

## CPU temperature (AMD Ryzen)

Windows does not give normal programs the CPU temperature of Ryzen processors.
Reading it needs a kernel driver and administrator rights. VitalPane keeps the
widget itself unprivileged and moves that one job into a tiny Windows service:

1. Install **PawnIO**, a signed open-source driver, from [pawnio.eu](https://pawnio.eu).
2. In VitalPane: Settings → «Τι δείχνει» → **Ενεργοποίηση θερμοκρασίας CPU**, then approve the UAC prompt.

This copies `VitalPaneSensor.exe` and the PawnIO module `AMDFamily17.bin` to
`C:\Program Files\VitalPane\` and registers the `VitalPaneSensor` service
(LocalSystem, starts with Windows). The service only reads the CPU temperature
register (AMD family 17h to 1Ah: Ryzen, Threadripper) and writes the value to a
local, read-only named pipe. It has no network access and accepts no input.

**Απεγκατάσταση** on the same page removes the service and the files VitalPane
copied (the folder too, if nothing else is left in it). Uninstall the sensor
before you delete `VitalPane.exe`.

Intel CPUs and systems without the sensor: VitalPane reads the CPU temperature
from LibreHardwareMonitor or OpenHardwareMonitor when one of them is running.

## Build

Needs Rust (stable, MSVC toolchain) and the Visual Studio C++ Build Tools.

```powershell
.\build.ps1
```

This builds the sensor, embeds it in the app and writes `dist\VitalPane.exe`.
A plain `cargo build -p vitalpane` also works, but that exe cannot install the sensor.

Tests: `cargo test --workspace`

Releases: push a tag `vX.Y.Z` matching `version` in `Cargo.toml`. GitHub Actions
builds `VitalPane.exe` and attaches it to the release.

## License

MIT, see [LICENSE](LICENSE).

Third-party components:

- `third_party/PawnIO/AMDFamily17.bin`: PawnIO module, LGPL-2.1-or-later, see
  [third_party/PawnIO](third_party/PawnIO). The PawnIO driver itself is not included.
- Rust crates (egui, eframe, sysinfo, windows-rs and others) under their own licenses,
  listed in `Cargo.lock`.

---

## Ελληνικά

Το VitalPane είναι διάφανο widget για Windows που δείχνει ταχύτητα δικτύου,
χρήση CPU/GPU/RAM, θερμοκρασίες, ping και την κατάσταση servers και sites.
Κατέβασε το `VitalPane.exe` από τα Releases. Αν τα Windows εμφανίσουν
προειδοποίηση SmartScreen, πάτησε «Περισσότερες πληροφορίες → Εκτέλεση».

Για θερμοκρασία Ryzen: εγκατέστησε το PawnIO από το [pawnio.eu](https://pawnio.eu)
και μετά Ρυθμίσεις → «Τι δείχνει» → «Ενεργοποίηση θερμοκρασίας CPU».

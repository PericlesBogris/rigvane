# Contributing to VitalPane

Thanks for wanting to help! Bug reports, ideas, translations and code are all welcome.

## Reporting a bug

Open an [issue](https://github.com/PericlesBogris/vitalpane/issues/new/choose) and include:

- your VitalPane version (Settings → Updates) and Windows version,
- your CPU and GPU, if the problem is about temperatures or usage,
- what you expected and what happened, with a screenshot if it helps.

Questions and ideas that are not bugs fit best in [Discussions](https://github.com/PericlesBogris/vitalpane/discussions).

## Good first contributions

Look for issues labelled [`good first issue`](https://github.com/PericlesBogris/vitalpane/labels/good%20first%20issue).
Translations are a great start. Every interface text is written in place as
`t("English", "Ελληνικά")`; every other language has a table in `app/src/locales/`
with one line per text: `("English text", "translation")`.

- **Improve a translation:** edit the line in `app/src/locales/<code>.rs`. The
  current tables were written with the help of AI, so corrections from native
  speakers are very welcome.
- **Add a language:** copy `de.rs` to `<code>.rs`, translate the second string of
  each line, add the module to `locales/mod.rs` and the language to `Lang` in
  `app/src/i18n.rs` (its name, code, Windows language ID and table).
- **Add a new text to the app:** add its line to every table. If you do not speak a
  language, copy the English for now.

`cargo test -p vitalpane every_table_matches_the_app` lists any text a table is
missing, any line whose English no longer exists in the code, and any `{placeholder}`
that a translation lost. To see the app in a language:
`cargo run -p vitalpane -- --demo card glass --lang de --page appearance`.

## Building

You need Rust (stable, MSVC toolchain) and the Visual Studio C++ Build Tools.

```powershell
cargo test --workspace     # all tests
.\build.ps1                # dist\VitalPane.exe with the sensor embedded
```

`cargo run -p vitalpane` starts the widget without the embedded sensor, which is
enough for most UI work.

For screenshots, `cargo run -p vitalpane -- --demo <style> <theme> [--lang de] [--pos X,Y] [--scale S] [--hover cpu|ram|gpu|disk|servers] [--page history]`
starts an extra copy with sample servers and its own throw-away settings. It leaves your
running VitalPane, its settings and its autostart alone. The README images were made this way.

## Project layout

| Folder | What lives there |
|---|---|
| `app/` | The widget: egui UI, network, system and ping probes, settings, tray, updates |
| `sensor/` | VitalPane Sensor, the small Windows service that reads the CPU temperature (AMD Ryzen, Intel Core) through PawnIO |
| `proto/` | What the two share: the pipe protocol, CPU detection, hashing |
| `third_party/PawnIO/` | The signed PawnIO modules (LGPL-2.1-or-later) |

## Pull requests

1. Fork the repository and create a branch from `main`.
2. Keep the change focused on one thing, and add or update tests where it makes sense.
3. Run `cargo test --workspace` and `cargo fmt` before you push.
4. Describe what changed and why in the pull request. Screenshots help for UI changes.

### Changes to the sensor

The sensor runs as LocalSystem, so changes there get a careful review. It must
stay read-only: no network, no input from the pipe, no DLLs besides Windows' own
and PawnIO. Please explain the security side of any change to `sensor/`.

## License

By contributing you agree that your contribution is licensed under the
[MIT License](LICENSE), like the rest of the project.

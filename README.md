# vdkeys

Virtual desktop hotkeys for Windows 11. A small tray tool: a single `vdkeys.exe`, no
installation, no admin rights. The tray icon shows the number of the current desktop.

![vdkeys demo: switching desktops and moving windows with Win+number](docs/demo.gif)

<sub>Animated illustration with sample windows ([MP4](docs/demo.mp4), made by
[docs/make_demo.py](docs/make_demo.py)).</sub>

| Hotkey | Action |
|---|---|
| Win+1 … Win+9, Win+0 | switch to desktop 1 … 10 (missing ones are created) |
| Win+Shift+1 … 0 | move active window and follow |
| Win+Alt+1 … 0 | move active window without switching |
| Win+Shift+P | pin/unpin active window on all desktops |

Clicking the tray icon lists all desktops (the current one checked); pick one to switch to it.
All hotkeys can be changed in the app (tray icon → **Settings…**). The Windows shortcuts they
override (Win+number launches taskbar apps) work again as soon as vdkeys exits.

<img src="docs/settings.png" alt="vdkeys settings window" width="440">

## Installation

1. Download `vdkeys.exe` from [Releases](https://github.com/GordonMohrin/vdkeys/releases) and
   put it in a permanent location, e.g. `%LOCALAPPDATA%\Programs\vdkeys\`.
2. Run it. Right-click the tray icon → **Start with Windows**.

Requires Windows 11 build 26100.2605 or later (tested on 26200).
Config file: `%APPDATA%\vdkeys\config.toml` (commented, can also be edited by hand),
log and crash reports: `%LOCALAPPDATA%\vdkeys\` (tray menu → **Open log folder**).
If vdkeys crashed or was killed, it says so on the next start and leaves a `crash-*.txt`;
please attach it to an issue.

## Limitations

- **Admin windows:** While a window running as administrator is in the foreground, the hotkeys
  don't work (Windows UIPI). Workaround: run vdkeys itself as administrator, e.g. via Task
  Scheduler (“At log on”, “Run with highest privileges”).
- **Antivirus software** may flag vdkeys because it uses a global keyboard hook.
  vdkeys doesn't store keystrokes and has no network access.
- **Windows updates** can change the undocumented virtual desktop interface. Switching and
  moving then fail (log: `ComError` / `ClassNotRegistered`) until
  [winvd](https://crates.io/crates/winvd) is updated.

## Fixing winvd after a Windows update

1. New winvd version? Update `winvd = "=0.0.49"` in `Cargo.toml` and rebuild.
2. Fix only in a fork? Pull it in without code changes (the fork must be version 0.0.49,
   otherwise also update the version above):

   ```toml
   [patch.crates-io]
   winvd = { git = "https://github.com/<fork>/VirtualDesktopAccessor", branch = "rust" }
   ```

3. Fix it yourself: compare the GUIDs in winvd's `src/interfaces.rs` with
   [MScholtes/VirtualDesktop](https://github.com/MScholtes/VirtualDesktop).

## Building

Requires Rust (MSVC toolchain) and the Visual Studio Build Tools (C++). Then:

```
cargo build --release
```

Output: `target\release\vdkeys.exe` (C runtime statically linked). Manual tests:
[TESTING.md](TESTING.md).

## License

[MIT](LICENSE) © 2026 Gordon Mohrin

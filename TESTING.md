# Test checklist

Click through after every build. This can't be automated: vdkeys deliberately ignores
synthetic keystrokes.

- [ ] **Start:** Double-click `vdkeys.exe` → no window, tray icon with the correct number.
- [ ] **Second launch** opens the settings of the running instance; no second icon.
- [ ] **Switching:** Win+1, Win+2, Win+3 → correct desktop, tray number matches.
- [ ] **Start menu** does **not** open after Win+number (not even when releasing Win slowly).
- [ ] **Key repeat:** Hold Win+2 for a while → exactly one switch.
- [ ] **Creating desktops:** With 3 desktops, Win+5 → desktops 4 and 5 are created.
      With “Automatically create missing desktops” unchecked, nothing happens.
- [ ] **Win+Ctrl+Arrow** and **Task View** (Win+Tab): tray number follows.
- [ ] **Tray menu:** Left-click the icon → all desktops (“Desktop N” or “N: Name”), the current one
      checked, then Settings…; pick another desktop → it switches and the tray number follows.
      Right-click → the same desktops above the usual menu items. Enter on the focused icon
      (Win+B, arrow keys) opens the left-click menu.
- [ ] **Tooltip:** Rename a desktop in Task View → tooltip “Desktop N – Name”.
- [ ] **Move and follow:** Editor active, Win+Shift+2 → the editor moves to desktop 2 and you follow it.
- [ ] **Move without switching:** Win+Alt+3 → editor disappears, you stay on the current desktop,
      the next window there gets focus.
- [ ] **Pin:** Win+Shift+P → window visible on all desktops; again → back on just one.
- [ ] **Admin windows:** A terminal run as administrator in the foreground → hotkeys don't work,
      vdkeys keeps running; back on a normal window they work again immediately.
- [ ] **Settings:** Record a hotkey (e.g. Ctrl+Alt+F1), save → takes effect immediately;
      a hotkey already used by another action is reported and removed from that action; Esc cancels recording;
      Alt+Tab while recording → recording canceled, Alt+Tab works normally
      (same for Ctrl+Esc, Ctrl+Shift+Esc, Alt+Esc: reserved by Windows, can't be assigned).
- [ ] **Config file:** Open config file, break an entry, Reload config →
      a warning balloon appears and the other hotkeys keep working.
- [ ] **Crash report:** Kill vdkeys in Task Manager, start it again → balloon “stopped unexpectedly”,
      `crash-*.txt` in the log folder (tray menu → Open log folder). Exit normally and start again → no new report.
- [ ] **After exit:** Win+1 opens the first taskbar app again.
- [ ] **Explorer restart:** Task Manager → Windows Explorer → Restart → icon reappears
      with the correct number, hotkeys keep working.
- [ ] **Sleep / lock:** After waking up or unlocking, the hotkeys keep working.
- [ ] **Autostart:** Check “Start with Windows” → entry in `HKCU\…\Run`; sign out/in → vdkeys runs;
      turn it off in *Settings › Apps › Startup* → the checkbox in vdkeys is unchecked.
- [ ] **DPI:** Change scaling to 150% → tray icon and settings window stay sharp.

More checks: `cargo test`, `cargo clippy --all-targets`, `cargo audit`, `cargo deny check`.
`cargo run --example probe -- <output-dir>` checks winvd read-only and renders a preview
of the tray icons to `<output-dir>\icons.ppm`.

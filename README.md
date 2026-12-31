# KeyLight

A small Windows app that turns your laptop's keyboard light on while you type and off when you stop.

<p align="center">
  <img src="docs/settings.png" alt="KeyLight's settings window" width="320">
</p>

## What it does

- **Follows your typing.** The light goes off a few seconds after your last key press. You choose how long, and how bright.
- **Your laptop's own light key still works** (Fn+Space on a Lenovo, often F7 on an ASUS). Turn the light on or off yourself and KeyLight respects it. After a manual "on", it takes over again once you have stopped typing for a while.
- **You choose what wakes the light:** the laptop's own keyboard, other keyboards, the touchpad or a mouse. If you switch them all off, KeyLight tells you that nothing wakes the light.
- **Lives in the tray.** Click its icon to show the settings window, and click anywhere else to put it away. Right-click for Pause and Exit.
- **Works without a mouse.** Hold Ctrl in the settings window to see which key does what.
- **Pause from any program.** Switch on the shortcut Ctrl+Alt+K in the settings window, and use it again to resume. On some keyboards those keys also type a letter; KeyLight warns you first.
- **Day and night colours.** The window follows Windows' light or dark mode, or stays the way you set it.
- **Small and quiet.** One small file, very little memory, almost no processor time, and no administrator rights.

## Space and memory

| | KeyLight uses |
|---|---|
| Disk space | About 0.7 MB: one file, plus a tiny settings file and shortcuts |
| Memory, in the tray | Under 1 MB |
| Memory, with the settings window open | About 10 MB, given back when you close it |

The memory was measured with version 0.1.2 on Windows 11, and is what Task Manager shows. Windows also sets aside about 5 MB for KeyLight while it is in the tray, most of which isn't in use.

## Supported laptops

Windows has no general way to control a keyboard light, so every brand needs its own small driver inside KeyLight.

| Laptop | Status |
|---|---|
| Lenovo LOQ 15APH8 | Works, tested |
| Other Lenovo laptops with an off / dim / bright white light | May work, not tested |
| ASUS Vivobook and other ASUS laptops with an off / low / medium / high light | Should work: the light test passed on one ASUS laptop |
| ASUS ROG and ProArt P16, and other brands | Not supported yet |

On an unsupported laptop, KeyLight says so and leaves the light alone.

**Do you have an ASUS Vivobook?** Only the light test has been done on a real ASUS so far, so please [tell us](https://github.com/wagonkun/keylight/issues) your model and whether this works: the light comes on when you type, goes off when you stop, and stays the way you set it with the laptop's own key. KeyLight needs the "ASUS System Control Interface" driver, which normally comes with the laptop.

## Download

Get `keylight.exe` from the [latest release](https://github.com/wagonkun/keylight/releases/latest) and open it. Choose **Install**, or **Just run it** to try it first.

Windows may say "Windows protected your PC", because the file isn't digitally signed. Choose **More info**, then **Run anyway**.

KeyLight installs for your account only. To remove it, go to Settings > Apps > Installed apps.

## Privacy

KeyLight notices *that* you type, not *what* you type. The keys that light up in its own window are only seen while that window is in front. If you switch on Ctrl+Alt+K, Windows also tells KeyLight when you press exactly those keys. Nothing about your keys is saved or sent anywhere, and KeyLight never uses the internet.

## Build it yourself

You need [Rust](https://rustup.rs) with the MSVC toolchain, on Windows 11.

```powershell
cargo test
cargo run --release
```

`keylight.exe` is its own installer, so the file you build is the same kind of file as the download.

To try the window without touching the real light:

```powershell
cargo run --example preview night
```

## Adding a laptop brand

1. Copy `src/light/lenovo.rs` and change what is specific to Lenovo.
2. Add your file and its `connect` function to `src/light.rs`.
3. Run `cargo run --example check_light` on that laptop. The light should go dim, bright and off, and then back to how it was. Then it asks you to press the laptop's own key for the light, to see if KeyLight notices.

Never guess the numbers you send: they go straight to the hardware.

## Thanks

The codes for Lenovo's driver come from the work of [Lenovo Legion Toolkit](https://github.com/BartoszCichecki/LenovoLegionToolkit). Those for ASUS come from [G-Helper](https://github.com/seerge/g-helper) and the [Linux](https://github.com/torvalds/linux/blob/v6.12/drivers/platform/x86/asus-wmi.c) kernel. KeyLight isn't affiliated with Lenovo or ASUS.

## License

[MIT](LICENSE)

# Theatr

A voice assistant for Windows that uses your computer the way you would. Press a shortcut, say
what you want, and it finds the right button, moves the pointer, clicks, scrolls and types.
Speech recognition and the language model run on your own machine.

> **Status: early.** It works day to day on the author's laptop and has not been tested widely.

## What it does

- **Controls apps and websites:** "open the first result", "close the pop-up", "play episode one"
- **Handles Windows:** apps, tabs, windows, volume, brightness, folders and timers
- **Writes for you:** dictation, "write an email to…", "make this shorter"
- **Asks first:** it waits before it deletes, sends or pays, and stops when you move the mouse

## How it works

1. **Listen.** `Alt+Space` opens the microphone. Hidden, the microphone is closed.
2. **Understand.** Plain commands are matched in code; a local model handles the rest.
3. **Find.** It reads the window's accessibility tree, and looks at the picture only if the tree
   has no answer.
4. **Act and check.** The pointer does the work, and the result is checked before it says "done".

More in [docs/architecture.md](docs/architecture.md).

## Requirements

- Windows 11
- An NVIDIA GPU with about 2 GB of free memory (developed on an RTX 2050, 4 GB)
- About 3 GB of disk space for the models

## Install

Run `Theatr-Setup-<version>.exe`. It needs no administrator rights and installs for you only.
It is not code-signed yet, so Windows may warn about an unknown publisher. The first start
downloads the models (2.59 GB). Uninstall from Windows Settings, Apps.

## Build

Install [Rust](https://rustup.rs), then:

```powershell
cargo build --release
.\target\release\theatr.exe
```

To make the installer, with [Inno Setup](https://jrsoftware.org/isinfo.php): `installer\build.ps1`.

## Use

| Do this | To |
|---|---|
| `Alt+Space` | start or stop listening |
| Say "stop", press `Esc` or move the mouse | stop what it is doing |
| `Ctrl+Alt+Q` | quit |
| Mouse in the top-left corner | stop what it is doing |

## Privacy

Your voice, your screen and what you type stay on your computer. Theatr goes online only to
download its models during setup, and to check for updates when you press the button. Web searches
open in your own browser. Logs stay on your computer for seven
days, in `%LOCALAPPDATA%\theatr\logs`.

## Limits

- Windows only, and commands in English.
- The model is small. It can misread long or vague requests, and a mid-sentence change of mind.
- Apps that draw their own interface, such as games, depend on the slower picture reading.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Report security problems as described in
[SECURITY.md](SECURITY.md).

## Third-party work

Fonts, models and runtimes have their own licences: [THIRD_PARTY.md](THIRD_PARTY.md).

## Licence

Theatr is released under the [MIT licence](LICENSE).

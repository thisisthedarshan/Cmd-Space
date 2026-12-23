# Cmd+Space

A blazing-fast, cross-platform Command+Space launcher for Linux and Windows. Built with Rust and Slint. 🚀

Early development. Linux with GNOME comes first, then Windows.

## What it does

Press `Super+Space`, type, and press Enter.

- **Apps:** `fire` finds Firefox. Skipped letters (`ffx`) and one typo (`fierfox`) work too.
- **Math:** `12*7+3`, `15% of 200`, `5 km to miles`. Enter copies the answer.
- **Number bases:** `255 to hex`, `0xff to binary`, `0b1010 to decimal`, in any combination of decimal, hex, binary and octal.

To change the hotkey, theme, glass or start at login, type `settings` and choose Cmd+Space Settings.

## Installing

Build the package on Ubuntu or Debian, then install it:

```bash
cargo install cargo-deb
make package
sudo apt install ./target/debian/cmdspace_*.deb
```

Open Cmd+Space from your apps once to choose the hotkey.

GNOME uses `Super+Space` to switch keyboard layouts. Cmd+Space replaces that shortcut only if you choose it, and puts it back when you pick another hotkey. On other desktops, bind `cmdspace toggle` to a key yourself.

### Live glass

On GNOME, the see-through look needs the [Blur my Shell](https://extensions.gnome.org/extension/3193/blur-my-shell/) extension. In its settings, open Applications, then:

1. Turn on blur.
2. Turn off dynamic opacity, which removes the blur behind the window you are using.
3. Set the opacity to 255.
4. Add `cmdspace` to the list of applications.

Until then, the panel is solid. The settings window shows which look is active.

### Updating

The old version keeps running until you log out. To start the new one at once, run this and press the hotkey:

```sh
pkill -x cmdspace
```

### What other apps can see

On GNOME, Cmd+Space runs through XWayland, because only there can a window choose its place. Apps with X11 access can see what you type into it and press keys in it while it is open, which includes opening your apps. Do not type passwords there.

It connects to nothing on the internet. What you type is never saved. It keeps your settings and how often and when you last opened each app, on your computer only.

### Uninstalling

Turn off "Start Cmd+Space when I log in" in the settings and give your shortcuts back first, because a package cannot change your personal settings:

```bash
cmdspace reset-shortcuts
pkill -x cmdspace
sudo apt remove cmdspace
```

## Building

You need [Rust](https://rustup.rs). Then:

```bash
make build     # release build
make test      # formatting, lints and tests
make package   # native package for your system (.deb for now)
```

## Licence

Apache-2.0. The user interface is made with [Slint](https://slint.dev).

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-light.svg)](https://slint.dev)

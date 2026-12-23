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

### Ubuntu and Debian

Add our apt repository once, and updates arrive with the rest of your system.

1. Get the public key that our packages are signed with:

   ```bash
   sudo install -d /etc/apt/keyrings
   curl -fsSL https://thisisthedarshan.github.io/Cmd-Space/cmdspace-archive-keyring.pgp | sudo tee /etc/apt/keyrings/cmdspace-archive-keyring.pgp > /dev/null
   ```

   To check it, run `gpg --show-keys /etc/apt/keyrings/cmdspace-archive-keyring.pgp`. The fingerprint must be `31988C35FFB90B0E66CA05F242DEEFF52BADE1A8`.

2. Add the repository. The key is trusted for this repository only:

   ```bash
   curl -fsSL https://thisisthedarshan.github.io/Cmd-Space/cmdspace.sources | sudo tee /etc/apt/sources.list.d/cmdspace.sources > /dev/null
   ```

3. Install:

   ```bash
   sudo apt update
   sudo apt install cmdspace
   ```

### Fedora

```bash
sudo dnf copr enable thisisthedarshan/cmdspace
sudo dnf install cmdspace
```

### Other distributions

On RHEL and openSUSE, download the `.rpm` from the [releases](https://github.com/thisisthedarshan/Cmd-Space/releases) and install it with `sudo dnf install ./FILE` or `sudo zypper install ./FILE`.

Anywhere else, download the AppImage from the [releases](https://github.com/thisisthedarshan/Cmd-Space/releases), make it executable and open it. Keep it in one place, because the hotkey opens it from there.

### First start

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
sudo apt remove cmdspace   # on Fedora: sudo dnf remove cmdspace
```

## Building

With [Rust](https://rustup.rs), `make` builds the program and `make package` the package for your system. [BUILDING.md](BUILDING.md) has the other formats, ARM, and how releases are made.

## Licence

Apache-2.0. The user interface is made with [Slint](https://slint.dev). [THIRD-PARTY-LICENCES](THIRD-PARTY-LICENCES) lists the libraries inside the program and their licences.

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-light.svg)](https://slint.dev)

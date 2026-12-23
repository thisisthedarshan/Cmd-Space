# Building Cmd+Space

You need [Rust](https://rustup.rs) 1.96 or newer and `make`. Then:

```bash
make            # the program, for this computer
make package    # the package your system uses
make test       # formatting, lints and tests
```

`make` prints where the program is. Packages go to `target/dist/<version>/`. The Rust dependencies need no extra development packages, only a linker: `sudo apt install build-essential` on Ubuntu and Debian, `sudo dnf install gcc` on Fedora.

## Choosing a format

| Command | Makes | You also need |
|---|---|---|
| `make deb` | `.deb` for Ubuntu and Debian | `cargo install cargo-deb` |
| `make rpm` | `.rpm` for Fedora, RHEL and openSUSE | `cargo install cargo-generate-rpm` |
| `make appimage` | `.AppImage`, one file for any distribution | [appimagetool](https://github.com/AppImage/appimagetool/releases), on your `PATH` |
| `make snap` | `.snap` | `snapd` |
| `make exe` | Windows program | on Linux: `rustup target add x86_64-pc-windows-gnu` and `sudo apt install gcc-mingw-w64-x86-64` |
| `make msi` | Windows installer | the same, and `sudo apt install wixl` |

`make package` picks `.deb`, `.rpm`, `.exe`, or an AppImage when your system has none of these.

- **Windows:** the program builds, but does not work yet. Finding apps, the hotkey and starting at login are still to be written. On Windows without `make`, run `cargo build --release`.
- **Snap:** it needs classic confinement, because it opens your other apps. Install your own build with `sudo snap install --dangerous --classic FILE`. The Snap Store must approve classic snaps by hand.
- **Flatpak:** not possible yet. A Flatpak may not see your installed apps, open them or set a GNOME shortcut, so the code has to learn to ask the host first.

## Other kinds of computers

A program only runs on the kind of processor it was built for. Add `TARGET` to any Linux command to build for another one:

```bash
rustup target add aarch64-unknown-linux-gnu
make deb TARGET=aarch64-unknown-linux-gnu
```

This needs [zig](https://ziglang.org/download) as the cross compiler, and `cargo install cargo-zigbuild`.

| Processor | `TARGET` | |
|---|---|---|
| Intel and AMD, 64-bit | `x86_64-unknown-linux-gnu` | Released |
| ARM, 64-bit | `aarch64-unknown-linux-gnu` | Released. Raspberry Pi 4 and 5, ARM laptops |
| Intel and AMD, 32-bit (i386) | `i686-unknown-linux-gnu` | Not supported |

There is no 32-bit release on purpose. Ubuntu stopped making one in 2019 and Debian 13 can no longer be installed on such computers, so almost nobody could use it.

## Making a release

Releases need everything in the first table down to `appimage`, plus zig, `cargo install cargo-zigbuild`, `cargo install --locked --features cli cargo-about`, and `sudo apt install reprepro`.

1. Set the new `version` in `Cargo.toml`, run `cargo check` to update `Cargo.lock`, and commit both.
2. Run `make release`. It runs the tests, checks that the licence notices are up to date, builds the `.deb`, `.rpm` and AppImage for both processors, and writes `SHA256SUMS`. The packages work on glibc 2.34 and newer: Ubuntu 22.04, Debian 12, Fedora 35 and RHEL 9, or later.
3. Run `make apt-repo`. It signs `SHA256SUMS`, adds the `.deb` files to the apt repository and commits that to the `gh-pages` branch. Nothing is published yet.
4. Publish:

   ```bash
   git tag -s v0.1.0 -u 42DEEFF52BADE1A8 -m "Cmd+Space 0.1.0"
   git push origin v0.1.0 gh-pages
   ```

   Then make a release from the tag on GitHub and attach everything in `target/release-<version>/`.

The signing key stays on your computer. To sign with another one, add `SIGN_KEY=...`, and change the fingerprint in `README.md` and `packaging/apt/index.html`.

After changing dependencies, run `make licences` and commit `THIRD-PARTY-LICENCES`.

### One-time setup

**GitHub Pages:** in the repository's settings, open Pages, choose "Deploy from a branch", then `gh-pages` and `/ (root)`.

**Copr**, for Fedora. Copr builds and signs these packages itself:

1. Sign in at [copr.fedorainfracloud.org](https://copr.fedorainfracloud.org) and make a project named `cmdspace`. Choose the Fedora versions you want, for `x86_64` and `aarch64`. RHEL may have too old a Rust to build it there, so its users take the `.rpm` from the release.
2. Add a package named `cmdspace` with the source type SCM. Set the clone URL to `https://github.com/thisisthedarshan/Cmd-Space.git` and the SRPM build method to `make srpm`.
3. Start a build. To build each new tag by itself, turn on auto-rebuild, then add the webhook from the project's Integrations page to the GitHub repository, with `cmdspace/` at the end of its address and the event "Branch or tag creation".

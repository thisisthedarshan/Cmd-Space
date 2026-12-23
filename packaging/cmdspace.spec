# For Copr. .copr/Makefile fills in the version.
%global debug_package %{nil}

Name:           cmdspace
Version:        @VERSION@
Release:        1%{?dist}
Summary:        A fast Command+Space launcher
# Copr takes free licences only, so here Slint is used under GPL-3.0-only instead of its royalty-free licence.
# The rest are the libraries' licences, see THIRD-PARTY-LICENCES.
License:        Apache-2.0 AND GPL-3.0-only AND MIT AND BSD-2-Clause AND BSD-3-Clause AND ISC AND Zlib AND Unicode-3.0
URL:            https://github.com/thisisthedarshan/Cmd-Space
Source0:        cmdspace-%{version}.tar.gz
Source1:        vendor-%{version}.tar.xz
ExclusiveArch:  x86_64 aarch64

BuildRequires:  cargo
BuildRequires:  rust
BuildRequires:  gcc
Requires:       /usr/bin/gapplication
Requires:       /usr/bin/gsettings
# Loaded at runtime, so they cannot be detected.
Requires:       libX11.so.6()(64bit)
Requires:       libX11-xcb.so.1()(64bit)
Requires:       libXcursor.so.1()(64bit)
Requires:       libXi.so.6()(64bit)
Requires:       libfontconfig.so.1()(64bit)
Requires:       libxkbcommon.so.0()(64bit)
Requires:       libxkbcommon-x11.so.0()(64bit)
Recommends:     xorg-x11-server-Xwayland

%description
Press a hotkey, type a few letters, and open an app, do a sum or convert
between decimal, hex, binary and octal.

%prep
%autosetup -a 1
cp vendor/slint/LICENSES/GPL-3.0-only.txt LICENSE-Slint-GPL-3.0
mkdir -p .cargo
cp vendor.toml .cargo/config.toml

%build
export RUSTFLAGS="--remap-path-prefix=%{_builddir}=/build"
cargo build --release --locked --offline

%install
install -D target/release/cmdspace %{buildroot}%{_bindir}/cmdspace
install -Dm644 assets/cmdspace.desktop %{buildroot}%{_datadir}/applications/cmdspace.desktop
install -Dm644 assets/icon.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/cmdspace.svg

%files
%license LICENSE LICENSE-Slint-GPL-3.0 THIRD-PARTY-LICENCES
%{_bindir}/cmdspace
%{_datadir}/applications/cmdspace.desktop
%{_datadir}/icons/hicolor/scalable/apps/cmdspace.svg

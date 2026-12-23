# Entry point for building Cmd+Space. BUILDING.md explains it.
#   make            the program, for this computer
#   make package    the package this system uses
#   make deb        one format: deb, rpm, appimage, snap, exe or msi
#   make release    tested packages with checksums, ready to publish
#   make apt-repo   signs a release and puts it in the apt repository, without publishing it
# Add TARGET=aarch64-unknown-linux-gnu, or another Rust target, to build for another kind of computer.
.PHONY: build test run package deb rpm appimage snap flatpak exe msi licences release apt-repo

HOST := $(shell rustc -vV | sed -n 's/^host: //p')
TARGET ?= $(HOST)
CPU := $(firstword $(subst -, ,$(TARGET)))
VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
OUT := target/$(TARGET)/release
DIST := target/dist/$(VERSION)
# Apart from the others, so no test build is published by accident.
RELEASE := target/release-$(VERSION)
FORMATS ?= deb rpm appimage
TARGETS ?= x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu
SIGN_KEY ?= 42DEEFF52BADE1A8

# Keeps the name of your home folder out of the program.
export RUSTFLAGS ?= --remap-path-prefix=$(or $(HOME),$(USERPROFILE))=/build

# A program runs on the glibc it was built with or a newer one. Release builds, and builds for another kind of
# computer, use zig to ask for this old one: Ubuntu 22.04, Debian 12 and RHEL 9 have it or newer.
OLD_GLIBC := 2.34
ifneq ($(TARGET),$(HOST))
ifneq ($(findstring linux-gnu,$(TARGET)),)
GLIBC ?= $(OLD_GLIBC)
endif
endif

need = @command -v $(1) >/dev/null || { echo "$(1) is needed: $(2)"; exit 1; }

build:
ifeq ($(GLIBC),)
	cargo build --release --locked --target $(TARGET)
else
	$(call need,cargo-zigbuild,cargo install cargo-zigbuild)
	$(call need,zig,https://ziglang.org/download)
	cargo zigbuild --release --locked --target $(TARGET).$(GLIBC)
endif
	@echo "Built in $(OUT)"

test:
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings
	cargo test

run:
	cargo run --release

package:
ifeq ($(OS),Windows_NT)
	$(MAKE) exe
else
	@. /etc/os-release; case " $$ID $${ID_LIKE:-} " in \
	*" debian "*|*" ubuntu "*) $(MAKE) deb ;; \
	*" fedora "*|*" rhel "*|*" suse "*|*" opensuse "*) $(MAKE) rpm ;; \
	*) $(MAKE) appimage ;; \
	esac
endif

$(DIST):
	mkdir -p $@

deb: build | $(DIST)
	$(call need,cargo-deb,cargo install cargo-deb)
	cargo deb --locked --no-build --target $(TARGET) -o $(DIST)/

rpm: build | $(DIST)
	$(call need,cargo-generate-rpm,cargo install cargo-generate-rpm)
	cargo generate-rpm --target $(TARGET) -o $(DIST)/

appimage: build | $(DIST)
	$(call need,appimagetool,https://github.com/AppImage/appimagetool/releases)
	install -D $(OUT)/cmdspace $(OUT)/AppDir/usr/bin/cmdspace
	install -Dm644 -t $(OUT)/AppDir/usr/share/doc/cmdspace LICENSE THIRD-PARTY-LICENCES
	install -m644 assets/cmdspace.desktop $(OUT)/AppDir/cmdspace.desktop
	install -m644 assets/icon.svg $(OUT)/AppDir/cmdspace.svg
	ln -sfn usr/bin/cmdspace $(OUT)/AppDir/AppRun
	ARCH=$(CPU) appimagetool --mksquashfs-opt -b --mksquashfs-opt 1M --mksquashfs-opt -Xcompression-level --mksquashfs-opt 22 $(OUT)/AppDir $(DIST)/cmdspace-$(VERSION)-$(CPU).AppImage

snap: build | $(DIST)
	$(call need,snap,sudo apt install snapd)
	install -D $(OUT)/cmdspace $(OUT)/snap/bin/cmdspace
	install -Dm644 -t $(OUT)/snap/doc LICENSE THIRD-PARTY-LICENCES
	install -Dm644 assets/icon.svg $(OUT)/snap/meta/gui/icon.svg
	sed 's|^Icon=.*|Icon=$${SNAP}/meta/gui/icon.svg|' assets/cmdspace.desktop > $(OUT)/snap/meta/gui/cmdspace.desktop
	sed 's/@VERSION@/$(VERSION)/; s/@CPU@/$(CPU)/; s/x86_64/amd64/; s/aarch64/arm64/' packaging/snap.yaml > $(OUT)/snap/meta/snap.yaml
	snap pack $(OUT)/snap $(DIST)

flatpak:
	@echo "Not possible yet: a Flatpak may not see your apps, open them or set the hotkey. See BUILDING.md."; exit 1

# Windows programs can be built on Linux too, with MinGW.
ifeq ($(findstring windows,$(TARGET)),)
exe msi:
	$(MAKE) $@ TARGET=x86_64-pc-windows-gnu
else
exe: build | $(DIST)
	cp $(OUT)/cmdspace.exe $(DIST)/cmdspace-$(VERSION)-$(CPU).exe

msi: exe
	$(call need,wixl,sudo apt install wixl)
	wixl -a x64 -D Version=$(VERSION) -D Exe=$(OUT)/cmdspace.exe -o $(DIST)/cmdspace-$(VERSION)-$(CPU).msi packaging/windows.wxs
endif

# The notices for every library in the program. Run it after changing dependencies.
licences:
	$(call need,cargo-about,cargo install --locked --features cli cargo-about)
	cargo about generate --fail --locked -c packaging/licences.toml packaging/licences.hbs -o THIRD-PARTY-LICENCES

release:
	@test -z "$$(git status --porcelain)" || { echo "Commit or remove your changes first, so the release matches a commit."; exit 1; }
	$(MAKE) test licences
	@git diff --quiet THIRD-PARTY-LICENCES || { echo "THIRD-PARTY-LICENCES was out of date. Commit the new one and try again."; exit 1; }
	@set -e; for target in $(TARGETS); do $(MAKE) $(FORMATS) TARGET=$$target GLIBC=$(OLD_GLIBC) DIST=$(RELEASE); done
	cd $(RELEASE) && sha256sum cmdspace* > SHA256SUMS
	@echo "Ready to publish, in $(RELEASE):"; ls $(RELEASE)

apt-repo:
	packaging/apt/update.sh $(RELEASE) $(SIGN_KEY)

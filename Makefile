# Entry point for building Cmd+Space on Linux.
.PHONY: build test run package

build:
	cargo build --release

test:
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings
	cargo test

run:
	cargo run --release

# Builds the native package for the system you are on.
package:
	@. /etc/os-release; case " $$ID $${ID_LIKE:-} " in \
	*" debian "*|*" ubuntu "*) \
		command -v cargo-deb >/dev/null || { echo "cargo-deb is needed: cargo install cargo-deb"; exit 1; }; \
		RUSTFLAGS="--remap-path-prefix=$(HOME)=/build" cargo deb ;; \
	*" fedora "*|*" rhel "*|*" suse "*|*" opensuse "*) \
		echo "$$ID uses .rpm packages, which are not available yet. Use 'make build' for now."; exit 1 ;; \
	*) \
		echo "No package format for $$ID yet. .deb is supported and .rpm is planned. Use 'make build' for now."; exit 1 ;; \
	esac

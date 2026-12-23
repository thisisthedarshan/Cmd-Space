# Copr runs this to make the source package: make -f .copr/Makefile srpm outdir=FOLDER
# The package itself is then built without internet, so the libraries' code goes in as well.
VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
WORK := $(shell mktemp -d)
INSTALL := dnf -y install cargo git rpm-build

.PHONY: srpm
srpm:
	$(INSTALL)
	git config --global --add safe.directory "$(CURDIR)"
	git archive --prefix=cmdspace-$(VERSION)/ -o $(WORK)/cmdspace-$(VERSION).tar.gz HEAD
	cargo vendor --locked $(WORK)/vendor > $(WORK)/vendor.toml
	sed -i 's|^directory = .*|directory = "vendor"|' $(WORK)/vendor.toml
	tar -C $(WORK) -caf $(WORK)/vendor-$(VERSION).tar.xz vendor vendor.toml
	sed 's/@VERSION@/$(VERSION)/' packaging/cmdspace.spec > $(WORK)/cmdspace.spec
	rpmbuild -bs --define "_sourcedir $(WORK)" --define "_srcrpmdir $(outdir)" $(WORK)/cmdspace.spec

# Native build/install (no Flatpak, no AppImage).
#   make deps       install build dependencies (asks first; enables CRB on Rocky)
#   make            build release binary
#   make test       run unit tests
#   sudo make install            -> /usr/local
#   make install PREFIX=~/.local -> just for you, no sudo
#   sudo make uninstall

PREFIX ?= /usr/local
# The packages build offline from the vendored tarball: "--frozen --offline".
CARGO_FLAGS ?= --locked
ID     := io.github.the_cate_tech.PhosphorMic
BIN    := target/release/phosphor-mic
ICON_SIZES := 32 48 64 128 256 512

.PHONY: all deps test licenses install uninstall appimage flatpak tarballs clean

all: $(BIN)

$(BIN):
	cargo build --release $(CARGO_FLAGS)

deps:
	bash build-aux/setup-build-deps.sh

test:
	cargo test --locked

licenses:
	bash build-aux/gen-third-party.sh

install: $(BIN)
	install -Dm755 $(BIN) $(DESTDIR)$(PREFIX)/bin/phosphor-mic
	install -Dm644 data/$(ID).desktop $(DESTDIR)$(PREFIX)/share/applications/$(ID).desktop
	install -Dm644 data/$(ID).metainfo.xml $(DESTDIR)$(PREFIX)/share/metainfo/$(ID).metainfo.xml
	install -Dm644 data/icons/hicolor/scalable/apps/$(ID).svg \
		$(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/$(ID).svg
	for z in $(ICON_SIZES); do \
		install -Dm644 data/icons/hicolor/$${z}x$${z}/apps/$(ID).png \
			$(DESTDIR)$(PREFIX)/share/icons/hicolor/$${z}x$${z}/apps/$(ID).png; \
	done
	install -Dm644 -t $(DESTDIR)$(PREFIX)/share/licenses/phosphor-mic/ LICENSE THIRD-PARTY.md TRADEMARKS.md
	if [ -z "$(DESTDIR)" ]; then \
		gtk-update-icon-cache -qtf $(PREFIX)/share/icons/hicolor 2>/dev/null; \
		update-desktop-database -q $(PREFIX)/share/applications 2>/dev/null; \
		true; \
	fi

uninstall:
	rm -f $(DESTDIR)$(PREFIX)/bin/phosphor-mic \
	      $(DESTDIR)$(PREFIX)/share/applications/$(ID).desktop \
	      $(DESTDIR)$(PREFIX)/share/metainfo/$(ID).metainfo.xml \
	      $(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/$(ID).svg
	for z in $(ICON_SIZES); do rm -f $(DESTDIR)$(PREFIX)/share/icons/hicolor/$${z}x$${z}/apps/$(ID).png; done
	rm -rf $(DESTDIR)$(PREFIX)/share/licenses/phosphor-mic

appimage:
	bash build-aux/appimage/build-appimage.sh

tarballs:
	bash build-aux/make-tarballs.sh

flatpak:
	flatpak-builder --user --install --force-clean flatpak-build \
		build-aux/flatpak/$(ID).yml

clean:
	cargo clean
	rm -rf dist build-aux/appimage/work flatpak-build .flatpak-builder repo

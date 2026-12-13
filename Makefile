# Native build/install (no Flatpak, no AppImage).
#   make deps       install build dependencies (asks first; enables CRB on Rocky)
#   make            build release binary
#   make test       run unit tests
#   sudo make install            -> /usr/local
#   make install PREFIX=~/.local -> just for you, no sudo
#   sudo make uninstall

PREFIX ?= /usr/local
ID     := io.github.the_cate_tech.PhosphorMic
BIN    := target/release/phosphor-mic
ICON_SIZES := 32 48 64 128 256 512

.PHONY: all deps test licenses install uninstall appimage flatpak clean

all: $(BIN)

$(BIN):
	cargo build --release --locked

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
	-gtk-update-icon-cache -qtf $(DESTDIR)$(PREFIX)/share/icons/hicolor 2>/dev/null
	-update-desktop-database -q $(DESTDIR)$(PREFIX)/share/applications 2>/dev/null

uninstall:
	rm -f $(DESTDIR)$(PREFIX)/bin/phosphor-mic \
	      $(DESTDIR)$(PREFIX)/share/applications/$(ID).desktop \
	      $(DESTDIR)$(PREFIX)/share/metainfo/$(ID).metainfo.xml \
	      $(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/$(ID).svg
	for z in $(ICON_SIZES); do rm -f $(DESTDIR)$(PREFIX)/share/icons/hicolor/$${z}x$${z}/apps/$(ID).png; done
	rm -rf $(DESTDIR)$(PREFIX)/share/licenses/phosphor-mic

appimage:
	bash build-aux/appimage/build-appimage.sh

flatpak:
	flatpak-builder --user --install --force-clean flatpak-build \
		build-aux/flatpak/$(ID).yml

clean:
	cargo clean
	rm -rf build-aux/appimage/work flatpak-build .flatpak-builder repo

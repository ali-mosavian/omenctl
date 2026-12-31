CLI := $(DESTDIR)/usr/local/bin/omenctl
UNIT := $(DESTDIR)/etc/systemd/system/omen-fan.service
MODULE := omen886c
VERSION := $(shell sed -n 's/^PACKAGE_VERSION="\(.*\)"/\1/p' packaging/dkms.conf)
SOURCE := $(DESTDIR)/usr/src/$(MODULE)-$(VERSION)
DRIVER := driver/Makefile driver/omen886c.c driver/curve.h driver/pulse.h packaging/dkms.conf
KERNEL := $(shell uname -r)

.PHONY: build install install-fans stage-fans uninstall-fans uninstall
build:
	cargo build --release --locked

install:
	@test -x target/release/omenctl || { echo "Run make as your normal user first."; exit 1; }
	install -Dm755 target/release/omenctl "$(CLI)"

stage-fans:
	install -d "$(SOURCE)"
	install -m644 $(DRIVER) "$(SOURCE)/"
	install -Dm644 packaging/omen-fan.service "$(UNIT)"

install-fans:
	@test -z "$(DESTDIR)" || { echo "Use stage-fans for packaging."; exit 1; }
	@test -x "$(CLI)" || { echo "Install the CLI with sudo make install first."; exit 1; }
	"$(CLI)" detect --fans
	@test -d "/lib/modules/$(KERNEL)/build" || { echo "Install the running kernel's headers."; exit 1; }
	@command -v dkms >/dev/null && command -v systemctl >/dev/null || { echo "DKMS and systemd are required."; exit 1; }
	$(MAKE) stage-fans
	@if ! dkms status -m $(MODULE) -v $(VERSION) -k $(KERNEL) | grep -q ': installed'; then \
		dkms install -m $(MODULE) -v $(VERSION) -k $(KERNEL); \
	fi
	systemctl daemon-reload
	@echo "Run sudo modprobe $(MODULE), then sudo omenctl status before enabling the service."

uninstall-fans:
	@test -z "$(DESTDIR)" && test -n "$(VERSION)"
	systemctl disable --now omen-fan.service
	@if test -d /sys/module/$(MODULE); then modprobe -r $(MODULE); fi
	dkms remove -m $(MODULE) -v $(VERSION) --all
	rm -f "$(UNIT)" $(addprefix $(SOURCE)/,$(notdir $(DRIVER)))
	rmdir "$(SOURCE)"
	systemctl daemon-reload

uninstall:
	@test ! -f "$(UNIT)" || { echo "Remove the fan service with sudo make uninstall-fans first."; exit 1; }
	rm -f "$(CLI)"

PREFIX ?= /usr/local
BINDIR := $(DESTDIR)$(PREFIX)/bin
RULES := $(DESTDIR)/etc/udev/rules.d
APPS := $(DESTDIR)$(PREFIX)/share/applications
CARGO ?= cargo
BINARY ?= target/release/capswap

.PHONY: build cli check install install-cli uninstall
build:
	$(CARGO) build --locked --release
cli:
	$(CARGO) build --locked --release --no-default-features
check:
	$(CARGO) fmt --all -- --check
	$(CARGO) clippy --locked --all-targets -- -D warnings
	$(CARGO) clippy --locked --no-default-features --all-targets -- -D warnings
	$(CARGO) test --locked
	$(CARGO) test --locked --no-default-features
	udevadm verify packaging/90-capswap.rules

# Build as the regular user. Only install prebuilt artifacts as root.
install-cli:
	install -Dm755 $(BINARY) $(BINDIR)/capswap
	install -d -m755 $(RULES)
	sed 's|/usr/local/bin/|$(PREFIX)/bin/|g' packaging/90-capswap.rules > $(RULES)/90-capswap.rules
	chmod 644 $(RULES)/90-capswap.rules
	@if test -z "$(DESTDIR)"; then udevadm control --reload; fi

install: install-cli
	install -d -m755 $(APPS)
	sed 's|/usr/local/bin/|$(PREFIX)/bin/|g' packaging/capswap.desktop > $(APPS)/capswap.desktop
	chmod 644 $(APPS)/capswap.desktop

uninstall:
	rm -f $(RULES)/90-capswap.rules $(APPS)/capswap.desktop $(BINDIR)/capswap
	@if test -z "$(DESTDIR)"; then udevadm control --reload; fi

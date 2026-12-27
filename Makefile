PREFIX ?= /usr/local
CARGO ?= cargo
BINARY ?= target/release/capswap

export PREFIX BINARY DESTDIR

.PHONY: build cli check install install-cli install-user install-cli-user uninstall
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
	sh tests/install.sh

# Build as the regular user. Only install prebuilt artifacts as root.
install install-cli install-user install-cli-user uninstall:
	sh packaging/install.sh $@

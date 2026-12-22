# This builds only for the current architecture. Signing for distribution
# and uploading to GitHub are deliberately separate from a developer build.
SHELL := /bin/bash
VERSION := $(shell awk '/^version = / {gsub(/"/, "", $$3); print $$3; exit}' Cargo.toml)
CARGO_TARGET_DIR ?= target
APP := build/AmberBeak.app
RES := $(APP)/Contents/Resources
BIN := $(APP)/Contents/MacOS/AmberBeak
CLI := $(APP)/Contents/Helpers/amberbeak
BUNDLE_ID := com.chainofdive.amberbeak
SIGN_ID ?= -
ICON ?= lagoon
ARCH := $(shell uname -m)
ZIP := build/AmberBeak-$(VERSION)-macos-$(ARCH).zip

.PHONY: all run build test fmt lint icon bundle verify zip-app
all: build

run:
	cargo run --locked -p amberbeak

build:
ifeq ($(DISTRIBUTION),1)
	test "$(ARCH)" = arm64 && test "$(SIGN_ID)" != -
	cargo build --locked --release -p amberbeak-cli
	AMBERBEAK_SPARKLE_DIR="$(CURDIR)/build/sparkle" cargo rustc --locked --release -p amberbeak -- -C link-arg=-Wl,-rpath,@executable_path/../Frameworks
else
	cargo build --locked --release -p amberbeak -p amberbeak-cli
endif

test:
	cargo test --locked --workspace

fmt:
	cargo fmt --all -- --check

lint:
	cargo clippy --workspace --all-targets --locked

icon:
	packaging/icon.sh "$(ICON)"

bundle: build
	test "$$(uname -s)" = Darwin
	mkdir -p "$(APP)/Contents/MacOS" "$(APP)/Contents/Helpers" "$(RES)"
	sed 's/__VERSION__/$(VERSION)/g' packaging/Info.plist.in >"$(APP)/Contents/Info.plist"
	install -m 755 "$(CARGO_TARGET_DIR)/release/amberbeak" "$(BIN)"
	install -m 755 "$(CARGO_TARGET_DIR)/release/amberbeak-cli" "$(CLI)"
	/usr/bin/strip -x "$(BIN)" "$(CLI)"
	codesign --force --options runtime --identifier "$(BUNDLE_ID).cli" --sign "$(SIGN_ID)" "$(CLI)"
ifeq ($(ICON),lagoon)
	cp packaging/AmberBeak.icns "$(RES)/AmberBeak.icns"
else
	packaging/icon.sh "$(ICON)"
	cp "build/icons/$(ICON).icns" "$(RES)/AmberBeak.icns"
endif
	cp LICENSE "$(RES)/"
	cp crates/dbui-ui/assets/fonts/OFL.txt "$(RES)/GeistMono-OFL.txt"
	python3 packaging/notices.py >"$(RES)/ThirdPartyNotices.txt"
ifeq ($(DISTRIBUTION),1)
	packaging/embed-sparkle.sh "$(APP)" "$(SIGN_ID)"
endif
	codesign --force --options runtime --identifier "$(BUNDLE_ID)" --sign "$(SIGN_ID)" "$(APP)"
	$(MAKE) verify

verify:
	plutil -lint "$(APP)/Contents/Info.plist"
	test "$$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$(APP)/Contents/Info.plist")" = "$(BUNDLE_ID)"
	for key in CFBundleName CFBundleDisplayName CFBundleExecutable CFBundleIconFile; do \
		test "$$(/usr/libexec/PlistBuddy -c "Print :$$key" "$(APP)/Contents/Info.plist")" = AmberBeak || exit 1; \
	done
	for key in CFBundleShortVersionString CFBundleVersion; do \
		test "$$(/usr/libexec/PlistBuddy -c "Print :$$key" "$(APP)/Contents/Info.plist")" = "$(VERSION)" || exit 1; \
	done
	test -s "$(RES)/AmberBeak.icns"
	test -s "$(RES)/LICENSE"
	codesign --verify --strict --verbose=2 "$(CLI)"
	codesign --verify --deep --strict --verbose=2 "$(APP)"
	"$(CLI)" --version | grep -Fx 'amberbeak $(VERSION)'
	test -x "$(BIN)"
	test -s "$(RES)/ThirdPartyNotices.txt"
	test -s "$(RES)/GeistMono-OFL.txt"

zip-app: bundle
	ditto -c -k --keepParent "$(APP)" "$(ZIP)"
	shasum -a 256 "$(ZIP)" >"$(ZIP).sha256"

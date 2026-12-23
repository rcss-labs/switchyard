# Builds Switchyard.app (release, ad-hoc signed) from the SwiftPM package.
#   make app                 build/Switchyard.app
#   make app VERSION=1.2.3   sets CFBundleShortVersionString and CFBundleVersion
#   make app ARCH=arm64      for that processor (arm64 or x86_64), not the one of this Mac
#   make run-fake            builds, then runs the app against the fake Core
#   make test | clean | help
# The pkg step copies yard and switchyard-core into Contents/Helpers and re-signs.
# The app finds yard in Contents/Helpers first, then on PATH, and runs without Helpers.

VERSION   ?= $(shell sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' ../../Cargo.toml)
ARCH      ?=
FOR_ARCH  := $(if $(ARCH),--arch $(ARCH))
BUNDLE_ID := com.rcsslabs.switchyard
MIN_OS    := $(shell sed -n 's/.*\.macOS(\.v\([0-9]*\)).*/\1.0/p' Package.swift)
BUILD     := build
APP       := $(BUILD)/Switchyard.app
BRANDING  := ../../branding

.PHONY: app test run-fake clean help ghostty

help:
	@sed -n '2,7p' Makefile | sed 's/^# \{0,1\}//'

app: $(BUILD)/Switchyard.icns ghostty
	swift build -c release $(FOR_ARCH) --product Switchyard
	mkdir -p "$(APP)/Contents/MacOS" "$(APP)/Contents/Resources/Licenses"
	cp "$$(swift build -c release $(FOR_ARCH) --show-bin-path)/Switchyard" "$(APP)/Contents/MacOS/Switchyard"
	install -m 0644 .ghostty/ghostty-LICENSE "$(APP)/Contents/Resources/Licenses/"
	cp "$(BUILD)/Switchyard.icns" "$(APP)/Contents/Resources/Switchyard.icns"
	cp "$(BRANDING)/switchyard-mark.svg" "$(APP)/Contents/Resources/switchyard-mark.svg"
	sed -e 's/@VERSION@/$(VERSION)/g' -e 's/@BUNDLE_ID@/$(BUNDLE_ID)/g' -e 's/@MIN_OS@/$(MIN_OS)/g' \
	    Resources/Info.plist.in > "$(APP)/Contents/Info.plist"
	plutil -lint "$(APP)/Contents/Info.plist"
	codesign --force --deep --sign - "$(APP)"
	codesign --verify --deep --strict "$(APP)"
	@echo "Built $(APP) (version $(VERSION), bundle id $(BUNDLE_ID))"

# Ghostty's terminal library, again when its script or a patch changed: needs Xcode and takes a few minutes.
ghostty:
	scripts/build-ghostty.sh --if-changed

$(BUILD)/Switchyard.icns: $(BRANDING)/switchyard-icon.svg $(BRANDING)/switchyard-favicon.svg scripts/make-icon.swift
	mkdir -p $(BUILD)
	swift scripts/make-icon.swift $(BRANDING)/switchyard-icon.svg $(BRANDING)/switchyard-favicon.svg $(BUILD)/Switchyard.iconset
	iconutil -c icns $(BUILD)/Switchyard.iconset -o $@

test: ghostty
	swift test

run-fake: app
	swift build --product FakeCore
	scripts/run-fake.sh "$(APP)"

# Removes SwiftPM build products. The build/ directory (the assembled app) can be deleted by hand.
clean:
	swift package clean

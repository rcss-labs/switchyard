# Homebrew cask template for the Switchyard macOS app.
#
# Copy into a tap as Casks/switchyard.rb at release time.
#
# RELEASE CHECKLIST: replace every line marked REPLACE. The placeholder sha256 is
# deliberately not a valid digest, so brew refuses to install an unfilled cask.
#   version: the release version without a leading "v", e.g. "0.1.0"
#   sha256:  shasum -a 256 Switchyard-<version>.pkg

cask "switchyard" do
  version "0.0.0" # REPLACE: release version
  sha256 "REPLACE_WITH_SHA256_OF_RELEASE_PKG" # REPLACE

  url "https://github.com/rcss-labs/switchyard/releases/download/v#{version}/Switchyard-#{version}.pkg"
  name "Switchyard"
  desc "Coordinate AI coding agents in tmux sessions"
  homepage "https://github.com/rcss-labs/switchyard"

  depends_on macos: ">= :sequoia"

  pkg "Switchyard-#{version}.pkg"

  uninstall launchctl: "com.rcsslabs.switchyard.core",
            pkgutil:   "com.rcsslabs.switchyard.pkg",
            delete:    "/Applications/Switchyard.app"
end

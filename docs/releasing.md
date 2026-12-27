# Releasing

Installed copies look at this repository's latest GitHub release every six hours and offer it to the owner ("Updates" in [api.md](api.md)). Publishing a release therefore reaches everyone who has Switchyard.

1. In a pull request, set the new version in `Cargo.toml` and `apps/gnome/Cargo.toml`, run `cargo check` in both workspaces so that the lock files follow, and check with `packaging/release/check-version.sh X.Y.Z`, which checks those two files. The Linux app (KDE) and the macOS package take their version from the root `Cargo.toml`. Text in `docs/releases/X.Y.Z.md` is put above the generated release notes, which the apps show under "What's New".
2. The checks of the pull request (`ci.yml`) run only the critical tests, in under five minutes: `scripts/test-critical.sh` and the Mac app's `apps/macos/scripts/test.sh --critical`. They are not the whole suite; step 4 is.
3. If the pull request changes `apps/macos/scripts/build-ghostty.sh` or its patches, then after the merge, before the tag, run `scripts/mac-runner.sh library` on the owner's Mac. It builds the Mac app's terminal library from the newest commit of `main` with that Mac's Xcode, which takes about 16 minutes. The Mac jobs of ours (`ci.yml`, `full.yml`, `packages.yml` and `release.yml`) run only on that Mac, so `scripts/mac-runner.sh install` (or `run`) has to keep it going, and `status` shows whether it does. No job of ours uses a GitHub Mac, and a job that finds the library missing fails at once and names this command.
4. Run the whole suite by hand on `main` and wait until it is green: `gh workflow run full.yml --ref main`, or Actions > full > Run workflow. It takes about 20 minutes and runs every Rust test (`cargo test --workspace`), the KDE and GNOME container tests, the Mac app's tests on the owner's Mac, and the update test of an installed copy (`packaging/release/test-update.sh`) on the Mac and on Ubuntu 24.04 and 26.04. That script installs Switchyard as root on a throwaway CI machine, so run it only through this workflow. `packages.yml`, also started by hand, builds and install-tests all five packages without publishing anything; it is optional.
5. Tag that commit on `main`: `git tag vX.Y.Z && git push origin vX.Y.Z`. Release tags cannot be moved or deleted.
6. The `release` workflow checks that the tag matches both `Cargo.toml` files and is on `main`. It builds the Mac package on the owner's Mac and four `.deb` packages (GNOME and KDE, amd64 and arm64), and install-tests each `.deb` in containers. It lists the five packages with their SHA-256 in `update.json`, signs that list, checks the signature with the key inside the app, and publishes everything in one step. The workflow runs none of the test suites: that is step 4. If anything fails, nothing is published: fix it and use the next version number.

The nightly workflows (`aws`, `calendar`, `databases`, `opencode`, `otel`, `servers`, `yumdrake`) test against real or stand-in services. They are not part of the release, but look at their latest runs before a release.

A version that turned out bad cannot be withdrawn from people who already have it, because older versions are refused. Publish a newer one.

## The signing key

`crates/update/release-key.pub` is built into every copy, and only packages listed under a signature by its private half are installed. The private half is the secret `UPDATE_SIGNING_KEY` of the GitHub environment `release`, which only `v*` tags can use. GitHub does not show it again, so the owner keeps a copy elsewhere.

- **Lost key:** installed copies cannot be updated any more; everyone has to install the next version by hand.
- **Leaked key:** whoever has it still needs to publish in this repository. Make a new pair, release a version with the new public key signed with the old one, then replace the secret.

A fork sets its own place and key at build time with `SWITCHYARD_UPDATE_URL` and `SWITCHYARD_UPDATE_PUBLIC_KEY`.

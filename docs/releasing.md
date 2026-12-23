# Releasing

Installed copies look at this repository's latest GitHub release every six hours and offer it to the owner ("Updates" in [api.md](api.md)). Publishing a release therefore reaches everyone who has Switchyard.

1. In a pull request, set the new version in `Cargo.toml` and `apps/gnome/Cargo.toml`, run `cargo check` in both workspaces so that the lock files follow, and check with `packaging/release/check-version.sh X.Y.Z`. The KDE and macOS apps take their version from there. Text in `docs/releases/X.Y.Z.md` is put above the generated release notes, which the apps show under "What's New".
2. If the pull request changes `apps/macos/scripts/build-ghostty.sh` or its patches, then after the merge, before the tag, run `scripts/mac-runner.sh library` on the owner's Mac. It builds the Mac app's terminal library from `main` with that Mac's Xcode. While the repository variable `MAC_RUNNER` is set the Mac package is built on the owner's Mac, which must be on for a release, and a job that finds the library missing fails at once and names this command.
3. Merge it, then tag that commit on `main`: `git tag vX.Y.Z && git push origin vX.Y.Z`. Release tags cannot be moved or deleted.
4. The `release` workflow builds and tests all five packages, lists them with their SHA-256 in `update.json`, signs that list and publishes everything in one step. If anything fails, nothing is published: fix it and use the next version number.

A version that turned out bad cannot be withdrawn from people who already have it, because older versions are refused. Publish a newer one.

## The signing key

`crates/update/release-key.pub` is built into every copy, and only packages listed under a signature by its private half are installed. The private half is the secret `UPDATE_SIGNING_KEY` of the GitHub environment `release`, which only `v*` tags can use. GitHub does not show it again, so the owner keeps a copy elsewhere.

- **Lost key:** installed copies cannot be updated any more; everyone has to install the next version by hand.
- **Leaked key:** whoever has it still needs to publish in this repository. Make a new pair, release a version with the new public key signed with the old one, then replace the secret.

A fork sets its own place and key at build time with `SWITCHYARD_UPDATE_URL` and `SWITCHYARD_UPDATE_PUBLIC_KEY`.

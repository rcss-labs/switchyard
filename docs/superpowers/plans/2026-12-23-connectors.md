# Connectors: implementation plan
**Spec and contract:** `docs/superpowers/specs/2026-12-23-connectors-design.md`, binding for every task.
**Global constraints:** test first; no real service, token, Keychain or `op` in tests; no token in any output.
**Review focus:** cancel during a check; a check that hangs; Core restart; a token replaced while a poll with the old one runs; deleting from each
store (Keychain with values in parts, Secret Service, KWallet); a redirect; two apps open at once.
- Task 1: Core, `crates/{proto,core,intake,secrets,yard}`, `docs/api.md`, `docs/slack.md`.
- Task 2: Mac app. Task 3: GNOME and KDE, same words and tests.
- Task 4: together against a real Core with a local stand-in for the services.

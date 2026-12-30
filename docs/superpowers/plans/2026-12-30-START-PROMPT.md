# Start prompt for 0.1.34

Copy what is below the line into a new agent that works in a clone of this repository, on the branch `plan/0.1.34`.

---

You are building version 0.1.34 of Switchyard in this repository: a Rust workspace (Core, `yard`, and more) with three apps, `apps/macos` (Swift), `apps/kde` (C++/QML) and `apps/gnome` (Rust/GTK). The design is done and approved. Your job is to build it, test it and prepare the release. You have no other context than these files, so read them first, in this order:

1. `docs/superpowers/plans/2026-12-30-0.1.34-plan.md`: the order of work, files, tests, and when each part is done
2. `docs/superpowers/specs/2026-12-30-yumdrake-everyone-design.md`
3. `docs/superpowers/specs/2026-12-30-jira-boards-design.md`
4. `docs/superpowers/specs/2026-12-30-routines-design.md`
5. `docs/superpowers/specs/2026-12-30-request.md`: my request in my own words; the designs count where they differ
6. `docs/releasing.md`, and of `docs/api.md` the sections you touch

The three features:

- **A. Yumdrake:** the Inbox can show failed runs of all users, not only mine. Where my request says Rundeck, I mean Yumdrake.
- **B. Jira boards:** I see chosen boards in Switchyard and drop a ticket on "Send to Agent", which moves it to In Progress and starts an agent on it.
- **C. Routines:** an agent starts on a schedule with a prompt, and may use the saved connections I chose for it.

How to work:

- Bring `plan/0.1.34` into `main` first with a pull request of its own (documents only), so that the feature branches have the plan. Then one branch and one pull request for each feature, in the order A, B, C.
- Before each feature, check that the plan still fits the code: it was written at commit `ee9b226c`. If something in a design turns out wrong or impossible, stop and tell me what you found and what you propose. Smaller things you decide yourself and list in the pull request.
- Write the tests first and see them fail for the right reason. For A they are ready as a patch (plan, A1).
- Build Core first, commit its contract, then the three apps. Work in parallel where the plan says parts do not touch each other, if you can run other agents. Have passwords and access (C2 to C4) reviewed by a second agent or by me before you build on them.
- Keep to the limits in the designs: the Jira part of the Inbox stays as it is, an ending agent never deletes a saved password, an agent can only propose a routine, and nothing promises more protection than there is.
- Test only against stand-ins, or a ticket, server or database that I name. Never against my real boards, tickets, servers or production.
- This repository is public. No real names, hosts, tickets, tokens or company details in code, tests, texts or pull requests.
- Never print or commit a secret. Ask me before anything destructive, such as a forced push or deleting a branch that is not merged.
- Say plainly what you tested, what you could not test and why, and which defaults you changed. Do not call something done that was not run.

Merge a pull request when its CI is green and its review has no open finding; for B and C only after I have answered your offer of the security review (plan, D1). When all three are merged and the whole suite on `main` is as the plan asks, tell me the result and ask me before you push the tag `v0.1.34`: a release cannot be taken back.

Begin with the documents, then tell me in a few lines how you will start with A, and start.

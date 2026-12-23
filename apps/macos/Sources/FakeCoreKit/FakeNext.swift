import Foundation
import SwitchyardKit

extension FakeCoreState {
    /// Invented data of 0.1.12 for pictures and hand trials: progress, ticket checks, what agents should know, files.
    public func enableNext(now: Date = Date()) {
        func ago(_ m: Double) -> Date { now.addingTimeInterval(-m * 60) }
        let infra = "/Users/me/IdeaProjects/infra"
        func set(_ id: String, _ progress: RunProgress) { _ = try? mutate(id) { $0.progress = progress } }
        set("s3", RunProgress(workingSince: ago(7), done: 2, total: 5, current: "Back off between tries", activity: "Edits retry.rs", hasList: true))
        set("s4", RunProgress(workingSince: ago(3), activity: "Runs cargo build", hasList: false))
        set("s15", RunProgress(workingSince: ago(74), done: 9, total: 16, current: "Move the subnets into the shared module", hasList: true))
        set("s1", RunProgress(done: 3, total: 6, current: "Decide how dev reads the old data", hasList: true))
        lock.withLock {
            progressEnabled = true; readyEnabled = true; teachEnabled = true; attachmentsEnabled = true
            settings.stepLists = true; settings.ticketCheck = true; settings.teachSuggestions = true

            let steps = [ProgressStep("Read the retry code", .done), ProgressStep("Write a test for a lost connection", .done),
                         ProgressStep("Back off between tries", .inProgress), ProgressStep("Run the whole suite", .pending),
                         ProgressStep("Open the pull request", .pending)]
            let review = [ProgressStep("Read the diff", .done), ProgressStep("Check the error paths", .inProgress)]
            lists["s3"] = SessionProgress(lists: [ProgressList(worker: "main", steps: steps), ProgressList(worker: "agent-1", role: "code-reviewer", steps: review)],
                                          activity: "Edits retry.rs")
            let long = (1...9).map { ProgressStep("Move part \($0) of the network", .done) }
                + [ProgressStep("Move the subnets into the shared module", .inProgress)]
                + (1...6).map { ProgressStep("Plan stack \($0)", .pending) }
            lists["s15"] = SessionProgress(lists: [ProgressList(worker: "main", steps: long)])

            checks["i6"] = TicketCheck(itemId: "i6", state: .ready,
                                       found: ["The repository is clear: the NAT gateway is defined in infra", "The goal is clear: an alarm before ports run out"],
                                       missing: ["At what number of ports it should alarm", "Who is told when it does"],
                                       question: "At how many used ports should the alarm go off, and which channel should it tell?",
                                       ask: ReadyAsk(whom: "Dana Levi", action: "comment"), checkedAt: ago(2))
            checks["i7"] = TicketCheck(itemId: "i7", state: .ready, found: ["The change is described", "The breaking part is named: the node group variables"])
            checks["i10"] = TicketCheck(itemId: "i10", state: .ready, found: ["The repository is clear"], missing: ["How to reproduce it"],
                                        question: "How can this be reproduced?", ask: ReadyAsk(whom: "Noa Cohen", blocked: "The token may not write comments on this repository."))

            teach[infra] = TeachList(project: infra, lookedAt: ago(60), notes: ["CLAUDE.md is 212 lines. Long files are followed less well."], entries: [
                TeachEntry(id: "e1", said: "Run terraform fmt before you commit", conversations: 5, line: "Run `terraform fmt` before every commit."),
                TeachEntry(id: "e2", said: "Never apply from here, the pipeline does that", conversations: 3, line: "Do not run `terraform apply`; the pipeline applies."),
                TeachEntry(id: "e3", said: "Put the ticket number in the branch name", conversations: 2, line: "Branch names start with the ticket key.",
                           state: .pullRequest, pullUrl: "https://github.com/acme/infra/pull/241"),
                TeachEntry(id: "e4", said: "Use eu-central-1 for anything new", conversations: 2, line: "New resources go to eu-central-1.", state: .merged),
            ])
        }
    }
}

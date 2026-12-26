import Foundation
import SwitchyardKit

/// One agent for each thing the orange dropdown can show, for the demo and the pictures (FakeCore --direct --questions).
extension FakeCoreState {
    public func enableQuestions(now: Date = Date()) {
        func add(_ id: String, _ name: String, agent: AgentKind = .claude, terminal: TerminalStatus = .live, question: Question? = nil, last: String? = nil) {
            let session = Session(id: id, name: name, agent: agent, workspaceKind: .scratch, path: "~/switchyard/scratch/\(id)",
                                  state: .waitingOnMe, waitingReason: question?.kind.isDialog == true ? .terminal : .question,
                                  createdAt: now.addingTimeInterval(-3600), terminal: terminal, lastMessage: last, lastEventAt: now)
            var waiting = session
            waiting.question = question
            upsert(waiting)
        }
        func permission(_ id: String, _ title: String, _ text: String, _ detail: String, from: String? = nil, position: Int = 1, count: Int = 1) -> Question {
            Question(id: id, kind: .permission, title: title, text: text, detail: detail, yesNo: true, from: from, position: position, count: count,
                     brief: !detail.contains("\n") && detail.count <= 80)
        }
        add("q-command", "Create the dev DocumentDB cluster", question: permission(
            "qc", "Wants to run a command", "Create the DocumentDB cluster in the dev account",
            "aws docdb create-db-cluster --db-cluster-identifier dev-docdb --engine docdb --profile dev --region eu-west-1"))
        add("q-edit", "Raise the node group size", question: permission(
            "qe", "Wants to edit a file", "Wants to edit a file", "/Users/me/IdeaProjects/infra/envs/dev/eks.tf"))
        let database = ChoiceQuestion(question: "Which database should the dev environment use?", header: "Database", options: [
            .init(label: "DocumentDB", description: "Managed, the same API as today"),
            .init(label: "MongoDB Atlas", description: "Managed by MongoDB, needs a new account"),
            .init(label: "Keep the EC2 instance", description: "Nothing moves"),
        ])
        add("q-choice", "Move dev Mongo", question: Question(id: "q1c", kind: .choice, title: database.question, text: database.question, questions: [database]))
        let region = ChoiceQuestion(question: "Which region should the cluster be in?", header: "Region", options: [
            .init(label: "eu-west-1", description: "Where the rest of dev runs"), .init(label: "eu-central-1", description: "Nearer to the team"),
        ])
        let extras = ChoiceQuestion(question: "What should be added with it?", header: "Extras", multi: true, options: [
            .init(label: "CloudWatch alarms", description: "CPU, memory and connections"),
            .init(label: "Daily backups", description: "Kept for 7 days"), .init(label: "Audit logs"),
        ])
        add("q-choices", "Set up the cluster", question: Question(id: "q2c", kind: .choice, title: region.question, text: region.question, questions: [region, extras]))
        add("q-plan", "Rotate the Jenkins certificates", question: Question(id: "qp", kind: .plan, title: "Has a plan for you", text: """
        1. Build the agent images with the new CA bundle, tagged 2026-12.
        2. Point one pod template at the new image and run the smoke job.
        3. Switch the other templates, one at a time.
        4. Remove the old certificate from the bundle after a week.

        Nothing is changed in prod before step 3, and each step can be undone by pointing the template back.
        """))
        add("q-message", "Add the NAT gateway alarm", question: Question(id: "qm", kind: .message, title: "Should I apply it to the dev account now?", text: """
        I added the alarm to modules/network/alarms.tf. It fires when ErrorPortAllocation is above 0 for five minutes, and sends to the on-call SNS topic.

        terraform validate passes. Should I apply it to the dev account now?
        """, yesNo: true))
        add("q-finished", "Tag the EBS volumes", last: """
        All 41 volumes in the dev account have the Owner and Env tags now.

        Two snapshots had no volume any more; I listed them in notes/orphans.md and left them alone.
        """)
        let script = (1...14).map { "aws s3 sync ./build/site-\($0) s3://acme-static-\($0).example.com --delete --cache-control max-age=300 --profile dev --region eu-west-1" }.joined(separator: " && \\\n")
        add("q-long", "Publish every static site", question: permission("ql", "Wants to run a command", "Publish all fourteen sites", script))
        add("q-many", "Check the module docs", question: permission(
            "q13", "Wants to use WebFetch", "Read the provider's changelog", #"{"url": "https://registry.terraform.io/providers/hashicorp/aws/latest/docs"}"#,
            from: "Explore", count: 3))
        add("q-failed", "Restart the staging runner", question: permission(
            "qf", "Wants to run a command", "Restart the runner", "kubectl -n ci rollout restart deploy/runner"))
        add("q-elsewhere", "Open in another window", agent: .codex, terminal: .elsewhere, question: permission(
            "qw", "Wants to run a command", "List the clusters", "aws eks list-clusters --profile dev --region eu-west-1"))
        // Codex: its dialog comes late (the fake yard), and only then is the answer typed.
        var codex = permission("qx", "Wants to run a command", "List the buckets", "aws s3 ls --profile dev")
        codex.dialog = "esc to cancel"
        add("q-codex", "List the buckets", agent: .codex, question: codex)
        failingAnswers = ["q-failed"]
    }
}

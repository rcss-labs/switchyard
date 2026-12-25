import Foundation
import SwitchyardKit

/// Invented tickets, pull requests and conversations, laid out as Core lays real ones out
/// (docs/superpowers/specs/2026-12-23-readable-inbox-design.md).
public enum InboxSamples {
    /// Items written to files as Core answers them (`*.json`), to look at real output in the app. Their ids are
    /// taken from the file names, so that several states of one item can be shown side by side.
    public static func load(folder: String) throws -> [SourceItem] {
        try FileManager.default.contentsOfDirectory(atPath: folder).filter { $0.hasSuffix(".json") }.sorted().map { name in
            var item = try CoreJSON.decoder.decode(SourceItem.self, from: Data(contentsOf: URL(fileURLWithPath: folder).appending(path: name)))
            item.id = "sample-" + name.dropLast(5)
            return item
        }
    }

    /// A run of the owner's that failed, as the Inbox gets it from Yumdrake.
    public static func yumdrake(now: Date) -> SourceItem {
        let failed = [ItemLink("tasks keep stopping, exit code 1", key: "roll-backends / orders"), ItemLink("missing variable PAYMENTS_URL")]
        let detail = ItemDetail(
            typeLabel: "Deploy",
            subtitle: "Run 4812 · started by you on the web · version 1.4.2",
            chips: [ItemChip("Failed, 3 of 4", .bad)],
            facts: [ItemFact("Run", "4812"), ItemFact("Environment", "staging"), ItemFact("Versions", "1.4.2"), ItemFact("Started by", "Web")],
            sections: [ItemSection("What failed", links: failed)])
        return SourceItem(id: "i13", source: .yumdrake, externalId: "yum.acme.example/7/4812", url: "https://yum.acme.example/runs/4812",
                          title: "Deploy backends, staging", body: "", status: "failed", updatedAt: now.addingTimeInterval(-25 * 60), detail: detail)
    }

    /// A firing alarm, as Core lists one.
    public static func awsAlarm(now: Date) -> SourceItem {
        let detail = ItemDetail(typeLabel: "Alarm", chips: [ItemChip("Alarm", .bad)],
                                facts: [ItemFact("Account", "production"), ItemFact("Region", "eu-west-1"),
                                        ItemFact("Description", "More than five in a hundred requests to the orders service answered with a 5xx for three minutes in a row."),
                                        ItemFact("Rule", "ALARM(\"orders-latency-p99-high-in-the-primary-region\") OR ALARM(\"orders-unhealthy-hosts\")"),
                                        ItemFact("Since", "2026-12-25 13:58 UTC")])
        return SourceItem(id: "i14", source: .aws, externalId: "arn:aws:cloudwatch:eu-west-1:111111111111:alarm:orders-5xx-rate",
                          url: "https://eu-west-1.console.aws.amazon.com/cloudwatch/home?region=eu-west-1#alarmsV2:alarm/orders-5xx-rate",
                          title: "orders-5xx-rate", body: "production · eu-west-1\n\nThreshold crossed: 3 datapoints were greater than 5.0",
                          status: "ALARM", updatedAt: now.addingTimeInterval(-7 * 60), detail: detail)
    }

    /// An unusual cost, as Core lists one.
    public static func awsCost(now: Date) -> SourceItem {
        let detail = ItemDetail(typeLabel: "Cost", chips: [ItemChip("$42.10", .attention)],
                                facts: [ItemFact("Account", "production"), ItemFact("Service", "Amazon EC2"), ItemFact("Region", "eu-central-1")])
        return SourceItem(id: "i15", source: .aws, externalId: "cost/111111111111/3f1c2a9e-made-up",
                          url: "https://console.aws.amazon.com/cost-management/home#/anomaly-detection",
                          title: "Amazon EC2 costs more than usual", body: "production · eu-central-1 · since 23 December",
                          status: "open", updatedAt: now.addingTimeInterval(-3 * 3600), detail: detail)
    }

    public static func jira(now: Date) -> (body: String, detail: ItemDetail) {
        func ago(_ h: Double) -> Date { now.addingTimeInterval(-h * 3600) }
        let description = """
        We ran out of ports on the **NAT gateway** in `eu-west-1` last Tuesday. Builds failed for 40 minutes before anybody noticed, \
        and the only signal was a wall of `connection timed out` in the Jenkins logs.

        ## What happened

        1. The nightly image rebuild started 60 jobs at once.
        2. Each job opened several hundred connections to the package mirror.
        3. The gateway reached its limit of 55,000 connections to one destination.
           - `ErrorPortAllocation` rose from 0 to 1,900 a minute.
           - Nobody was paged, because we have no alarm on it.

        > **Warning**
        > Do not raise the job limit again before the alarm is in place.

        ## What to build

        A CloudWatch alarm for every NAT gateway, created by the network module so that new gateways get it too.

        | Metric | Threshold | Period | Who is told |
        |:--|:--|:-:|:--|
        | `ErrorPortAllocation` | more than 0 | 5 min | #platform-alerts |
        | `ActiveConnectionCount` | over 45,000 | 5 min | #platform-alerts |
        | `PacketsDropCount` | over 1,000 | 15 min | the on-call engineer |

        ```hcl
        resource "aws_cloudwatch_metric_alarm" "nat_ports" {
          alarm_name          = "${var.name}-nat-port-allocation"
          metric_name         = "ErrorPortAllocation"
          namespace           = "AWS/NATGateway"
          comparison_operator = "GreaterThanThreshold"
          threshold           = 0
        }
        ```

        See the [NAT gateway metrics](https://docs.aws.amazon.com/vpc/latest/userguide/metrics-dimensions-nat-gateway.html) page. \
        ~~A dashboard is enough~~ We agreed in the review that a dashboard is **not** enough.
        """
        let acceptance = """
        - [x] The alarms are in the network module, not in one stack
        - [ ] Every existing gateway has them after one apply
        - [ ] A test alarm reaches `#platform-alerts`
          - with the gateway's name in the message
          - and a link to the runbook
        - [ ] The runbook says what to do first
        """
        let detail = ItemDetail(
            typeLabel: "Task",
            chips: [ItemChip("To Do"), ItemChip("High", .attention), ItemChip("Sprint 48", .info), ItemChip("networking"), ItemChip("on-call")],
            facts: [ItemFact("Assignee", "Sam Example"), ItemFact("Reporter", "Dana Levi"), ItemFact("Parent", "DO-4700 Alarms we are missing"),
                    ItemFact("Due", "8 Jan 2027"), ItemFact("Components", "network, monitoring"), ItemFact("Fix version", "2027.1"),
                    ItemFact("Created", "18 Dec 2026"), ItemFact("Updated", "23 Dec 2026")],
            sections: [
                ItemSection("Description", markdown: description),
                ItemSection("Acceptance criteria", markdown: acceptance),
                ItemSection("Subtasks", count: "1/3", links: [
                    ItemLink("Add the alarms to the network module", key: "DO-4756", chip: ItemChip("Done", .good), url: "https://acme.atlassian.net/browse/DO-4756"),
                    ItemLink("Route the alarm to the on-call rotation", key: "DO-4757", chip: ItemChip("In Progress", .info), url: "https://acme.atlassian.net/browse/DO-4757"),
                    ItemLink("Write the runbook", key: "DO-4758", chip: ItemChip("To Do"), url: "https://acme.atlassian.net/browse/DO-4758"),
                ]),
                ItemSection("Linked issues", links: [
                    ItemLink("Raise the limit of parallel image builds", key: "blocks DO-4730", chip: ItemChip("Blocked", .bad), url: "https://acme.atlassian.net/browse/DO-4730"),
                    ItemLink("Builds time out on the package mirror", key: "relates to DO-4719", chip: ItemChip("Done", .good), url: "https://acme.atlassian.net/browse/DO-4719"),
                ]),
                ItemSection("Attachments", count: "2", links: [
                    ItemLink("port-allocation-graph.png", key: "214 KB", url: "https://acme.atlassian.net/secure/attachment/1001/port-allocation-graph.png"),
                    ItemLink("flow-log-sample.csv", key: "1.8 MB", url: "https://acme.atlassian.net/secure/attachment/1002/flow-log-sample.csv"),
                ]),
                ItemSection("Comments", count: "23", comments: [
                    ItemComment("Dana Levi", "I pulled the flow logs. **81%** of the connections went to the mirror, so a VPC endpoint would help as well. Separate ticket?", at: ago(50)),
                    ItemComment("Noa Cohen", "כן, כדאי לפתוח כרטיס נפרד. קודם ההתראה, ואחר כך נטפל ב־VPC endpoint.", at: ago(27)),
                    ItemComment("Dana Levi", "Agreed. Sam, can you take the alarm this week?\n\n> The nightly rebuild is back on Monday.\n\nPlease use the thresholds in the table.", at: ago(3)),
                ], note: "20 older comments are in Jira"),
            ],
            fetchedAt: now,
            actions: [
                ItemAction("status", "Status", .choice, options: [
                    ActionOption("11", "To Do"), ActionOption("21", "In Progress"), ActionOption("31", "In Review"), ActionOption("41", "Done"),
                    ActionOption("51", "Released", url: "https://acme.atlassian.net/browse/DO-4750"),
                ]),
                ItemAction("assign", "Assign", .person, options: [ActionOption("me", "Assign to me"), ActionOption("nobody", "Nobody")]),
                ItemAction("comment", "Comment", .text),
            ])
        return (description, detail)
    }

    public static func pullRequest(now: Date) -> (body: String, detail: ItemDetail) {
        func ago(_ h: Double) -> Date { now.addingTimeInterval(-h * 3600) }
        let description = """
        Moves the clusters to **terraform-aws-eks 20.x**. This is a *breaking change* for the node groups.

        ### What changes

        - `node_groups` is now `eks_managed_node_groups`
        - Access is given with access entries instead of the `aws-auth` map
        - The minimum AWS provider is **5.83**

        ```diff
        -  node_groups = var.node_groups
        +  eks_managed_node_groups = var.node_groups
        +  authentication_mode     = "API_AND_CONFIG_MAP"
        ```

        ### Plan summary

        | Stack | Add | Change | Destroy |
        |:--|--:|--:|--:|
        | dev | 14 | 6 | 3 |
        | staging | 14 | 6 | 3 |
        | prod | 14 | 8 | 3 |

        - [x] `terraform validate`
        - [x] Applied to the sandbox account
        - [ ] Runbook updated
        """
        let detail = ItemDetail(
            typeLabel: "Pull request",
            subtitle: "dana-levi wants to merge chore/eks-20 into main",
            chips: [ItemChip("Review requested", .attention), ItemChip("Checks failing", .bad), ItemChip("Changes requested", .bad), ItemChip("terraform")],
            facts: [ItemFact("Changes", "6 files, +120 -34"), ItemFact("Milestone", "Q1 upgrades"), ItemFact("Updated", "45 minutes ago")],
            sections: [
                ItemSection("Checks", count: "7/8 passed", links: [
                    ItemLink("plan / prod", key: "Terraform", chip: ItemChip("failed", .bad), url: "https://github.com/acme/infra/actions/runs/9001"),
                    ItemLink("plan / staging", key: "Terraform", chip: ItemChip("running", .info), url: "https://github.com/acme/infra/actions/runs/9002"),
                ]),
                ItemSection("Description", markdown: description),
                ItemSection("Reviews and comments", count: "4", comments: [
                    ItemComment("noa-cohen", "The plan for prod replaces the node group. Can we do it with `create_before_destroy`?", at: ago(20), chip: ItemChip("Changes requested", .bad)),
                    ItemComment("noa-cohen", "This drops the old launch template at once:\n\n```hcl\nuse_custom_launch_template = false\n```", at: ago(20), place: "modules/eks/main.tf, line 41"),
                    ItemComment("dana-levi", "Good catch. Pushed a fix, the plan is running again.", at: ago(2)),
                    ItemComment("ci-bot", "Plan for **staging** is ready: 14 to add, 6 to change, 3 to destroy.", at: ago(1), chip: ItemChip("Commented")),
                ], note: "8 older comments are on GitHub"),
            ],
            fetchedAt: now,
            actions: [ItemAction("approve", "Approve", .optionalText), ItemAction("request_changes", "Request changes", .text),
                      ItemAction("comment", "Comment", .text)])
        return (description, detail)
    }

    public static func issue(now: Date) -> (body: String, detail: ItemDetail) {
        let description = """
        The intake poller stops retrying after the first `429`.

        **Steps**

        1. Set the poll interval to 30 seconds.
        2. Run two pollers with the same token.
        3. Watch the log.

        **Expected:** it waits for `Retry-After` and tries again.
        """
        let detail = ItemDetail(
            typeLabel: "Issue",
            chips: [ItemChip("Open", .info), ItemChip("bug", .bad), ItemChip("good first issue")],
            facts: [ItemFact("Assignees", "sam-example"), ItemFact("Milestone", "0.3"), ItemFact("Opened by", "noa-cohen")],
            sections: [
                ItemSection("Description", markdown: description),
                ItemSection("Comments", count: "1", comments: [
                    ItemComment("sam-example", "I can reproduce it. The header is read as milliseconds.", at: now.addingTimeInterval(-7200)),
                ]),
            ],
            fetchedAt: now,
            actions: [ItemAction("assign_me", "Assign me", .none), ItemAction("close", "Close issue", .none), ItemAction("comment", "Comment", .text)])
        return (description, detail)
    }

    static let slackActions = [ItemAction("reply", "Reply in thread", .text), ItemAction("done", "Done", .none)]

    static let conversation: [(String, Double, String, Bool)] = [
        ("Noa Cohen", 260, "The staging certificate expires on **Monday**. Did the renewal job run?", false),
        ("Dana Levi", 250, "It ran and failed: the DNS challenge record is still the old zone.", false),
        ("Noa Cohen", 241, "אפשר שמישהו יבדוק את זה לפני סוף השבוע? אני לא אהיה זמינה.", false),
        ("Dana Levi", 238, "@Sam can you look? The job is `cert-renew` in Jenkins, the fix is probably the zone id in `dns.tf`.\n\nTicket: [DO-4790](https://acme.atlassian.net/browse/DO-4790)", true),
        ("Sam Example", 230, "On it.", false),
    ]

    /// A Slack item in one of its three states.
    public static func slack(_ state: DigestState, now: Date) -> (title: String, body: String, detail: ItemDetail) {
        let messages = conversation.map { ItemComment($0.0, $0.2, at: now.addingTimeInterval(-$0.1 * 60), marked: $0.3) }
        let facts = [ItemFact("Channel", "#platform"), ItemFact("From", "Dana Levi"), ItemFact("Sent", "today, 09:12")]
        let marked = conversation.first { $0.3 }?.2 ?? ""
        // While there is no summary, the message is the title, without Markdown signs.
        let title = "@Sam can you look? The job is cert-renew in Jenkins, the fix is probably the zone id…"
        let asked = "Fix the renewal of the staging certificate **before Monday**. The job `cert-renew` fails because the DNS challenge record points at the old zone."
        let context = """
        - The certificate expires on Monday.
        - The renewal job ran and failed; nobody has changed `dns.tf` since the zone moved.
        - Noa is away from Friday, so she cannot check it.

        **Open:** whether production uses the same zone id.
        """
        switch state {
        case .ready:
            let detail = ItemDetail(
                typeLabel: "Message", facts: facts,
                sections: [
                    ItemSection("What is asked", markdown: asked),
                    ItemSection("Context", markdown: context),
                    ItemSection("Links", links: [ItemLink("Staging certificate expires Monday", key: "DO-4790", url: "https://acme.atlassian.net/browse/DO-4790")]),
                    ItemSection("Original conversation", count: "\(messages.count)", collapsed: true, comments: messages),
                ],
                digest: Digest(.ready), fetchedAt: now, actions: slackActions)
            return ("Renew the staging certificate before Monday", "## What is asked\n\n\(asked)\n\n## Context\n\n\(context)", detail)
        case .working:
            let detail = ItemDetail(typeLabel: "Message", facts: facts,
                                    sections: [ItemSection("Original conversation", count: "\(messages.count)", comments: messages)],
                                    digest: Digest(.working), fetchedAt: now, actions: slackActions)
            return (title, marked, detail)
        case .failed:
            let detail = ItemDetail(typeLabel: "Message", facts: facts,
                                    sections: [ItemSection("Original conversation", count: "\(messages.count)", comments: messages)],
                                    digest: Digest(.failed, problem: "Claude Code did not answer in 90 seconds."), fetchedAt: now, actions: slackActions)
            return (title, marked, detail)
        }
    }
}

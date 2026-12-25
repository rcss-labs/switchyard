//! Invented tickets, pull requests and conversations, laid out as Core lays real ones out
//! (docs/superpowers/specs/2026-12-23-readable-inbox-design.md).

use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};
use switchyard_proto::{ItemDetail, SourceItem, SourceKind};

fn ago(hours: i64) -> DateTime<Utc> {
    Utc::now() - Duration::hours(hours)
}

fn detail(value: Value) -> ItemDetail {
    serde_json::from_value(value).expect("sample detail")
}

fn chip(text: &str, tone: &str) -> Value {
    json!({"text": text, "tone": tone})
}

fn fact(label: &str, text: &str) -> Value {
    json!({"label": label, "text": text})
}

fn link(key: Option<&str>, title: &str, state: Option<(&str, &str)>, url: &str) -> Value {
    json!({"key": key, "title": title, "url": url,
           "chip": state.map(|(text, tone)| chip(text, tone))})
}

fn comment(author: &str, at: DateTime<Utc>, markdown: &str) -> Value {
    json!({"author": author, "at": at, "markdown": markdown})
}

const JIRA_DESCRIPTION: &str = r##"We ran out of ports on the **NAT gateway** in `eu-west-1` last Tuesday. Builds failed for 40 minutes before anybody noticed, and the only signal was a wall of `connection timed out` in the Jenkins logs.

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

See the [NAT gateway metrics](https://docs.aws.amazon.com/vpc/latest/userguide/metrics-dimensions-nat-gateway.html) page. ~~A dashboard is enough~~ We agreed in the review that a dashboard is **not** enough."##;

const JIRA_ACCEPTANCE: &str = r##"- [x] The alarms are in the network module, not in one stack
- [ ] Every existing gateway has them after one apply
- [ ] A test alarm reaches `#platform-alerts`
  - with the gateway's name in the message
  - and a link to the runbook
- [ ] The runbook says what to do first"##;

fn jira() -> (String, ItemDetail) {
    let issue = |n: u32| format!("https://acme.atlassian.net/browse/DO-{n}");
    let file =
        |id: u32, name: &str| format!("https://acme.atlassian.net/secure/attachment/{id}/{name}");
    let detail = detail(json!({
        "type_label": "Task",
        "chips": [chip("To Do", "neutral"), chip("High", "attention"), chip("Sprint 48", "info"),
                  chip("networking", "neutral"), chip("on-call", "neutral")],
        "facts": [fact("Assignee", "Sam Example"), fact("Reporter", "Dana Levi"),
                  fact("Parent", "DO-4700 Alarms we are missing"), fact("Due", "8 Jan 2027"),
                  fact("Components", "network, monitoring"), fact("Fix version", "2027.1"),
                  fact("Created", "18 Dec 2026"), fact("Updated", "23 Dec 2026")],
        "sections": [
            {"title": "Description", "markdown": JIRA_DESCRIPTION},
            {"title": "Acceptance criteria", "markdown": JIRA_ACCEPTANCE},
            {"title": "Subtasks", "count": "1/3", "links": [
                link(Some("DO-4756"), "Add the alarms to the network module", Some(("Done", "good")), &issue(4756)),
                link(Some("DO-4757"), "Route the alarm to the on-call rotation", Some(("In Progress", "info")), &issue(4757)),
                link(Some("DO-4758"), "Write the runbook", Some(("To Do", "neutral")), &issue(4758)),
            ]},
            {"title": "Linked issues", "links": [
                link(Some("blocks DO-4730"), "Raise the limit of parallel image builds", Some(("Blocked", "bad")), &issue(4730)),
                link(Some("relates to DO-4719"), "Builds time out on the package mirror", Some(("Done", "good")), &issue(4719)),
            ]},
            {"title": "Attachments", "count": "2", "links": [
                link(None, "port-allocation-graph.png", Some(("214 KB", "neutral")), &file(1001, "port-allocation-graph.png")),
                link(None, "flow-log-sample.csv", Some(("1.8 MB", "neutral")), &file(1002, "flow-log-sample.csv")),
            ]},
            {"title": "Comments", "count": "23", "comments": [
                comment("Dana Levi", ago(50), "I pulled the flow logs. **81%** of the connections went to the mirror, so a VPC endpoint would help as well. Separate ticket?"),
                comment("Noa Cohen", ago(27), "כן, כדאי לפתוח כרטיס נפרד. קודם ההתראה, ואחר כך נטפל ב־VPC endpoint."),
                comment("Dana Levi", ago(3), "Agreed. Sam, can you take the alarm this week?\n\n> The nightly rebuild is back on Monday.\n\nPlease use the thresholds in the table."),
            ], "note": "20 older comments are in Jira"},
        ],
        "fetched_at": Utc::now(),
    }));
    let body = format!(
        "We ran out of ports on the NAT gateway last week. Add a CloudWatch alarm.\n\n{JIRA_DESCRIPTION}"
    );
    (body, detail)
}

const PR_DESCRIPTION: &str = r##"Moves the clusters to **terraform-aws-eks 20.x**. This is a *breaking change* for the node groups.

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
- [ ] Runbook updated"##;

fn pull_request() -> (String, ItemDetail) {
    let run = |n: u32| format!("https://github.com/acme/infra/actions/runs/{n}");
    let detail = detail(json!({
        "type_label": "Pull request",
        "subtitle": "dana-levi wants to merge chore/eks-20 into main",
        "chips": [chip("Review requested", "attention"), chip("Checks failing", "bad"),
                  chip("Changes requested", "bad"), chip("terraform", "neutral")],
        "facts": [fact("Changes", "6 files, +120 -34"), fact("Milestone", "Q1 upgrades"),
                  fact("Updated", "23 Dec 2026")],
        "sections": [
            {"title": "Checks", "count": "7/8 passed", "links": [
                link(Some("Terraform"), "plan / prod", Some(("Failed", "bad")), &run(9001)),
                link(Some("Terraform"), "plan / staging", Some(("Running", "info")), &run(9002)),
            ]},
            {"title": "Description", "markdown": PR_DESCRIPTION},
            {"title": "Reviews and comments", "count": "12", "comments": [
                {"author": "noa-cohen", "at": ago(20), "chip": chip("Changes requested", "bad"),
                 "markdown": "The plan for prod replaces the node group. Can we do it with `create_before_destroy`?"},
                {"author": "noa-cohen", "at": ago(20), "place": "modules/eks/main.tf, line 41",
                 "markdown": "This drops the old launch template at once:\n\n```hcl\nuse_custom_launch_template = false\n```"},
                comment("dana-levi", ago(2), "Good catch. Pushed a fix, the plan is running again."),
                {"author": "maya-katz", "at": ago(1), "chip": chip("Approved", "good"), "markdown": ""},
            ], "note": "8 older comments are on GitHub"},
        ],
        "fetched_at": Utc::now(),
    }));
    (PR_DESCRIPTION.into(), detail)
}

const ISSUE_DESCRIPTION: &str = r##"The intake poller stops retrying after the first `429`.

**Steps**

1. Set the poll interval to 30 seconds.
2. Run two pollers with the same token.
3. Watch the log.

**Expected:** it waits for `Retry-After` and tries again."##;

fn issue() -> (String, ItemDetail) {
    let detail = detail(json!({
        "type_label": "Issue",
        "chips": [chip("Open", "info"), chip("bug", "neutral"), chip("good first issue", "neutral")],
        "facts": [fact("Assignees", "sam-example"), fact("Milestone", "0.3"), fact("Opened by", "noa-cohen")],
        "sections": [
            {"title": "Description", "markdown": ISSUE_DESCRIPTION},
            {"title": "Comments", "count": "1", "comments": [
                comment("sam-example", ago(2), "I can reproduce it. The header is read as milliseconds."),
            ]},
        ],
        "fetched_at": Utc::now(),
    }));
    (ISSUE_DESCRIPTION.into(), detail)
}

const ASKED: &str = "Fix the renewal of the staging certificate **before Monday**. The job `cert-renew` fails because the DNS challenge record points at the old zone.";
const CONTEXT: &str = "- The certificate expires on Monday.\n- The renewal job ran and failed; nobody has changed `dns.tf` since the zone moved.\n- Noa is away from Friday, so she cannot check it.\n\n**Open:** whether production uses the same zone id.";
const MARKED: &str = "@Sam can you look? The job is `cert-renew` in Jenkins, the fix is probably the zone id in `dns.tf`.\n\nTicket: [DO-4790](https://acme.atlassian.net/browse/DO-4790)";

fn conversation() -> Value {
    let at = |minutes: i64| Utc::now() - Duration::minutes(minutes);
    json!([
        comment("Noa Cohen", at(260), "The staging certificate expires on **Monday**. Did the renewal job run?"),
        comment("Dana Levi", at(250), "It ran and failed: the DNS challenge record is still the old zone."),
        comment("Noa Cohen", at(241), "אפשר שמישהו יבדוק את זה לפני סוף השבוע? אני לא אהיה זמינה."),
        {"author": "Dana Levi", "at": at(238), "markdown": MARKED, "marked": true},
        comment("Sam Example", at(230), "On it."),
    ])
}

/// The layout of a Slack item whose summary is `state`: "working", "ready" or "failed".
pub fn slack_detail(state: &str) -> ItemDetail {
    let ready = state == "ready";
    let original = json!({"title": "Original conversation", "count": "5", "collapsed": ready,
                          "comments": conversation()});
    let sections = if ready {
        json!([
            {"title": "What is asked", "markdown": ASKED},
            {"title": "Context", "markdown": CONTEXT},
            {"title": "Links", "links": [
                link(Some("DO-4790"), "Staging certificate expires Monday", None, "https://acme.atlassian.net/browse/DO-4790"),
            ]},
            original,
        ])
    } else {
        json!([original])
    };
    let problem = (state == "failed").then_some("Claude Code: did not answer within 90 seconds");
    detail(json!({
        "type_label": "Message",
        "facts": [fact("Channel", "#platform"), fact("From", "Dana Levi"), fact("Sent", "23 Dec 2026, 09:12")],
        "sections": sections,
        "digest": {"state": state, "problem": problem},
        "fetched_at": Utc::now(),
    }))
}

fn slack(state: &str) -> (String, ItemDetail) {
    let body = if state == "ready" {
        format!("## What is asked\n\n{ASKED}\n\n## Context\n\n{CONTEXT}")
    } else {
        MARKED.into()
    };
    (body, slack_detail(state))
}

/// A deploy that failed, as Core lays a run out: plain text, no actions.
fn run() -> (String, ItemDetail) {
    let detail = detail(json!({
        "type_label": "Deploy",
        "chips": [chip("Failed, 3 of 4", "bad")],
        "facts": [
            fact("Run", "4812"), fact("Environment", "staging"), fact("Versions", "1.4.2"),
            fact("Started by", "web"), fact("Started", "25 Dec 2026, 13:58"),
            fact("Finished", "25 Dec 2026, 14:05"),
        ],
        "sections": [{"title": "What failed", "links": [
            {"key": "roll-backends / orders", "title": "tasks keep stopping"},
            {"title": "exit code 1"},
        ]}],
        "fetched_at": Utc::now(),
    }));
    (String::new(), detail)
}

/// Lays out the sample items that have a source worth showing.
pub(super) fn lay_out(items: &mut [SourceItem]) {
    for item in items {
        let (body, detail) = match (item.id.as_str(), item.source) {
            ("item-do-4710", _) => jira(),
            ("item-gh-240", _) => pull_request(),
            ("item-gh-231", _) => issue(),
            ("item-sl-1", _) => slack("ready"),
            ("item-sl-2", _) => slack("working"),
            ("item-sl-3", SourceKind::Slack) => slack("failed"),
            ("item-yd-4812", _) => run(),
            _ => continue,
        };
        item.body = body;
        item.detail = Some(detail);
    }
}

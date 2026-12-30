// The invented Inbox of the fake Core: a Jira ticket, a pull request, an issue and Slack in its three states, laid out
// as Core lays them out (crates/proto/src/model.rs, ItemDetail).
#include <QFile>
#include <QDateTime>
#include <QJsonArray>
#include <QJsonDocument>

#include "fakedaemon.h"

using namespace sy;

namespace {

QJsonObject object(const char *json)
{
    QJsonParseError error;
    const auto document = QJsonDocument::fromJson(json, &error);
    if (error.error != QJsonParseError::NoError) qFatal("sample: %s at %d", qPrintable(error.errorString()), error.offset);
    return document.object();
}

QString description(const QJsonObject &detail)
{
    for (const auto &s : detail.value("sections").toArray())
        if (s.toObject().value("title") == QLatin1String("Description")) return s.toObject().value("markdown").toString();
    return {};
}

const char *const kTicket = R"json({
"type_label":"Story",
"chips":[{"text":"In Progress","tone":"info"},{"text":"High","tone":"neutral"},{"text":"Sprint 31","tone":"neutral"},{"text":"terraform","tone":"neutral"}],
"facts":[{"label":"Assignee","text":"Alex Morgan"},{"label":"Reporter","text":"Dana Levi"},{"label":"Parent","text":"DO-4100 Managed databases"},
 {"label":"Due","text":"12 Jan 2027"},{"label":"Components","text":"platform"},{"label":"Created","text":"2 Dec 2026"},{"label":"Updated","text":"22 Dec 2026"}],
"sections":[
 {"title":"Description","markdown":"Dev Mongo runs on a single EC2 instance. Move it to **DocumentDB** in the dev account, so that a lost instance is not a lost day.\n\n## What has to move\n\n1. The `orders` and `billing` databases.\n2. Their users and roles.\n   - Roles come from Terraform.\n   - Passwords go to Secrets Manager.\n3. The nightly dump, which [the runbook](https://example.com/runbooks/mongo) describes.\n\n> **Warning**\n>\n> DocumentDB has no `$where` and no capped collections. Check the queries before the switch.\n\n```hcl\nmodule \"docdb\" {\n  source         = \"../modules/docdb\"\n  name           = \"dev-orders\"\n  instance_class = \"db.t4g.medium\"\n  instances      = 2\n}\n```\n\n## Environments\n\n| Environment | Instances | Class | Backup window | Owner |\n| --- | --- | --- | --- | --- |\n| dev | 2 | db.t4g.medium | 02:00-03:00 UTC | platform |\n| staging | 2 | db.r6g.large | 02:00-03:00 UTC | platform |\n| production | 3 | db.r6g.xlarge | 01:00-02:00 UTC | database |\n\nיש לוודא שהגיבוי הלילי ממשיך לעבוד גם אחרי המעבר."},
 {"title":"Acceptance criteria","markdown":"- [x] A Terraform module creates the cluster\n- [ ] The connection string is in Secrets Manager\n- [ ] The dev services start against DocumentDB"},
 {"title":"Subtasks","count":"1/3","links":[
  {"key":"DO-4632","title":"Terraform module for the cluster","chip":{"text":"Done","tone":"good"},"url":"https://example.atlassian.net/browse/DO-4632"},
  {"key":"DO-4633","title":"Copy the data and compare the counts","chip":{"text":"In Progress","tone":"info"},"url":"https://example.atlassian.net/browse/DO-4633"},
  {"key":"DO-4634","title":"Switch the services over","chip":{"text":"To Do","tone":"neutral"},"url":"https://example.atlassian.net/browse/DO-4634"}]},
 {"title":"Linked issues","count":"1","links":[{"key":"blocks DO-4700","title":"Turn off the old EC2 instance","chip":{"text":"To Do","tone":"neutral"},"url":"https://example.atlassian.net/browse/DO-4700"}]},
 {"title":"Attachments","count":"1","links":[{"title":"mongo-queries.txt","attachment_id":"1","chip":{"text":"12 KB","tone":"neutral"},"url":"https://example.atlassian.net/rest/api/3/attachment/content/1"}]},
 {"title":"Comments","count":"14","note":"12 older comments are in Jira","comments":[
  {"author":"Dana Levi","at":"2026-12-21T09:10:00Z","markdown":"The queries are listed in the attachment. Two of them use `$where`."},
  {"author":"Omer Katz","at":"2026-12-22T14:32:00Z","markdown":"I rewrote both. The log of the last run:\n\n```\n2026-12-22T14:20:11Z compare orders: 418220 documents, 0 differences\n```\n\nReady when you are."}]}
]})json";

const char *const kPull = R"json({
"type_label":"Pull request",
"subtitle":"dana-levi wants to merge feat/eks-autoscaling into main",
"chips":[{"text":"Review requested","tone":"attention"},{"text":"Checks failing","tone":"bad"},{"text":"Changes requested","tone":"bad"},{"text":"infra","tone":"neutral"}],
"facts":[{"label":"Changes","text":"6 files, +120 -34"},{"label":"Milestone","text":"2.4"},{"label":"Updated","text":"22 Dec 2026"}],
"sections":[
 {"title":"Checks","count":"6/8 passed","links":[
  {"title":"terraform validate","chip":{"text":"Failed","tone":"bad"},"url":"https://ci.example.com/job/4182"},
  {"title":"integration","chip":{"text":"Running","tone":"info"},"url":"https://ci.example.com/job/4183"}]},
 {"title":"Description","markdown":"## What\n\nThe node group of the dev cluster now scales between **2 and 6** nodes.\n\n- the autoscaler gets its own role\n- the limits are variables, not constants\n\n| Setting | Before | After |\n| --- | --- | --- |\n| minimum | 3 | 2 |\n| maximum | 3 | 6 |\n\n```hcl\nscaling_config {\n  min_size = var.min_size\n  max_size = var.max_size\n}\n```\n\n**How it was tested**\n\nA plan against the dev account; nothing is replaced."},
 {"title":"Reviews and comments","count":"4","note":"3 older comments are on GitHub","comments":[
  {"author":"noam-bd","at":"2026-12-21T09:00:00Z","chip":{"text":"Changes requested","tone":"bad"},"markdown":"Good direction. Two things before this goes in, see the lines."},
  {"author":"noam-bd","at":"2026-12-21T09:01:00Z","place":"modules/eks/main.tf, line 40","markdown":"This also scales the system node group. It should not."},
  {"author":"maya-c","at":"2026-12-21T12:30:00Z","chip":{"text":"Approved","tone":"good"},"markdown":""},
  {"author":"dana-levi","at":"2026-12-22T15:00:00Z","markdown":"Fixed: the system group keeps its fixed size."}]}
]})json";

const char *const kIssue = R"json({
"type_label":"Issue",
"chips":[{"text":"Open","tone":"info"},{"text":"bug","tone":"neutral"},{"text":"ci","tone":"neutral"}],
"facts":[{"label":"Assignees","text":"Alex Morgan"},{"label":"Milestone","text":"2.4"},{"label":"Opened by","text":"maya-c"}],
"sections":[
 {"title":"Description","markdown":"The agent image build fails about **one time in five** while it downloads the Terraform provider.\n\n```\nError: Failed to install provider: context deadline exceeded\n```\n\n- only on the `arm64` agents\n- never on a second try"},
 {"title":"Comments","count":"1","comments":[{"author":"noam-bd","at":"2026-12-20T11:00:00Z","markdown":"A provider mirror in the VPC would end it."}]}
]})json";

const char *const kSlackReady = R"json({
"type_label":"Message",
"facts":[{"label":"Channel","text":"#platform"},{"label":"From","text":"Dana Levi"},{"label":"Sent","text":"22 Dec 2026, 14:05"}],
"digest":{"state":"ready"},
"sections":[
 {"title":"What is asked","markdown":"Find why the Jenkins agent image fails about one build in five, and fix it before the release on Thursday."},
 {"title":"Context","markdown":"The failures started with the new base image. Omer thinks the provider download times out on the `arm64` agents. A mirror inside the VPC was proposed and **not yet decided**."},
 {"title":"Links","links":[
  {"title":"https://ci.example.com/job/4182","url":"https://ci.example.com/job/4182"},
  {"title":"https://github.com/example/infra/issues/790","url":"https://github.com/example/infra/issues/790"}]},
 {"title":"Original conversation","count":"4","collapsed":true,"comments":[
  {"author":"Omer Katz","at":"2026-12-22T11:58:00Z","markdown":"The agent image failed again. Log: [job 4182](https://ci.example.com/job/4182)"},
  {"author":"Maya Cohen","at":"2026-12-22T12:01:00Z","markdown":"Same timeout as yesterday, only on `arm64`."},
  {"author":"Dana Levi","at":"2026-12-22T12:05:00Z","marked":true,"markdown":"**Alex**, can someone look at the flaky Jenkins agent image before Thursday?"},
  {"author":"Alex Morgan","at":"2026-12-22T12:09:00Z","markdown":"Will look."}]}
]})json";

const char *const kRun = R"json({
"type_label":"Deploy",
"chips":[{"text":"Failed, 3 of 4","tone":"bad"}],
"facts":[{"label":"Run","text":"4812"},{"label":"Environment","text":"staging"},{"label":"Versions","text":"1.4.2"},
 {"label":"Started by","text":"you, on the web"},{"label":"Started","text":"25 Dec 2026, 14:02"},{"label":"Finished","text":"25 Dec 2026, 14:05"}],
"sections":[{"title":"What failed","markdown":"roll-backends / orders: tasks keep stopping, exit code 1"}]})json";

const char *const kConversation = R"json({"title":"Original conversation","count":"2","comments":[
 {"author":"Maya Cohen","at":"2026-12-22T15:40:00Z","markdown":"The export to the billing bucket failed with `AccessDenied` again."},
 {"author":"Dana Levi","at":"2026-12-22T15:44:00Z","marked":true,"markdown":"Can you restore the permission and rerun the export before Thursday?\n\n- only the billing bucket\n- tell Finance when it is done"}]})json";

} // namespace

QJsonObject FakeDaemon::slackConversation(const QString &state, const QString &problem)
{
    QJsonObject digest{{"state", state}};
    if (!problem.isEmpty()) digest.insert("problem", problem);
    return {{"type_label", "Message"},
            {"facts", QJsonArray{QJsonObject{{"label", "Channel"}, {"text", "#ops-billing"}}, QJsonObject{{"label", "From"}, {"text", "Dana Levi"}},
                                 QJsonObject{{"label", "Sent"}, {"text", "22 Dec 2026, 17:44"}}}},
            {"digest", digest}, {"sections", QJsonArray{object(kConversation)}}};
}

const char *const kTicketActions = R"json([
 {"id":"status","label":"Status","input":"choice","options":[{"value":"11","label":"To Do"},{"value":"21","label":"In Progress"},
  {"value":"31","label":"In Review"},{"value":"41","label":"Done"},{"value":"51","label":"Released","url":"https://example.atlassian.net/browse/DO-4631"}]},
 {"id":"assign","label":"Assign","input":"person","options":[{"value":"me","label":"Me"},{"value":"nobody","label":"Nobody"}]},
 {"id":"comment","label":"Comment","input":"text"}
])json";

const char *const kPullActions = R"json([
 {"id":"approve","label":"Approve","input":"optional_text"},
 {"id":"request_changes","label":"Request changes","input":"text"},
 {"id":"comment","label":"Comment","input":"text"}
])json";

const char *const kSlackActions = R"json([
 {"id":"reply","label":"Reply in thread","input":"text","blocked":"The Slack token may not write messages: it needs chat:write."},
 {"id":"done","label":"Done","input":"none"}
])json";

QJsonObject FakeDaemon::sampleDetail(const QString &id)
{
    const auto with = [](QJsonObject detail, const char *actions) {
        detail.insert("actions", QJsonDocument::fromJson(actions).array());
        return detail;
    };
    if (id == QLatin1String("i1")) return with(object(kTicket), kTicketActions);
    if (id == QLatin1String("i2")) return with(object(kPull), kPullActions);
    if (id == QLatin1String("i3")) return with(object(kSlackReady), kSlackActions);
    return {};
}

void FakeDaemon::seedTemplates()
{
    templates = {QJsonObject{{"id", "t1"}, {"name", "Fix a ticket"}, {"color", "blue"}, {"agent", "claude"}, {"workspace", "worktree"},
                             {"repo_path", "/home/sam/IdeaProjects/infra"}, {"base_branch", "main"}, {"branch_pattern", "fix/{ticket}-{title}"},
                             {"first_prompt", "Fix {ticket}: {title}\n\n{description}\n\nStart in {area}. Write a test that fails first."}},
                 QJsonObject{{"id", "t2"}, {"name", "Explain this repository"}, {"color", "purple"}, {"workspace", "worktree"},
                             {"first_prompt", "Explain how this repository is built and where to start reading."}}};
}

void FakeDaemon::seedInboxSamples()
{
    const QDateTime now = QDateTime::currentDateTimeUtc();
    SourceItem issue;
    issue.id = "i4"; issue.source = SourceKind::Github; issue.externalId = "infra#790"; issue.url = "https://github.com/example/infra/issues/790";
    issue.title = "The agent image build times out on arm64"; issue.status = "Open"; issue.seen = true; issue.updatedAt = now.addSecs(-7200);
    issue.detail = object(kIssue);
    issue.body = description(issue.detail);
    SourceItem working;
    working.id = "i5"; working.source = SourceKind::Slack; working.externalId = "C02/1944"; working.url = "https://example.slack.com/archives/C02/p1944";
    working.title = "Can you restore the permission and rerun the export before Thursday?"; working.status = "reacted"; working.updatedAt = now.addSecs(-120);
    working.body = "Can you restore the permission and rerun the export before Thursday?";
    working.detail = slackConversation("working");
    SourceItem failed = working;
    failed.id = "i6"; failed.externalId = "C02/1710"; failed.seen = true; failed.updatedAt = now.addSecs(-9000);
    failed.title = "Who owns the old export script? It still runs every night.";
    failed.body = failed.title;
    failed.detail = slackConversation("failed", "Claude Code: did not answer within 90 seconds");
    for (const auto &item : {issue, working, failed}) inbox.insert(item.id, item);
}

QJsonObject FakeDaemon::awsProfiles() const
{
    const QJsonObject aws = settings.toJson().value("aws").toObject();
    QMap<QString, bool> chosen;
    for (const auto &c : aws.value("profiles").toArray())
        chosen.insert(c.toObject().value("name").toString(), c.toObject().value("on").toBool());
    // Of an account: the first the owner switched on; else the first in the file the owner did not switch off.
    QMap<QString, QString> first;
    for (const auto &p : awsFile)
        if (chosen.value(p.value("name").toString(), false) && !first.contains(p.value("account_id").toString()))
            first.insert(p.value("account_id").toString(), p.value("name").toString());
    QSet<QString> decided;
    for (const auto &p : awsFile) {
        const QString account = p.value("account_id").toString(), name = p.value("name").toString();
        if (decided.contains(account) || first.contains(account)) continue;
        decided.insert(account);
        if (chosen.value(name, true)) first.insert(account, name);
    }
    QJsonArray profiles;
    QStringList regions;
    for (const auto &r : aws.value("regions").toArray()) regions << r.toString();
    const bool named = regions.isEmpty();
    int on = 0, asked = 0;
    QStringList costs;
    for (const auto &c : aws.value("cost_profiles").toArray()) costs << c.toString();
    for (QJsonObject p : awsFile) {
        const QString name = p.value("name").toString(), owner = first.value(p.value("account_id").toString());
        const bool isOn = owner == name || chosen.value(name, false);
        p.insert("on", isOn);
        if (!isOn && !owner.isEmpty()) p.insert("same_as", owner);
        if (isOn) {
            ++on;
            if (costs.isEmpty() || costs.contains(name)) ++asked;
            const QString region = p.value("region").toString();
            if (named && !region.isEmpty() && !regions.contains(region)) regions << region;
        }
        profiles.append(p);
    }
    if (regions.isEmpty()) regions << "us-east-1";
    QJsonObject out{{"profiles", profiles}, {"regions", QJsonArray::fromStringList(regions)},
                    {"round_seconds", qMax(120, 12 * on * int(regions.size()))}, {"cost_per_month_usd", asked * 0.3}};
    if (asked > 0 && aws.value("costs").toBool(true))
        out.insert("next_cost_check", QDateTime::currentDateTime().addDays(1).date().startOfDay().addSecs(9 * 3600 + 600).toUTC().toString(Qt::ISODate));
    return out;
}

void FakeDaemon::seedAws(const QString &state)
{
    if (!capabilities.contains("aws_inbox")) capabilities << "aws_inbox";
    connectors.insert("aws", connectorEntry("aws", state));
    QFile fixture(QStringLiteral(SY_FIXTURES "/../../../proto/tests/fixtures/aws_profiles.json"));
    if (awsFile.isEmpty() && fixture.open(QIODevice::ReadOnly))
        for (const auto &x : QJsonDocument::fromJson(fixture.readAll()).object().value("profiles").toArray()) {
            QJsonObject p = x.toObject();
            p.remove("on");
            p.remove("same_as");
            awsFile << p;
        }
    QJsonObject stored = settings.toJson();
    stored.insert("aws", QJsonObject{{"regions", QJsonArray()}, {"alarms", true}, {"tag_key", "switchyard"}, {"tag_value", ""}, {"costs", true},
                                     {"cost_profiles", QJsonArray()}, {"cost_min_usd", 5.0}, {"profiles", QJsonArray()}});
    settings = Settings::fromJson(stored);
    if (state == "not_set") return;
    if (!settings.enabledSources.contains(SourceKind::Aws)) settings.enabledSources << SourceKind::Aws;
    const QDateTime now = QDateTime::currentDateTimeUtc();
    SourceItem alarm;
    alarm.id = "a1"; alarm.source = SourceKind::Aws; alarm.externalId = "arn:aws:cloudwatch:eu-west-1:111111111111:alarm:orders-5xx-rate";
    alarm.url = "https://eu-west-1.console.aws.amazon.com/cloudwatch/home?region=eu-west-1#alarmsV2:alarm/orders-5xx-rate";
    alarm.title = "orders-5xx-rate"; alarm.status = "ALARM"; alarm.updatedAt = now.addSecs(-420);
    alarm.body = QString::fromUtf8("production \u00b7 eu-west-1\n\nThreshold crossed: 3 datapoints were greater than 5.0");
    alarm.detail = object(R"({"type_label":"Alarm","chips":[{"text":"Alarm","tone":"bad"}],
        "facts":[{"label":"Account","text":"production"},{"label":"Region","text":"eu-west-1"},
            {"label":"Description","text":"The orders API answers with more 5xx than it should."},
            {"label":"Rule","text":"5XXError > 5 for 3 minutes"},{"label":"Since","text":"25 December, 13:58"}]})");
    SourceItem cost;
    cost.id = "a2"; cost.source = SourceKind::Aws; cost.externalId = "cost/111111111111/anomaly-made-up";
    cost.url = "https://us-east-1.console.aws.amazon.com/cost-management/home#/anomaly-detection";
    cost.title = "Amazon EC2 costs more than usual"; cost.seen = true; cost.updatedAt = now.addSecs(-7200);
    cost.body = QString::fromUtf8("production \u00b7 eu-central-1 \u00b7 since 23 December");
    cost.detail = object(R"({"type_label":"Cost","chips":[{"text":"$42.10","tone":"attention"}],
        "facts":[{"label":"Account","text":"production"},{"label":"Service","text":"Amazon EC2"},{"label":"Region","text":"eu-central-1"}]})");
    for (const auto &item : {alarm, cost}) inbox.insert(item.id, item);
}

void FakeDaemon::seedYumdrake()
{
    SourceItem run;
    run.id = "y1"; run.source = SourceKind::Yumdrake; run.externalId = "yum.example.com/2/4812"; run.url = "https://yum.example.com/runs/4812";
    run.title = "Deploy backends, staging"; run.status = "failed"; run.updatedAt = QDateTime::currentDateTimeUtc().addSecs(-60);
    run.detail = object(kRun);
    inbox.insert(run.id, run);
    settings.yumdrakeUrl = "https://yum.example.com";
    settings.yumdrakeEveryone = false; // a Core that has the choice
    if (!settings.enabledSources.contains(SourceKind::Yumdrake)) settings.enabledSources << SourceKind::Yumdrake;
    for (const char *name : {"yumdrake", "yumdrake_agents"}) {
        connectors.insert(name, connectorEntry(name, "connected"));
        tokenSites.insert(name, settings.yumdrakeUrl);
    }
}

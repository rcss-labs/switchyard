// What a connector card and its form say and allow. The cases of the Mac app's ConnectorRulesTests and
// ConnectorStoreTests (docs/superpowers/specs/2026-12-23-connectors-design.md).
#include <QJsonArray>
#include <QJsonDocument>
#include <QTest>
#include <QUrlQuery>

#include "client/coreclient.h"
#include "models/connectors.h"
#include "models/connectorscontroller.h"
#include "testing/fakedaemon.h"
#include "testing/fakeserver.h"
#include <QSignalSpy>
#include <QTemporaryDir>

using namespace sy::connectors;

namespace {
const QDateTime now = QDateTime::fromSecsSinceEpoch(1798041600, QTimeZone::utc()); // 2026-12-23 16:00 UTC
const QDateTime earlier = now.addSecs(-6900);                                     // 14:05

Status status(const QString &name, std::optional<State> state, const QString &account = {}, const QString &place = {},
              const QString &problem = {}, const QStringList &missing = {}, const QDateTime &worked = {})
{
    Status s;
    s.name = name;
    s.configured = state != State::NotSet;
    s.state = state;
    s.account = account;
    s.place = place;
    s.problem = problem;
    s.missing = missing;
    s.workedAt = worked;
    return s;
}
Card show(const QString &service, const Status &s) { return card(service, s, now, QTimeZone::utc()); }
QStringList buttons(const Card &c)
{
    QStringList out;
    for (const auto &a : c.actions) out << actionTitle(a);
    return out;
}
const QString connectLabel = QString::fromUtf8("Connect\u2026");
}

class ConnectorRules : public QObject {
    Q_OBJECT
private Q_SLOTS:
    void notSet()
    {
        const auto c = show("jira", status("jira", State::NotSet));
        QCOMPARE(c.shape, "empty");
        QCOMPARE(c.words, "Not connected");
        QCOMPARE(buttons(c), QStringList{connectLabel});
    }
    void connected()
    {
        const auto c = show("github", status("github", State::Connected, "sam-example", "github.com"));
        QCOMPARE(c.shape, "filled");
        QCOMPARE(c.words, QString::fromUtf8("Connected as sam-example \u00b7 github.com"));
        QCOMPARE(buttons(c), (QStringList{"Edit", "Disconnect"}));
        QCOMPARE(show("onepassword", status("onepassword", State::Connected, {}, "3 vaults")).words, QString::fromUtf8("Connected \u00b7 3 vaults"));
        QCOMPARE(show("slack", status("slack", State::Connected, "sam")).words, "Connected as sam");
        QCOMPARE(show("slack", status("slack", State::Connected)).words, "Connected");
    }
    void connectedWithAWrongQuery()
    {
        const auto c = show("jira", status("jira", State::Connected, "Sam", "acme.atlassian.net", "The value 'ABX' does not exist."));
        QCOMPARE(c.shape, "warning");
        QCOMPARE(c.words, QString::fromUtf8("Connected as Sam \u00b7 acme.atlassian.net"));
        QCOMPARE(c.note, "Jira does not accept the query: The value 'ABX' does not exist.");
        QVERIFY(show("github", status("github", State::Connected, {}, {}, "x")).note.isEmpty());
        QVERIFY(show("jira", status("jira", State::Connected)).note.isEmpty());
    }
    void missingPermissionsInPlainWords()
    {
        QCOMPARE(show("github", status("github", State::Incomplete, "sam", {}, {}, {"repo"})).words,
                 "Connected as sam, but it may not read your private repositories (repo).");
        QCOMPARE(show("slack", status("slack", State::Incomplete, "sam", {}, {}, {"search:read", "todos:read", "reactions:read"})).words,
                 "Connected as sam, but it may not read your mentions (search:read), your saved items (todos:read) and your reactions (reactions:read).");
        QCOMPARE(show("slack", status("slack", State::Incomplete, "sam", {}, {}, {"search:read", "todos:read"})).words,
                 "Connected as sam, but it may not read your mentions (search:read) and your saved items (todos:read).");
        QCOMPARE(show("slack", status("slack", State::Incomplete, {}, {}, {}, {"channels:later"})).words, "Connected, but it may not read channels:later.");
    }
    void everyStateButNotConnectedCanDisconnect()
    {
        QCOMPARE(buttons(show("github", status("github", State::Refused))), (QStringList{"Replace token", "Disconnect"}));
        QCOMPARE(buttons(show("slack", status("slack", State::Incomplete))), (QStringList{"Replace token", "Disconnect"}));
        QCOMPARE(buttons(show("slack", status("slack", State::Unreachable))), (QStringList{"Check again", "Edit", "Disconnect"}));
        QCOMPARE(buttons(show("jira", status("jira", State::Unchecked))), (QStringList{"Check now", "Edit", "Disconnect"}));
    }
    void refused()
    {
        const auto c = show("github", status("github", State::Refused, {}, {}, "GitHub no longer accepts this token."));
        QCOMPARE(c.shape, "warning");
        QCOMPARE(c.words, "GitHub no longer accepts this token.");
        QCOMPARE(show("slack", status("slack", State::Refused)).words, "Slack no longer accepts this token.");
    }
    void unreachable()
    {
        const auto c = show("slack", status("slack", State::Unreachable, {}, {}, {}, {}, earlier));
        QCOMPARE(c.shape, "warning");
        QCOMPARE(c.words, "Slack cannot be reached. Last worked 14:05.");
        QCOMPARE(show("slack", status("slack", State::Unreachable)).words, "Slack cannot be reached.");
        QCOMPARE(show("onepassword", status("onepassword", State::Unreachable, {}, {}, "The 1Password command line tool (op) is not installed.", {}, earlier.addDays(-1))).words,
                 "The 1Password command line tool (op) is not installed. Last worked 22 Dec, 14:05.");
    }
    void unchecked()
    {
        const auto c = show("jira", status("jira", State::Unchecked));
        QCOMPARE(c.shape, "empty");
        QCOMPARE(c.words, "Saved, not checked yet");
    }
    void anOlderCore()
    {
        const auto saved = Status::fromJson({{"name", "jira"}, {"is_set", true}});
        QVERIFY(!saved.state);
        const auto c = show("jira", saved);
        QCOMPARE(c.shape, "empty");
        QCOMPARE(c.words, "Saved, not checked");
        QCOMPARE(buttons(c), QStringList{"Edit"});
        const auto none = show("jira", Status::fromJson({{"name", "jira"}, {"is_set", false}}));
        QCOMPARE(none.words, "Not connected");
        QCOMPARE(buttons(none), QStringList{connectLabel});
    }
    void aStateOfANewerCoreReadsAsUnchecked()
    {
        const auto s = Status::fromJson(QJsonDocument::fromJson(
            R"({"name":"jira","is_set":true,"state":"expiring","account":"Sam","checked_at":"2026-12-23T14:05:00Z","missing":["a"]})").object());
        QVERIFY(s.state == State::Unchecked);
        QCOMPARE(s.account, "Sam");
        QVERIFY(s.checkedAt.isValid());
        QCOMPARE(s.missing, QStringList{"a"});
    }
    void aTokenLosesWhiteSpaceAndInvisibleCharacters_data()
    {
        QTest::addColumn<QString>("pasted");
        QTest::addColumn<QString>("kept");
        QTest::newRow("plain") << "ghp_abc123" << "ghp_abc123";
        QTest::newRow("around") << "  ghp_abc123\n" << "ghp_abc123";
        QTest::newRow("wrapped") << "ghp_abc\n123" << "ghp_abc123";
        QTest::newRow("tabs") << "ghp_abc \t123\r\n" << "ghp_abc123";
        QTest::newRow("invisible") << QString::fromUtf8("\ufeffghp_\u200babc\u2060123") << "ghp_abc123";
        QTest::newRow("nbsp") << QString::fromUtf8("ghp_abc\u00a0123\u00ad") << "ghp_abc123";
        QTest::newRow("direction") << QString::fromUtf8("\u202axoxp-1-2\u202c") << "xoxp-1-2";
        QTest::newRow("nothing") << " \n " << "";
    }
    void aTokenLosesWhiteSpaceAndInvisibleCharacters()
    {
        QFETCH(QString, pasted);
        QFETCH(QString, kept);
        QCOMPARE(cleanToken(pasted), kept);
    }
    void aPastedSiteBecomesItsHost_data()
    {
        QTest::addColumn<QString>("pasted");
        QTest::addColumn<QString>("site");
        const QList<QPair<QString, QString>> cases{
            {"https://team.atlassian.net/jira/your-work", "team.atlassian.net"}, {"http://team.atlassian.net", "team.atlassian.net"},
            {"team.atlassian.net/", "team.atlassian.net"}, {"  TEAM.Atlassian.NET  ", "team.atlassian.net"}, {"team", "team.atlassian.net"},
            {"team.atlassian.net?x=1#y", "team.atlassian.net"}, {"https://sam@team.atlassian.net/browse/ABC-1", "team.atlassian.net"},
            {"https://team.atlassian.net@evil.example/x", "evil.example"}, {"jira.acme.example:8443/jira", "jira.acme.example:8443"},
            {"team.atlassian.net.", "team.atlassian.net"}, {QString::fromUtf8("\u200bteam.atlassian.net\n"), "team.atlassian.net"},
            {"", ""}, {"https://", ""}};
        int i = 0;
        for (const auto &[p, s] : cases) QTest::newRow(qPrintable(QString::number(i++))) << p << s;
    }
    void aPastedSiteBecomesItsHost()
    {
        QFETCH(QString, pasted);
        QFETCH(QString, site);
        QCOMPARE(cleanSite(pasted), site);
    }
    void queryAndCount()
    {
        QCOMPARE(jqlOrDefault("  \n"), "assignee = currentUser() AND statusCategory != Done");
        QCOMPARE(jqlOrDefault("project = ABC"), "project = ABC");
        QCOMPARE(ticketCount(23), "Finds 23 tickets");
        QCOMPARE(ticketCount(1), "Finds 1 ticket");
        QCOMPARE(ticketCount(0), "Finds 0 tickets");
    }
    void fieldsAndErrors()
    {
        QCOMPARE(fields("jira"), (QStringList{"site", "email", "token"}));
        for (const char *s : {"github", "slack", "onepassword"}) QCOMPARE(fields(s), QStringList{"token"});
        QCOMPARE(fieldOf("jira", "token"), "token");
        QCOMPARE(fieldOf("jira", "site"), "site");
        QCOMPARE(fieldOf("jira", "email"), "email");
        QCOMPARE(fieldOf("github", "site"), "token");
        QCOMPARE(fieldOf("jira", "something_new"), "token");
        QCOMPARE(withoutToken("Bad token ghp_secret123 was sent", "ghp_secret123"), QString::fromUtf8("Bad token \u2022\u2022\u2022 was sent"));
        QCOMPARE(withoutToken("Bad credentials", ""), "Bad credentials");
    }
    void theLinksOpenWhereTheTokenIsMade()
    {
        QCOMPARE(tokenPage("jira").toString(QUrl::FullyEncoded), "https://id.atlassian.com/manage-profile/security/api-tokens");
        QCOMPARE(tokenPage("github").toString(QUrl::FullyEncoded), "https://github.com/settings/tokens/new?description=Switchyard&scopes=repo");
        QCOMPARE(tokenPage("onepassword").toString(QUrl::FullyEncoded), "https://developer.1password.com/docs/service-accounts/get-started");
        const QUrl slack = tokenPage("slack");
        QCOMPARE(slack.host(), "api.slack.com");
        QCOMPARE(slack.path(), "/apps");
        const QUrlQuery query(slack);
        QCOMPARE(query.queryItemValue("new_app"), "1");
        QCOMPARE(query.queryItemValue("manifest_yaml", QUrl::FullyDecoded),
                 "display_information:\n  name: Switchyard\noauth_config:\n  scopes:\n    user:\n      - reactions:read\n      - channels:history\n      - groups:history\n      - im:history\n      - mpim:history\n      - users:read\n      - channels:read\n      - groups:read\n      - chat:write\n");
        // Sent encoded, also after the app's own check of the link.
        QVERIFY(!slack.toString(QUrl::FullyEncoded).contains("search:read"));
    }
    void eachYumdrakeLoginHasItsOwnLine_data()
    {
        QTest::addColumn<QString>("name");
        QTest::addColumn<QString>("entry");
        QTest::addColumn<QString>("words");
        QTest::addColumn<QStringList>("actions");
        const QString mine = "yumdrake", agents = "yumdrake_agents";
        auto row = [](const char *tag, const QString &name, const QString &entry, const QString &words, const QStringList &actions) {
            QTest::newRow(tag) << name << entry << words << actions;
        };
        row("inbox not set", mine, R"({"is_set":false,"state":"not_set"})", "Inbox: not connected", {connectLabel});
        row("agents not set", agents, R"({"is_set":false,"state":"not_set"})", "Agents: not connected", {connectLabel});
        row("inbox", mine, R"({"is_set":true,"state":"connected","account":"Sam Example","place":"yum.example.com","access":"read_only"})",
            "Inbox: connected as Sam Example", {"Edit", "Disconnect"});
        row("read-only", agents, R"({"is_set":true,"state":"connected","account":"deploy-bot","access":"read_only"})",
            "Agents: connected as deploy-bot, read-only", {"Edit", "Disconnect"});
        row("changes", agents, R"({"is_set":true,"state":"connected","account":"deploy-bot","access":"changes"})",
            "Agents: connected as deploy-bot, may change things", {"Edit", "Disconnect"});
        row("refused", mine, R"({"is_set":true,"state":"refused","problem":"Yumdrake no longer accepts this token."})",
            "Inbox: Yumdrake no longer accepts this token.", {"Replace token", "Disconnect"});
        row("incomplete", mine, R"({"is_set":true,"state":"incomplete","account":"Sam","missing":["view_logs"]})",
            "Inbox: connected as Sam, but it may not read run logs (view_logs).", {"Replace token", "Disconnect"});
        row("unreachable", agents, R"({"is_set":true,"state":"unreachable","worked_at":"2026-12-23T14:05:00Z"})",
            "Agents: Yumdrake cannot be reached. Last worked 14:05.", {"Check again", "Edit", "Disconnect"});
        row("unchecked", mine, R"({"is_set":true,"state":"unchecked"})", "Inbox: saved, not checked yet", {"Check now", "Edit", "Disconnect"});
    }
    void eachYumdrakeLoginHasItsOwnLine()
    {
        QFETCH(QString, name);
        QFETCH(QString, entry);
        QFETCH(QString, words);
        QFETCH(QStringList, actions);
        const auto c = show(name, Status::fromJson(QJsonDocument::fromJson(entry.toUtf8()).object()));
        QCOMPARE(c.words, words);
        QCOMPARE(buttons(c), actions);
    }
    void anUncheckedYumdrakeLoginWithAProblemIsSomethingToActOn()
    {
        const QString problem = "Enter the token again: it was given for another server.";
        for (const QString name : {"yumdrake", "yumdrake_agents"}) {
            const auto c = show(name, Status::fromJson({{"name", name}, {"is_set", true}, {"state", "unchecked"}, {"problem", problem}}));
            QCOMPARE(c.shape, "warning");
            QVERIFY(c.words.endsWith(": saved, not checked yet"));
            QCOMPARE(c.note, problem);
        }
    }
    void whatCoreSaysBesideALoginIsKept()
    {
        const auto s = Status::fromJson({{"name", "yumdrake_agents"}, {"is_set", true}, {"state", "connected"},
                                         {"note", "Runs that agents start count as yours."}, {"cli_missing", true}});
        QCOMPARE(s.note, QString("Runs that agents start count as yours."));
        QVERIFY(s.cliMissing);
        const auto c = show("yumdrake_agents", s);
        QCOMPARE(c.about, s.note);
        QCOMPARE(c.note, QString()); // no problem: not said as one
        QVERIFY(!Status::fromJson({{"name", "yumdrake_agents"}}).cliMissing);
    }
    void aYumdrakeAddressBecomesOneServer_data()
    {
        QTest::addColumn<QString>("pasted");
        QTest::addColumn<QString>("server");
        const QList<QPair<QString, QString>> cases{
            {"https://Yum.Example.com:8443/runs/12?x=1", "https://yum.example.com:8443"},
            {"https://me:pw@yum.example.com:8443/", "https://yum.example.com:8443"},
            {" HTTPS://yum.example.com:443/ \n", "https://yum.example.com"}, {"yum.example.com", "https://yum.example.com"},
            {"http://localhost:18280", "http://localhost:18280"}, {"http://127.0.0.1:18280/cli", "http://127.0.0.1:18280"},
            {"http://[::1]:8080", "http://[::1]:8080"}, {"http://localhost:80/", "http://localhost"}, {"http://yum.example.com", ""}, {"ftp://yum.example.com", ""},
            {"", ""}, {"https://", ""}};
        int i = 0;
        for (const auto &[p, s] : cases) QTest::newRow(qPrintable(QString::number(i++))) << p << s;
    }
    void aYumdrakeAddressBecomesOneServer()
    {
        QFETCH(QString, pasted);
        QFETCH(QString, server);
        QCOMPARE(yumdrakeServer(pasted), server);
    }
    void onlyTheYumdrakeInboxLoginIsAProblemOfTheInbox()
    {
        const QList<Status> all{status("yumdrake", State::Refused, {}, {}, "Yumdrake no longer accepts this token."),
                                status("yumdrake_agents", State::Refused)};
        const auto rows = problems(all, {"yumdrake"}, now, QTimeZone::utc());
        QCOMPARE(rows.size(), 1);
        QCOMPARE(rows[0].line(), "Yumdrake no longer accepts this token.");
        QCOMPARE(rows[0].button(), "Open Yumdrake settings");
        QVERIFY(problems(all, {}, now, QTimeZone::utc()).isEmpty());
        // Without view_logs the Inbox works all the same: the card says it, the Inbox does not.
        const Status limited = status("yumdrake", State::Incomplete, "Sam", {}, {}, {"view_logs"});
        QVERIFY(problems({limited}, {"yumdrake"}, now, QTimeZone::utc()).isEmpty());
        QVERIFY(show("yumdrake", limited).words.endsWith("run logs (view_logs)."));
    }
    void theInboxNamesEverySourceWithAProblemThatIsOn()
    {
        const QList<Status> all{status("jira", State::Connected, "Sam", {}, "The value 'ABX' does not exist."),
                                status("github", State::Refused, {}, {}, "GitHub no longer accepts this token."),
                                status("slack", State::Incomplete, "sam", {}, {}, {"todos:read"}), status("onepassword", State::Refused)};
        const auto rows = problems(all, {"jira", "github", "slack"}, now, QTimeZone::utc());
        QCOMPARE(rows.size(), 3);
        QCOMPARE(rows[0].words, "Jira does not accept the query: The value 'ABX' does not exist.");
        QCOMPARE(rows[0].line(), rows[0].words);
        QCOMPARE(rows[1].line(), "GitHub no longer accepts this token.");
        QCOMPARE(rows[2].line(), "Slack: Connected as sam, but it may not read your saved items (todos:read).");
        QCOMPARE(rows[2].button(), "Open Slack settings");
        QCOMPARE(problems(all, {"slack"}, now, QTimeZone::utc()).size(), 1);
        for (const State state : {State::NotSet, State::Connected, State::Unreachable, State::Unchecked})
            QVERIFY(problems({status("github", state)}, {"github"}, now, QTimeZone::utc()).isEmpty());
    }
    void onlyWhatTheOwnerChangedIsSent()
    {
        const QJsonObject stored{{"jira_base_url", "https://old.atlassian.net"}, {"poll_interval_seconds", 120}};
        QJsonObject draft = stored;
        QVERIFY(changes(draft, stored).isEmpty());
        draft["poll_interval_seconds"] = 60;
        QCOMPARE(changes(draft, stored).keys(), QStringList{"poll_interval_seconds"});
    }
    void aDraftTakesOverWhatChangedElsewhere()
    {
        const QJsonObject old{{"jira_base_url", "https://old.atlassian.net"}, {"jira_email", ""}, {"jira_jql", "a"},
                              {"enabled_sources", QJsonArray{"github"}}};
        QJsonObject draft = old;
        draft["jira_jql"] = "project = ABC";
        draft["enabled_sources"] = QJsonArray{"github", "slack"}; // the owner turned Slack on
        QJsonObject newer = old;
        newer["jira_base_url"] = "https://new.atlassian.net";
        newer["jira_email"] = "sam@acme.example";
        newer["enabled_sources"] = QJsonArray{"jira"}; // Jira connected, GitHub disconnected
        const auto merged = rebased(draft, old, newer);
        QCOMPARE(merged["jira_base_url"].toString(), "https://new.atlassian.net");
        QCOMPARE(merged["jira_email"].toString(), "sam@acme.example");
        QCOMPARE(merged["jira_jql"].toString(), "project = ABC");
        QCOMPARE(merged["enabled_sources"].toArray(), (QJsonArray{"jira", "slack"}));
        QCOMPARE(changes(merged, newer).keys(), (QStringList{"enabled_sources", "jira_jql"}));
    }
};

/// The fixture both Core and the apps are written against.
static QJsonObject awsFixture()
{
    QFile file(QStringLiteral(SY_AWS_FIXTURE));
    if (!file.open(QIODevice::ReadOnly)) return {};
    return QJsonDocument::fromJson(file.readAll()).object();
}
static QJsonArray choices(const QJsonObject &setting) { return setting.value("profiles").toArray(); }
static QStringList lines(const QList<AwsRow> &rows, const QString &name)
{
    for (const auto &r : rows) {
        if (r.name != name) continue;
        QStringList out{r.problem, r.command, r.sameAs};
        out.removeAll(QString());
        return out;
    }
    return {"no such row"};
}
static bool isOn(const QList<AwsRow> &rows, const QString &name)
{
    for (const auto &r : rows) if (r.name == name) return r.on;
    return false;
}

class AwsRules : public QObject {
    Q_OBJECT
private Q_SLOTS:
    void theSettingKeepsWhatItDoesNotKnow()
    {
        const auto d = awsSetting({});
        QCOMPARE(d, (QJsonObject{{"regions", QJsonArray()}, {"alarms", true}, {"tag_key", ""}, {"tag_value", ""}, {"costs", true},
                                 {"cost_profiles", QJsonArray()}, {"cost_min_usd", 5.0}, {"profiles", QJsonArray()}}));
        const auto kept = awsSetting({{"tag_key", "team"}, {"later", 7}});
        QCOMPARE(kept.value("tag_key").toString(), "team");
        QCOMPARE(kept.value("later").toInt(), 7);
        QCOMPARE(kept.value("cost_min_usd").toDouble(), 5.0);
    }
    void theCardListsTheProfiles()
    {
        const auto p = AwsProfiles::fromJson(awsFixture());
        QVERIFY(p.loaded);
        const auto rows = awsRows(p, awsSetting({}), awsSetting({}));
        QCOMPARE(rows.size(), 4);
        QCOMPARE(rows[0].name, "production");
        QCOMPARE(rows[0].account, QString::fromUtf8("1111\u20261111"));
        QVERIFY(rows[0].on && rows[1].on && !rows[2].on && !rows[3].on);
        QCOMPARE(lines(rows, "production"), QStringList());
        QCOMPARE(lines(rows, "staging"), (QStringList{"The SSO login is expired.", "aws sso login --profile staging"}));
        QCOMPARE(lines(rows, "production-admin"), QStringList{"Same account as production"});
    }
    void aSwitchSavesOnlyThatProfile()
    {
        const auto p = AwsProfiles::fromJson(awsFixture());
        const QJsonObject stored = awsSetting({{"profiles", QJsonArray{QJsonObject{{"name", "gone"}, {"on", false}, {"later", 1}}}}, {"later", true}});
        const auto off = awsWithProfile(stored, stored, p, "staging", false);
        QCOMPARE(choices(off), (QJsonArray{QJsonObject{{"name", "gone"}, {"on", false}, {"later", 1}},
                                           QJsonObject{{"name", "staging"}, {"on", false}}}));
        QVERIFY(off.value("later").toBool());
        QVERIFY(!isOn(awsRows(p, off, stored), "staging"));
        QVERIFY(isOn(awsRows(p, off, stored), "production"));
        // Back to what Core does, with nothing stored about it: nothing to save.
        QCOMPARE(awsWithProfile(off, stored, p, "staging", true), stored);
    }
    void oneProfileOfAnAccountIsOn()
    {
        const auto p = AwsProfiles::fromJson(awsFixture());
        const auto stored = awsSetting({});
        const auto swapped = awsWithProfile(stored, stored, p, "production-admin", true);
        QCOMPARE(choices(swapped), (QJsonArray{QJsonObject{{"name", "production-admin"}, {"on", true}},
                                               QJsonObject{{"name", "production"}, {"on", false}}}));
        const auto rows = awsRows(p, swapped, stored);
        QVERIFY(isOn(rows, "production-admin") && !isOn(rows, "production"));
        // The note is about a profile that is on now.
        QCOMPARE(lines(rows, "production-admin"), QStringList());
    }
    void aSwitchShowsCoresAnswerUntilTheOwnerChangesIt()
    {
        const auto p = AwsProfiles::fromJson(awsFixture()); // production is on, production-admin of the same account is not
        // Stored choices that Core answers otherwise: its answer is shown.
        const auto stored = awsSetting({{"profiles", QJsonArray{QJsonObject{{"name", "production"}, {"on", true}},
                                                                QJsonObject{{"name", "production-admin"}, {"on", true}},
                                                                QJsonObject{{"name", "staging"}, {"on", false}}}}});
        auto rows = awsRows(p, stored, stored);
        QVERIFY(isOn(rows, "production") && !isOn(rows, "production-admin") && isOn(rows, "staging"));
        QCOMPARE(awsCostRows(p, stored, stored).size(), 2);
        // What the owner changed and has not saved counts, also where it is what was stored before.
        const auto mine = awsWithProfile(stored, stored, p, "production-admin", true);
        rows = awsRows(p, mine, stored);
        QVERIFY(isOn(rows, "production-admin") && !isOn(rows, "production"));
        // Saved: Core's answer counts again.
        rows = awsRows(p, mine, mine);
        QVERIFY(!isOn(rows, "production-admin") && isOn(rows, "production"));
    }
    void theAccountsCostsAreAskedWithTheProfilesChosen()
    {
        const auto p = AwsProfiles::fromJson(awsFixture());
        const auto stored = awsSetting({});
        auto rows = awsCostRows(p, stored, stored);
        QCOMPARE(rows.size(), 2); // only those that are on
        QCOMPARE(rows[0].name, "production");
        QVERIFY(rows[0].checked && rows[1].checked && !rows[0].last);
        const auto one = awsWithCostProfile(stored, stored, p, "staging", false);
        QCOMPARE(one.value("cost_profiles").toArray(), QJsonArray{"production"});
        rows = awsCostRows(p, one, stored);
        QVERIFY(rows[0].checked && !rows[1].checked);
        QVERIFY(rows[0].last); // an empty list would mean all of them
        QCOMPARE(awsWithCostProfile(one, stored, p, "production", false), one);
        QCOMPARE(awsWithCostProfile(one, stored, p, "staging", true), stored);
        // A choice of a profile that is off stays, and it is not asked.
        const auto withOff = awsSetting({{"cost_profiles", QJsonArray{"sandbox", "staging"}}});
        rows = awsCostRows(p, withOff, withOff);
        QVERIFY(!rows[0].checked && rows[1].checked);
        QCOMPARE(awsWithCostProfile(withOff, withOff, p, "production", true).value("cost_profiles").toArray(),
                 (QJsonArray{"sandbox", "staging", "production"}));
    }
    void regionsAreThoseOfTheProfilesUntilTheOwnerSaysOtherwise()
    {
        const auto p = AwsProfiles::fromJson(awsFixture());
        const auto stored = awsSetting({});
        QCOMPARE(awsRegionsText(stored, stored, p), "eu-west-1, eu-central-1, us-east-1");
        QCOMPARE(awsWithRegions(stored, stored, p, "eu-west-1, eu-central-1, us-east-1"), stored);
        const auto one = awsWithRegions(stored, stored, p, " eu-west-1 ,, ap-south-1 eu-west-1 ");
        QCOMPARE(one.value("regions").toArray(), (QJsonArray{"eu-west-1", "ap-south-1"}));
        QCOMPARE(awsRegionsText(one, stored, p), "eu-west-1, ap-south-1");
        // A list that was stored can be emptied: then the field is empty until Core says which regions it uses.
        const auto set = awsSetting({{"regions", QJsonArray{"eu-west-1"}}});
        const auto emptied = awsWithRegions(set, set, p, "");
        QCOMPARE(emptied.value("regions").toArray(), QJsonArray());
        QCOMPARE(awsRegionsText(emptied, set, p), "");
    }
    void anOwnersEditsMoveOntoNewerSettings()
    {
        const QJsonObject old{{"aws", awsSetting({{"profiles", QJsonArray{QJsonObject{{"name", "a"}, {"on", false}}}}})}, {"other", 1}};
        QJsonObject mine = old.value("aws").toObject();
        mine.insert("tag_key", "team");
        mine.insert("profiles", QJsonArray{QJsonObject{{"name", "a"}, {"on", false}}, QJsonObject{{"name", "b"}, {"on", false}}});
        QJsonObject theirs = old.value("aws").toObject();
        theirs.insert("cost_min_usd", 20.0);
        theirs.insert("later", "kept");
        theirs.insert("profiles", QJsonArray{QJsonObject{{"name", "a"}, {"on", true}}, QJsonObject{{"name", "c"}, {"on", true}}});
        const auto merged = rebased({{"aws", mine}, {"other", 1}}, old, {{"aws", theirs}, {"other", 2}}).value("aws").toObject();
        QCOMPARE(merged.value("tag_key").toString(), "team");
        QCOMPARE(merged.value("cost_min_usd").toDouble(), 20.0);
        QCOMPARE(merged.value("later").toString(), "kept");
        QCOMPARE(merged.value("profiles").toArray(),
                 (QJsonArray{QJsonObject{{"name", "a"}, {"on", true}}, QJsonObject{{"name", "c"}, {"on", true}}, QJsonObject{{"name", "b"}, {"on", false}}}));
    }
    void theAmountIsReadAsTheOwnerWritesIt_data()
    {
        QTest::addColumn<QString>("locale");
        QTest::addColumn<QString>("typed");
        QTest::addColumn<double>("amount"); // -1: refused
        QTest::newRow("zero") << "en_US" << "0" << 0.0;
        QTest::newRow("cents") << "en_US" << "2.5" << 2.5;
        QTest::newRow("spaces and a sign") << "en_US" << " $12 " << 12.0;
        QTest::newRow("no leading digit") << "en_US" << ".5" << 0.5;
        QTest::newRow("comma where it is the decimal") << "de_DE" << "2,5" << 2.5;
        QTest::newRow("point where comma is the decimal") << "de_DE" << "2.5" << 2.5;
        QTest::newRow("comma where it groups") << "en_US" << "2,5" << -1.0;
        QTest::newRow("thousands") << "en_US" << "1,000" << -1.0;
        QTest::newRow("thousands with a point") << "de_DE" << "1.000" << -1.0;
        // A separator before exactly three digits could mean either.
        QTest::newRow("comma, three digits") << "de_DE" << "1,000" << -1.0;
        QTest::newRow("point, three digits") << "en_US" << "1.000" << -1.0;
        QTest::newRow("three decimals") << "en_US" << "0.125" << -1.0;
        QTest::newRow("four digits") << "de_DE" << "1000,5" << 1000.5;
        QTest::newRow("thousands and cents") << "de_DE" << "1.000,5" << -1.0;
        QTest::newRow("negative") << "en_US" << "-1" << -1.0;
        QTest::newRow("letters") << "en_US" << "five" << -1.0;
        QTest::newRow("exponent") << "en_US" << "1e3" << -1.0;
        QTest::newRow("empty") << "en_US" << "" << -1.0;
        QTest::newRow("two points") << "en_US" << "1.2.3" << -1.0;
        QTest::newRow("endless") << "en_US" << QString(400, '9') << -1.0;
    }
    void theAmountIsReadAsTheOwnerWritesIt()
    {
        QFETCH(QString, locale);
        QFETCH(QString, typed);
        QFETCH(double, amount);
        QCOMPARE(awsAmount(typed, QLocale(locale)).value_or(-1.0), amount);
    }
    void theAmountIsShownAsItIsStored()
    {
        const QLocale english("en_US"), german("de_DE");
        QCOMPARE(awsAmountText(5.0, english), "5");
        QCOMPARE(awsAmountText(2.5, english), "2.5");
        QCOMPARE(awsAmountText(2.5, german), "2,5");
        QCOMPARE(awsAmountText(0.0, german), "0");
        QCOMPARE(awsAmountText(1234567.89, german), "1234567,89");
    }
    void theSentencesUseCoresNumbers()
    {
        QCOMPARE(awsRoundSentence(120), "Checked about every 2 minutes");
        QCOMPARE(awsRoundSentence(144), "Checked about every 2 minutes");
        QCOMPARE(awsRoundSentence(150), "Checked about every 3 minutes");
        QCOMPARE(awsRoundSentence(60), "Checked about every 1 minute");
        QCOMPARE(awsRoundSentence(0), "");
        auto p = AwsProfiles::fromJson(awsFixture()); // next: 2026-12-26 09:10 UTC
        const QDateTime day(QDate(2026, 12, 25), QTime(18, 0), QTimeZone::utc());
        const auto says = [&](const QDateTime &at, bool on = true) { return awsCostSentence(p, on, at, QTimeZone::utc()); };
        QCOMPARE(says(day), "Once a day: about $0.60 a month. Next: tomorrow, 09:10");
        QCOMPARE(says(day.addDays(1)), "Once a day: about $0.60 a month. Next: today, 09:10");
        QCOMPARE(says(day.addDays(-3)), "Once a day: about $0.60 a month. Next: 26 Dec, 09:10");
        // Switched off, the price still says what it would cost; nothing is planned.
        QCOMPARE(says(day, false), "Once a day: about $0.60 a month.");
        p.nextCostCheck = {};
        QCOMPARE(says(day), "Once a day: about $0.60 a month.");
        p.costPerMonth.reset();
        QCOMPARE(says(day), "");
    }
    void oneLoginRowForEachCommand()
    {
        auto p = AwsProfiles::fromJson(awsFixture());
        QCOMPARE(awsCommands(p, nullptr), QStringList{"aws sso login --profile staging"});
        p.list[0].command = "aws sso login --profile staging";
        QCOMPARE(awsCommands(p, nullptr).size(), 1);
        p.list[0].command = "aws sso login --profile 'My Prod'";
        QCOMPARE(awsCommands(p, nullptr), (QStringList{"aws sso login --profile 'My Prod'", "aws sso login --profile staging"}));
        QCOMPARE(awsLoginLine("aws sso login --profile staging"), "Your AWS login has expired. Run aws sso login --profile staging");
    }
    void aSwapTakesTheOldNamesPlaceInTheCostCheck()
    {
        const auto p = AwsProfiles::fromJson(awsFixture()); // production and production-admin share an account
        const auto stored = awsSetting({{"cost_profiles", QJsonArray{"production"}}});
        const auto swapped = awsWithProfile(stored, stored, p, "production-admin", true);
        QCOMPARE(swapped.value("cost_profiles").toArray(), QJsonArray{"production-admin"});
        QVERIFY(!awsCostsIdle(p, swapped, stored));
        // Back again is what is stored.
        QCOMPARE(awsWithProfile(swapped, stored, p, "production", true).value("cost_profiles").toArray(), QJsonArray{"production"});
        // The old one switched off first, the new one then on.
        const auto off = awsWithProfile(stored, stored, p, "production", false);
        QCOMPARE(awsWithProfile(off, stored, p, "production-admin", true).value("cost_profiles").toArray(), QJsonArray{"production-admin"});
        // Switching off alone replaces nothing.
        QCOMPARE(off.value("cost_profiles").toArray(), QJsonArray{"production"});
    }
    void costsWithNoChosenProfileOnAreSaidToBeIdle()
    {
        const auto p = AwsProfiles::fromJson(awsFixture());
        const auto none = awsSetting({{"cost_profiles", QJsonArray{"sandbox"}}}); // sandbox is off
        QVERIFY(awsCostsIdle(p, none, none));
        QVERIFY(!awsCostsIdle(p, awsSetting({}), awsSetting({})));
        const auto costsOff = awsSetting({{"cost_profiles", QJsonArray{"sandbox"}}, {"costs", false}});
        QVERIFY(!awsCostsIdle(p, costsOff, costsOff));
        QVERIFY(!awsCostsIdle(AwsProfiles(), none, none)); // nothing is known yet
    }
    void aCommandIsSaidOnceOnTheCard()
    {
        auto p = AwsProfiles::fromJson(awsFixture());
        p.list[0].problem = p.list[1].problem;
        p.list[0].command = p.list[1].command;
        const auto rows = awsRows(p, awsSetting({}), awsSetting({}));
        QCOMPARE(lines(rows, "production"), (QStringList{"The SSO login is expired.", "aws sso login --profile staging"}));
        QCOMPARE(lines(rows, "staging"), QStringList{"The SSO login is expired."});
    }
    void theCardsWordsAndButtons()
    {
        auto c = show("aws", status("aws", State::NotSet));
        QCOMPARE(c.words, "Not connected");
        QCOMPARE(c.actions, QStringList{"connect"});
        c = show("aws", status("aws", State::Connected));
        QCOMPARE(c.words, "Connected");
        QCOMPARE(c.actions, (QStringList{"now", "disconnect"}));
        c = show("aws", status("aws", State::Unchecked));
        QCOMPARE(c.words, "Connected, not checked yet");
        QCOMPARE(c.actions, (QStringList{"now", "disconnect"}));
        c = show("aws", status("aws", State::Refused, {}, {}, "The SSO login is expired."));
        QCOMPARE(c.words, "The SSO login is expired.");
        QCOMPARE(c.actions, (QStringList{"again", "disconnect"}));
        c = show("aws", status("aws", State::Unreachable, {}, {}, "AWS cannot be reached"));
        QCOMPARE(c.words, "AWS cannot be reached.");
        QCOMPARE(c.actions, (QStringList{"again", "disconnect"}));
        QCOMPARE(title("aws"), "AWS");
        QVERIFY(isSource("aws"));
    }
    void anExpiredLoginIsNotAlsoASourceProblem()
    {
        auto expired = status("aws", State::Refused, {}, {}, "The SSO login is expired.");
        expired.command = "aws sso login --profile staging";
        QVERIFY(problems({expired}, {"aws"}, now, QTimeZone::utc()).isEmpty());
        QCOMPARE(awsCommands({}, &expired), QStringList{"aws sso login --profile staging"});
        const auto denied = status("aws", State::Refused, {}, {}, "AWS refuses: cloudwatch:DescribeAlarms is missing.");
        const auto rows = problems({denied}, {"aws"}, now, QTimeZone::utc());
        QCOMPARE(rows.size(), 1);
        QCOMPARE(rows[0].line(), "AWS refuses: cloudwatch:DescribeAlarms is missing.");
        QCOMPARE(Status::fromJson({{"name", "aws"}, {"command", "x"}}).command, "x");
    }
};

/// A controller on the fake Core: connecting, checking and disconnecting (the Mac's ConnectorStoreTests).
struct Core {
    QTemporaryDir dir;
    FakeServer server{dir.filePath("core.sock")};
    FakeDaemon daemon{server};
    sy::CoreClient client;
    sy::ConnectorsController c{[this](const QString &m, const QJsonObject &p, std::function<void(const sy::RpcResult &)> done) {
                                   client.call(m, p, &client, std::move(done));
                               }, [this] { return client.socketPath(); }};
    QSignalSpy stale{&c, &sy::ConnectorsController::settingsStale};
    QSignalSpy refusals{&c, &sy::ConnectorsController::refused};

    bool start()
    {
        client.setSocketPath(server.socketPath());
        if (!server.listen()) return false;
        client.start();
        return QTest::qWaitFor([this] { return client.state() == sy::CoreClient::State::Connected; }) && load();
    }
    bool load()
    {
        c.setSettings(daemon.settings.toJson());
        const int before = server.countOf("connectors.list");
        c.refresh();
        return QTest::qWaitFor([&] { return server.countOf("connectors.list") > before && (!c.supported() || card("jira").value("loaded").toBool()); });
    }
    QVariantMap card(const QString &service) const { return c.cards().value(service).toMap(); }
    QString words(const QString &service) const { return card(service).value("words").toString(); }
    void fill(const QString &service, const QString &token = "good-made-up-token")
    {
        c.open(service);
        if (service == "jira") {
            c.setSite("https://acme.atlassian.net/jira/your-work");
            c.setEmail("sam@acme.example");
        }
        c.setToken(token);
    }
    bool answered() { return QTest::qWaitFor([this] { return !c.checking(); }, 5000); }
    int sent(const QString &method) const { return server.countOf(method); }
    /// Holds the answers of connect until released.
    void hang() { server.setHandler("connectors.connect", [](const QJsonObject &) { return FakeReply::defer(); }); }
};

class ConnectorStore : public QObject {
    Q_OBJECT
private Q_SLOTS:
    // ---- AWS ---------------------------------------------------------------------------------------------------------
    void anOlderCoreIsNotAskedForProfiles()
    {
        Core core;
        QVERIFY(core.start());
        core.c.refreshAws();
        QTest::qWait(100);
        QCOMPARE(core.sent("aws.profiles"), 0);
        QVERIFY(!core.c.awsSupported());
        QVERIFY(core.c.awsLogins().isEmpty());
    }
    void theProfilesAreReadWithEveryNewListOfConnectors()
    {
        Core core;
        core.daemon.seedAws();
        QVERIFY(core.start());
        core.c.setAwsSupported(true);
        QTRY_VERIFY(core.c.awsState().value("loaded").toBool());
        QCOMPARE(core.words("aws"), "Connected");
        const int asked = core.sent("aws.profiles");
        core.c.refresh();
        QTRY_COMPARE(core.sent("aws.profiles"), asked + 1);
    }
    void profilesThatCannotBeReadKeepTheLastList()
    {
        Core core;
        core.daemon.seedAws();
        QVERIFY(core.start());
        core.c.setAwsSupported(true);
        QTRY_VERIFY(core.c.awsState().value("loaded").toBool());
        QTRY_COMPARE(core.c.awsLogins().size(), 1);
        core.server.setHandler("aws.profiles", [](const QJsonObject &) { return FakeReply::error(sy::error_code::Internal, "the file is busy"); });
        core.c.refreshAws();
        QTRY_COMPARE(core.c.awsState().value("error").toString(), "Core did not answer.");
        QCOMPARE(core.c.awsView(core.c.awsSetting({}), core.c.awsSetting({})).value("profiles").toList().size(), 4);
        QCOMPARE(core.c.awsLogins().size(), 1);
    }
    void awsIsASourceWhileCoreHasItAndItIsOn()
    {
        Core core;
        core.daemon.seedAws();
        QVERIFY(core.start());
        core.c.setAwsSupported(true);
        QVERIFY(core.c.awsSource() && !core.c.awsGone());
        core.c.setSettings({{"enabled_sources", QJsonArray()}});
        QVERIFY(!core.c.awsSource() && core.c.awsGone());
        core.c.setSettings({{"enabled_sources", QJsonArray{"aws"}}});
        core.c.setAwsSupported(false);
        QVERIFY(!core.c.awsSource() && core.c.awsGone());
    }
    void theLoginRowsNeedTheSourceToBeOn()
    {
        Core core;
        core.daemon.seedAws();
        QVERIFY(core.start());
        core.c.setAwsSupported(true);
        QTRY_COMPARE(core.c.awsLogins().size(), 1);
        QCOMPARE(core.c.awsLogins().first().toMap().value("line").toString(), "Your AWS login has expired. Run aws sso login --profile staging");
        QSignalSpy copied(&core.c, &sy::ConnectorsController::copyRequested);
        core.c.copyCommand(core.c.awsLogins().first().toMap().value("command").toString());
        QCOMPARE(copied.first().first().toString(), "aws sso login --profile staging");
        core.c.setSettings({{"enabled_sources", QJsonArray()}});
        QVERIFY(core.c.awsLogins().isEmpty());
    }
    void awsConnectsWithoutATokenAndSaysWhyItCannot()
    {
        Core core;
        core.daemon.seedAws("not_set");
        core.daemon.awsRefusal = {"The SSO login is expired.", "aws sso login --profile staging"};
        QVERIFY(core.start());
        core.c.setAwsSupported(true);
        core.c.open("aws");
        QCOMPARE(core.c.formService(), ""); // no form, no token
        QVERIFY(core.c.awsConnecting());
        QCOMPARE(core.card("aws").value("actions").toList().first().toMap().value("id").toString(), "cancel");
        QTRY_VERIFY(!core.c.awsConnecting());
        QCOMPARE(core.c.awsFailure(), "The SSO login is expired.");
        QCOMPARE(core.c.awsFailureCommand(), "aws sso login --profile staging");
        QCOMPARE(core.daemon.awsConnects.last(), (QJsonObject{{"name", "aws"}}));
        core.daemon.awsRefusal = {};
        core.c.open("aws");
        QTRY_COMPARE(core.words("aws"), "Connected");
        QCOMPARE(core.c.awsFailure(), "");
    }
    void cancelClosesTheConnection()
    {
        Core core;
        core.daemon.seedAws("not_set");
        core.hang();
        QVERIFY(core.start());
        core.c.setAwsSupported(true);
        core.c.open("aws");
        QVERIFY(core.c.awsConnecting());
        core.c.cancelAws();
        QVERIFY(!core.c.awsConnecting());
        QCOMPARE(core.c.awsFailure(), "");
        QCOMPARE(core.words("aws"), "Not connected");
    }
    void connectingChecksSavesAndCloses()
    {
        Core core;
        QVERIFY(core.start());
        core.fill("jira");
        QVERIFY(core.c.canSubmit());
        core.c.submit();
        QVERIFY(core.c.checking());
        QVERIFY(core.answered());
        QCOMPARE(core.c.failure(), "");
        QCOMPARE(core.c.formService(), "");
        QCOMPARE(core.c.token(), "");
        QCOMPARE(core.words("jira"), QString::fromUtf8("Connected as Sam Example \u00b7 acme.atlassian.net"));
        QCOMPARE(core.stale.size() >= 1, true);
        const auto params = core.server.requests().last().second;
        QCOMPARE(core.daemon.settings.jiraBaseUrl, "https://acme.atlassian.net");
        QCOMPARE(core.daemon.receivedTokens.value("jira"), "good-made-up-token");
        Q_UNUSED(params)
    }
    void whatIsSent()
    {
        Core core;
        QVERIFY(core.start());
        QJsonObject got;
        core.server.setHandler("connectors.connect", [&](const QJsonObject &p) { got = p; return FakeReply::ok(FakeDaemon::connectorEntry("jira", "connected")); });
        core.fill("jira", " abc\n");
        core.c.submit();
        QVERIFY(core.answered());
        QCOMPARE(got, (QJsonObject{{"name", "jira"}, {"token", "abc"}, {"site", "acme.atlassian.net"}, {"email", "sam@acme.example"}, {"unchecked", false}}));
    }
    void editKeepsTheSavedToken()
    {
        Core core;
        core.daemon.connectors["jira"] = FakeDaemon::connectorEntry("jira", "connected");
        core.daemon.settings.jiraBaseUrl = "https://acme.atlassian.net";
        core.daemon.settings.jiraEmail = "sam@acme.example";
        QVERIFY(core.start());
        core.c.open("jira");
        QCOMPARE(core.c.formTitle(), "Edit Jira");
        QCOMPARE(core.c.site(), "acme.atlassian.net");
        QCOMPARE(core.c.email(), "sam@acme.example");
        QCOMPARE(core.c.tokenHint(), "Leave empty to keep the present token");
        QCOMPARE(core.c.firstEmptyField(), "token");
        QCOMPARE(core.c.submitTitle(), "Check and save");
        QVERIFY(core.c.canSubmit());
    }
    void theWordsAndTheFirstEmptyField()
    {
        Core core;
        core.daemon.connectors["slack"] = FakeDaemon::connectorEntry("slack", "refused");
        QVERIFY(core.start());
        core.c.open("jira");
        QCOMPARE(core.c.formTitle(), "Connect Jira");
        QCOMPARE(core.c.firstEmptyField(), "site");
        QVERIFY(!core.c.canSubmit());
        core.c.setSite("team");
        QCOMPARE(core.c.firstEmptyField(), "email");
        core.c.setEmail("sam@acme.example");
        core.c.setToken(" \n");
        QVERIFY(!core.c.canSubmit());
        QCOMPARE(core.c.tokenHint(), "");
        core.c.open("slack");
        QCOMPARE(core.c.formTitle(), "Replace the Slack token");
        QVERIFY(!core.c.canSubmit());
    }
    void aPastedAddressBecomesTheSiteAtOnceTypingIsLeftAlone()
    {
        Core core;
        QVERIFY(core.start());
        core.c.open("jira");
        core.c.setSite("https://team.atlassian.net/jira/your-work");
        QCOMPARE(core.c.site(), "team.atlassian.net");
        core.c.setSite("");
        QString typed;
        for (const QChar ch : QStringLiteral("https://team.a")) core.c.setSite(typed += ch);
        QCOMPARE(core.c.site(), "https://team.a");
        core.c.leaveSite();
        QCOMPARE(core.c.site(), "team.a");
    }
    void aRefusalStaysUnderItsFieldAndKeepsWhatWasTyped_data()
    {
        QTest::addColumn<QString>("token");
        QTest::addColumn<QString>("field");
        QTest::newRow("token") << "bad-made-up" << "token";
        QTest::newRow("site") << "good" << "site";
    }
    void aRefusalStaysUnderItsFieldAndKeepsWhatWasTyped()
    {
        QFETCH(QString, token);
        QFETCH(QString, field);
        Core core;
        QVERIFY(core.start());
        core.fill("jira", token);
        if (field == "site") core.c.setSite("nosuch");
        core.c.submit();
        QVERIFY(core.answered());
        QCOMPARE(core.c.formService(), "jira");
        QCOMPARE(core.c.failedField(), field);
        QVERIFY(!core.c.failure().isEmpty());
        QCOMPARE(core.refusals.size(), 1);
        QCOMPARE(core.refusals.at(0).at(0).toString(), field);
        QCOMPARE(core.c.token(), token);
        QCOMPARE(core.c.email(), "sam@acme.example");
        QVERIFY(!core.c.offersUnchecked());
        QCOMPARE(core.words("jira"), "Not connected");
        core.c.setToken(token + "2");
        QCOMPARE(core.c.failure(), "");
        QCOMPARE(core.c.failedField(), "");
    }
    void onlyAnUnreachableServiceOffersSavingWithoutChecking()
    {
        Core core;
        QVERIFY(core.start());
        core.fill("slack", "offline-made-up");
        core.c.submit();
        QVERIFY(core.answered());
        QVERIFY(core.c.offersUnchecked());
        QCOMPARE(core.c.failedField(), "");
        QVERIFY(!core.c.failure().isEmpty());
        core.c.submit(true);
        QVERIFY(core.answered());
        QCOMPARE(core.c.formService(), "");
        QCOMPARE(core.words("slack"), "Saved, not checked yet");
    }
    void missingPermissionsAreSavedAsIncomplete()
    {
        Core core;
        QVERIFY(core.start());
        core.fill("slack", "limited-made-up");
        core.c.submit();
        QVERIFY(core.answered());
        core.c.setSettings(core.daemon.settings.toJson());
        QVERIFY(core.words("slack").startsWith("Connected as sam, but it may not read"));
        QCOMPARE(core.c.problems().size(), 1);
        QCOMPARE(core.c.problems().at(0).toMap().value("button").toString(), "Open Slack settings");
    }
    void nothingMoreIsSentAndNothingChangesDuringACheck()
    {
        Core core;
        QVERIFY(core.start());
        core.hang();
        core.fill("github");
        core.c.submit();
        QVERIFY(QTest::qWaitFor([&] { return core.sent("connectors.connect") == 1; }));
        core.c.submit();
        core.c.setToken("something-else");
        QCOMPARE(core.c.token(), "good-made-up-token");
        QTest::qWait(100);
        QCOMPARE(core.sent("connectors.connect"), 1);
    }
    void cancelClosesTheConnectionOfTheCheck()
    {
        Core core;
        QVERIFY(core.start());
        core.hang();
        core.fill("github");
        core.c.submit();
        QVERIFY(QTest::qWaitFor([&] { return core.sent("connectors.connect") == 1; }));
        QCOMPARE(core.server.clientCount(), 2); // the check has a connection of its own
        core.c.close();
        QCOMPARE(core.c.token(), "");
        QVERIFY(QTest::qWaitFor([&] { return core.server.clientCount() == 1; }));
        core.fill("slack", "typed-for-slack");
        QTest::qWait(100);
        QCOMPARE(core.c.failure(), "");
        QCOMPARE(core.c.token(), "typed-for-slack");
        QVERIFY(!core.c.checking());
        QCOMPARE(core.client.state(), sy::CoreClient::State::Connected);
    }
    void aFinishedCheckLeavesNoConnectionBehind()
    {
        Core core;
        QVERIFY(core.start());
        core.fill("github");
        core.c.submit();
        QVERIFY(core.answered());
        core.fill("github", "bad-made-up");
        core.c.submit();
        QVERIFY(core.answered());
        QVERIFY(QTest::qWaitFor([&] { return core.server.clientCount() == 1; }));
    }
    void aCheckThatHangsOrLosesCoreEndsWithAMessage()
    {
        Core core;
        QVERIFY(core.start());
        core.hang();
        core.c.setCheckTimeout(200);
        core.fill("github");
        core.c.submit();
        QVERIFY(core.answered());
        QVERIFY(!core.c.failure().isEmpty());
        QVERIFY(!core.c.offersUnchecked());
        QCOMPARE(core.c.token(), "good-made-up-token");
        core.c.setCheckTimeout(5000);
        core.c.submit();
        QVERIFY(QTest::qWaitFor([&] { return core.sent("connectors.connect") == 2; }));
        core.server.dropClients();
        QVERIFY(core.answered());
        QVERIFY(!core.c.failure().isEmpty());
        QCOMPARE(core.c.token(), "good-made-up-token");
    }
    void theTokenIsNeverRepeated()
    {
        Core core;
        QVERIFY(core.start());
        core.server.setHandler("connectors.connect", [](const QJsonObject &p) {
            return FakeReply::error(-32004, "the store refused " + p.value("token").toString());
        });
        core.fill("github", "ghp_secret123");
        core.c.submit();
        QVERIFY(core.answered());
        QCOMPARE(core.c.failure(), QString::fromUtf8("the store refused \u2022\u2022\u2022"));
    }
    void theYumdrakeFormSendsBothLoginsTheOwnersFirst()
    {
        Core core;
        QVERIFY(core.start());
        core.c.open("yumdrake");
        QCOMPARE(core.c.formTitle(), "Connect Yumdrake");
        QCOMPARE(core.c.formFields(), (QStringList{"site", "token", "agents_token"}));
        QCOMPARE(core.c.firstEmptyField(), "site");
        QVERIFY(!core.c.tokenPageOffered());
        core.c.setSite("http://yum.example.com");
        QVERIFY(!core.c.tokenPageOffered());
        core.c.setSite("");
        core.c.setSite("https://Yum.Example.com/runs/12");
        QCOMPARE(core.c.site(), "https://yum.example.com");
        QVERIFY(core.c.tokenPageOffered());
        QSignalSpy links(&core.c, &sy::ConnectorsController::openLink);
        core.c.openTokenPage();
        QCOMPARE(links.at(0).at(0).toString(), "https://yum.example.com/cli");
        QCOMPARE(core.c.firstEmptyField(), "token");
        QVERIFY(!core.c.canSubmit());
        core.c.setToken("mine-made-up");
        core.c.setAgentsToken(" agents-made-up\n");
        core.c.submit();
        QVERIFY(core.answered());
        QCOMPARE(core.c.formService(), "");
        QCOMPARE(core.c.agentsToken(), "");
        QList<QJsonObject> sent;
        for (const auto &[method, params] : core.server.requests())
            if (method == "connectors.connect") sent << params;
        QCOMPARE(sent.size(), 2);
        QCOMPARE(sent[0], (QJsonObject{{"name", "yumdrake"}, {"token", "mine-made-up"}, {"site", "https://yum.example.com"}, {"unchecked", false}}));
        QCOMPARE(sent[1], (QJsonObject{{"name", "yumdrake_agents"}, {"token", "agents-made-up"}, {"site", "https://yum.example.com"}, {"unchecked", false}}));
        QCOMPARE(core.words("yumdrake"), "Inbox: connected as Sam Example");
        QCOMPARE(core.words("yumdrake_agents"), "Agents: connected as deploy-bot, read-only");
    }
    void theAgentsLoginWorksAlone()
    {
        Core core;
        QVERIFY(core.start());
        core.c.open("yumdrake_agents");
        QCOMPARE(core.c.formService(), "yumdrake");
        core.c.setSite("yum.example.com");
        core.c.leaveSite();
        QCOMPARE(core.c.firstEmptyField(), "agents_token");
        core.c.setAgentsToken("write-made-up");
        QVERIFY(core.c.canSubmit());
        core.c.submit();
        QVERIFY(core.answered());
        QCOMPARE(core.sent("connectors.connect"), 1);
        QCOMPARE(core.words("yumdrake"), "Inbox: not connected");
        QCOMPARE(core.words("yumdrake_agents"), "Agents: connected as deploy-bot, may change things");
    }
    void aRefusedYumdrakeLoginKeepsWhatWasTypedAndIsNamed_data()
    {
        QTest::addColumn<QString>("mine");
        QTest::addColumn<QString>("agents");
        QTest::addColumn<QString>("field");
        QTest::addColumn<QString>("says");
        QTest::addColumn<int>("calls");
        QTest::newRow("owner") << "bad-made-up" << "agents-made-up" << "token" << "Inbox: " << 1;
        QTest::newRow("agents") << "mine-made-up" << "bad-made-up" << "agents_token" << "Agents: " << 2;
        QTest::newRow("same token") << "one-made-up" << "one-made-up" << "agents_token" << "Agents: Agents need a token of their own." << 2;
    }
    void aRefusedYumdrakeLoginKeepsWhatWasTypedAndIsNamed()
    {
        QFETCH(QString, mine);
        QFETCH(QString, agents);
        QFETCH(QString, field);
        QFETCH(QString, says);
        QFETCH(int, calls);
        Core core;
        QVERIFY(core.start());
        core.c.open("yumdrake");
        core.c.setSite("yum.example.com");
        core.c.setToken(mine);
        core.c.setAgentsToken(agents);
        core.c.submit();
        QVERIFY(core.answered());
        QCOMPARE(core.sent("connectors.connect"), calls);
        QCOMPARE(core.c.formService(), "yumdrake");
        QCOMPARE(core.c.failedField(), field);
        QVERIFY2(core.c.failure().startsWith(says), qPrintable(core.c.failure()));
        QCOMPARE(core.c.token(), mine);
        QCOMPARE(core.c.agentsToken(), agents);
    }
    void savingUncheckedDoesNotSendTheLoginThatWasSavedAgain()
    {
        Core core;
        QVERIFY(core.start());
        core.c.open("yumdrake");
        core.c.setSite("yum.example.com");
        core.c.setToken("mine-made-up");
        core.c.setAgentsToken("offline-made-up");
        core.c.submit();
        QVERIFY(core.answered());
        QVERIFY(core.c.offersUnchecked());
        QVERIFY(core.c.failure().startsWith("Agents: "));
        core.c.submit(true);
        QVERIFY(core.answered());
        QCOMPARE(core.c.formService(), "");
        QCOMPARE(core.sent("connectors.connect"), 3);
        QCOMPARE(core.words("yumdrake"), "Inbox: connected as Sam Example");
        QCOMPARE(core.words("yumdrake_agents"), "Agents: saved, not checked yet");
    }
    void anAddressCoreWouldRefuseIsNotSent()
    {
        Core core;
        QVERIFY(core.start());
        core.c.open("yumdrake");
        core.c.setSite("http://yum.example.com");
        core.c.setToken("mine-made-up");
        core.c.submit();
        QCOMPARE(core.c.failedField(), "site");
        QVERIFY(!core.c.failure().isEmpty());
        QVERIFY(!core.c.checking());
        QCOMPARE(core.sent("connectors.connect"), 0);
    }
    void eachYumdrakeLoginIsDisconnectedByItself()
    {
        Core core;
        core.daemon.seedYumdrake();
        QVERIFY(core.start());
        core.c.disconnectService("yumdrake");
        QVERIFY(QTest::qWaitFor([&] { return core.words("yumdrake") == "Inbox: not connected"; }));
        QCOMPARE(core.words("yumdrake_agents"), "Agents: connected as deploy-bot, read-only");
        core.c.disconnectService("yumdrake_agents");
        QVERIFY(QTest::qWaitFor([&] { return core.words("yumdrake_agents") == "Agents: not connected"; }));
    }
    void aNoticeAboutTheAgentsLoginLeadsToTheYumdrakeCard()
    {
        Core core;
        QVERIFY(core.start());
        core.c.focus(core.c.noticeService("yumdrake_agents", "Yumdrake is not connected any more"));
        QCOMPARE(core.c.focused(), "yumdrake");
    }
    void aChangedServerAsksForEverySavedTokenAgain()
    {
        const QString keep = "Leave empty to keep the present token", again = "Enter this token again for the new server";
        Core core;
        core.daemon.seedYumdrake();
        QVERIFY(core.start());
        core.c.open("yumdrake");
        QCOMPARE(core.c.tokenHint(), keep);
        QCOMPARE(core.c.agentsTokenHint(), keep);
        core.c.setSite("https://other.example.com");
        QCOMPARE(core.c.tokenHint(), again);
        QCOMPARE(core.c.agentsTokenHint(), again);
        core.c.setSite("yum.example.com/"); // the stored one, as it may be typed
        QCOMPARE(core.c.tokenHint(), keep);
        core.c.setSite("https://other.example.com");
        core.c.setToken("mine-made-up");
        core.c.submit();
        QVERIFY(core.answered());
        QCOMPARE(core.c.formService(), "yumdrake"); // no success while the agents' token is missing
        QCOMPARE(core.c.failedField(), "agents_token");
        QCOMPARE(core.c.failure(), "Agents: Enter this token again for the new server.");
        QCOMPARE(core.sent("connectors.connect"), 1); // only what was typed is sent
        QVERIFY(!core.c.canSubmit()); // nothing new is typed
        QCOMPARE(core.c.tokenHint(), keep); // the owner's is at the new server now
        QCOMPARE(core.c.agentsTokenHint(), again);
        core.c.setSettings(core.daemon.settings.toJson());
        QCOMPARE(core.c.agentsTokenHint(), again);
        core.c.submit();
        QVERIFY(core.answered());
        QCOMPARE(core.sent("connectors.connect"), 1);
        QCOMPARE(core.c.formService(), "yumdrake");
        QCOMPARE(core.c.failedField(), "agents_token");
        core.c.setSite("https://yum.example.com");
        QCOMPARE(core.c.tokenHint(), again); // and no longer at the old one
        core.c.setSite("https://other.example.com");
        core.c.setAgentsToken("agents-made-up");
        core.c.submit();
        QVERIFY(core.answered());
        QCOMPARE(core.c.formService(), "");
    }
    void aChangedServerWithNothingTypedCannotBeSaved()
    {
        Core core;
        core.daemon.seedYumdrake();
        QVERIFY(core.start());
        core.c.open("yumdrake");
        QVERIFY(core.c.canSubmit());
        core.c.setSite("https://other.example.com");
        QVERIFY(!core.c.canSubmit());
        QCOMPARE(core.c.tokenHint(), "Enter this token again for the new server"); // the reason, at the field
        core.c.submit();
        QVERIFY(!core.c.checking());
        QCOMPARE(core.sent("connectors.connect"), 0);
    }
    void aLoginCoreAsksToEnterAgainNeedsItsToken()
    {
        const QString again = "Enter this token again for the new server";
        Core core;
        core.daemon.seedYumdrake();
        auto lacking = FakeDaemon::connectorEntry("yumdrake", "unchecked");
        lacking["problem"] = "Enter the token again: it was given for another server.";
        core.daemon.connectors["yumdrake"] = lacking;
        QVERIFY(core.start());
        core.c.open("yumdrake");
        QCOMPARE(core.c.tokenHint(), again);
        QCOMPARE(core.c.agentsTokenHint(), "Leave empty to keep the present token");
        QVERIFY(!core.c.canSubmit());
        core.c.setToken("mine-made-up");
        QVERIFY(core.c.canSubmit());
        core.c.submit();
        QVERIFY(core.answered());
        QCOMPARE(core.sent("connectors.connect"), 1);
        QCOMPARE(core.c.formService(), "");
    }
    void theLongerTokenIsMaskedFirst()
    {
        Core core;
        QVERIFY(core.start());
        core.server.setHandler("connectors.connect", [](const QJsonObject &) {
            return FakeReply::error(-32004, "the store refused made-up-token-and-more, not made-up-token");
        });
        core.c.open("yumdrake");
        core.c.setSite("yum.example.com");
        core.c.setToken("made-up-token");
        core.c.setAgentsToken("made-up-token-and-more");
        core.c.submit();
        QVERIFY(core.answered());
        QCOMPARE(core.c.failure(), QString::fromUtf8("Inbox: the store refused \u2022\u2022\u2022, not \u2022\u2022\u2022"));
    }
    void theFormIsOfTheLoginThatWasClicked()
    {
        Core core;
        core.daemon.connectors["yumdrake"] = FakeDaemon::connectorEntry("yumdrake", "refused");
        core.daemon.settings.yumdrakeUrl = "https://yum.example.com";
        QVERIFY(core.start());
        core.c.open("yumdrake");
        QCOMPARE(core.c.formTitle(), "Replace the Yumdrake token");
        core.c.open("yumdrake_agents");
        QCOMPARE(core.c.formTitle(), "Connect Yumdrake");
        QVERIFY(!core.c.canSubmit());
        QCOMPARE(core.c.firstEmptyField(), "agents_token");
        core.c.setToken("mine-made-up"); // the other login's does not connect this one
        QVERIFY(!core.c.canSubmit());
        QCOMPARE(core.c.firstEmptyField(), "agents_token");
        core.c.setAgentsToken("agents-made-up");
        QVERIFY(core.c.canSubmit());
    }
    void theButtonsOfTheTwoLoginsHaveNamesOfTheirOwn()
    {
        Core core;
        core.daemon.seedYumdrake();
        QVERIFY(core.start());
        auto names = [&](const QString &login) {
            QStringList out;
            for (const auto &a : core.card(login).value("actions").toList()) out << a.toMap().value("name").toString();
            return out;
        };
        QCOMPARE(names("yumdrake"), (QStringList{"Edit Yumdrake (Inbox)", "Disconnect Yumdrake (Inbox)"}));
        QCOMPARE(names("yumdrake_agents"), (QStringList{"Edit Yumdrake (Agents)", "Disconnect Yumdrake (Agents)"}));
        QVERIFY(core.c.offersYumdrake());
        core.daemon.connectors.remove("yumdrake");
        core.daemon.connectors.remove("yumdrake_agents");
        core.c.refresh();
        QTRY_VERIFY(!core.c.offersYumdrake());
    }
    void anOlderCoreSavesWithoutChecking()
    {
        Core core;
        core.daemon.connectMethod = false;
        core.daemon.settings.jiraJql = "project = DO";
        core.daemon.settings.pollIntervalSeconds = 600;
        QVERIFY(core.start());
        QCOMPARE(core.words("jira"), "Not connected");
        core.fill("jira");
        QCOMPARE(core.c.submitTitle(), "Save"); // the list has no state
        core.c.submit();
        QVERIFY(core.answered());
        QCOMPARE(core.c.formService(), "");
        QCOMPARE(core.daemon.receivedTokens.value("jira"), "good-made-up-token");
        QCOMPARE(core.daemon.settings.jiraBaseUrl, "https://acme.atlassian.net");
        QCOMPARE(core.daemon.settings.jiraEmail, "sam@acme.example");
        QVERIFY(core.daemon.settings.enabledSources.contains(sy::SourceKind::Jira));
        // Such a Core may store what it is sent as the whole of the settings.
        QCOMPARE(core.daemon.settings.jiraJql, "project = DO");
        QCOMPARE(core.daemon.settings.pollIntervalSeconds, 600u);
        QCOMPARE(core.words("jira"), "Saved, not checked");
        core.c.open("jira");
        QCOMPARE(core.c.submitTitle(), "Save");
        QVERIFY(!core.c.testable());
    }
    void aCoreWithoutConnectors()
    {
        Core core;
        core.daemon.connectorsMethod = false;
        QVERIFY(core.start());
        QVERIFY(QTest::qWaitFor([&] { return !core.c.supported(); }));
        QVERIFY(core.c.problems().isEmpty());
    }
    void checkAndDisconnect()
    {
        Core core;
        core.daemon.connectors["github"] = FakeDaemon::connectorEntry("github", "unchecked");
        core.daemon.settings.enabledSources = {sy::SourceKind::Github};
        QVERIFY(core.start());
        core.c.check("github");
        QVERIFY(core.card("github").value("checking").toBool());
        core.c.check("github");
        QVERIFY(QTest::qWaitFor([&] { return core.words("github").startsWith("Connected"); }));
        QCOMPARE(core.sent("connectors.check"), 1);
        QVERIFY(core.c.disconnectMessage("jira").contains("Site, email and JQL are kept"));
        core.c.disconnectService("github");
        QVERIFY(QTest::qWaitFor([&] { return core.words("github") == "Not connected"; }));
        QVERIFY(core.stale.size() >= 1);
        QVERIFY(core.daemon.settings.enabledSources.isEmpty());
    }
    void theQueryIsTested()
    {
        Core core;
        core.daemon.connectors["jira"] = FakeDaemon::connectorEntry("jira", "connected");
        QVERIFY(core.start());
        QVERIFY(core.c.testable());
        QString asked;
        core.c.testQuery("   ");
        QVERIFY(core.c.testing());
        QVERIFY(QTest::qWaitFor([&] { return !core.c.testing(); }));
        QCOMPARE(core.server.requests().last().second.value("jql").toString(), "assignee = currentUser() AND statusCategory != Done");
        QCOMPARE(core.c.testCount(), "Finds 23 tickets");
        core.c.testQuery("a === b");
        QVERIFY(QTest::qWaitFor([&] { return !core.c.testing(); }));
        QVERIFY(core.c.testError().startsWith("Error in the JQL query"));
        QCOMPARE(core.c.testCount(), "");
        core.c.testQuery("project = A");
        core.c.queryEdited(); // the answer is about a query that is no longer shown
        QTest::qWait(100);
        QCOMPARE(core.c.testCount(), "");
        QCOMPARE(core.c.testError(), "");
    }
    void aNoticeNamesItsService()
    {
        Core core;
        core.daemon.connectors["slack"] = FakeDaemon::connectorEntry("slack", "refused");
        core.daemon.settings.enabledSources = {sy::SourceKind::Slack};
        QVERIFY(core.start());
        QCOMPARE(core.c.noticeService("github", "Slack is not connected any more"), "github");
        QCOMPARE(core.c.noticeService("", "GitHub is not connected any more"), "github");
        QCOMPARE(core.c.noticeService("", "Something"), "slack");
    }
};

int main(int argc, char **argv)
{
    QCoreApplication app(argc, argv);
    ConnectorRules rules;
    ConnectorStore store;
    AwsRules aws;
    const int a = QTest::qExec(&rules, argc, argv), b = QTest::qExec(&store, argc, argv), c = QTest::qExec(&aws, argc, argv);
    return a || b || c;
}
#include "tst_connectors.moc"

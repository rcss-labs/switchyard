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
    const int a = QTest::qExec(&rules, argc, argv), b = QTest::qExec(&store, argc, argv);
    return a || b;
}
#include "tst_connectors.moc"

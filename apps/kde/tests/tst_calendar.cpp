// The calendar card, the row above the Inbox and the hold (docs/api.md "Calendar and held notifications").
#include <QApplication>
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QMenu>
#include <QQuickItem>
#include <QQuickStyle>
#include <QQuickWindow>
#include <QTemporaryDir>
#include <QtTest>
#include <KNotification>

#include "app/appcontroller.h"
#include "app/mainwindow.h"
#include "app/terminalslot.h"
#include "client/links.h"
#include "models/calendar.h"
#include "models/hold.h"
#include "testing/fakedaemon.h"

using namespace sy;

namespace {
QJsonObject fixture(const QString &name)
{
    QFile file(QStringLiteral(SY_PROTO_FIXTURES) + "/" + name);
    if (!file.open(QIODevice::ReadOnly)) return {};
    return QJsonDocument::fromJson(file.readAll()).object();
}
QString hhmm(const QDateTime &t) { return t.toLocalTime().toString(QStringLiteral("HH:mm")); }
QDateTime at(const char *iso) { return QDateTime::fromString(QLatin1String(iso), Qt::ISODate); }

struct Opener : LinkOpener {
    QList<QUrl> urls;
    bool openUrl(const QUrl &url) override { urls << url; return true; }
    bool start(const QString &, const QStringList &) override { return true; }
    QString vsCode() const override { return {}; }
    bool folderExists(const QString &) const override { return false; }
};

QList<QQuickItem *> visualItems(QQuickItem *root)
{
    QList<QQuickItem *> out;
    for (auto *child : root->childItems()) { out << child; out << visualItems(child); }
    return out;
}

struct Harness {
    QTemporaryDir dir;
    FakeServer server{dir.filePath("core.sock")};
    FakeDaemon daemon{server};
    Opener opener;
    AppController controller;
    std::unique_ptr<MainWindow> window;
    explicit Harness(bool calendar = true)
    {
        daemon.seedDemo();
        if (calendar) daemon.seedCalendar();
        server.listen();
        controller.setLinkOpener(&opener);
        controller.client()->setReconnectDelays(50, 200);
        window = std::make_unique<MainWindow>(&controller);
        window->setNotificationSender([](KNotification *) {}, [](KNotification *n) { n->deleteLater(); });
        window->resize(1360, 860);
        window->show();
        controller.connectToCore(server.socketPath());
    }
    bool connected() { return QTest::qWaitFor([&] { return controller.connectionState() == "connected" && controller.agentCount() > 0; }, 30000); }
    QQuickItem *item(const QString &name)
    {
        for (auto *i : visualItems(window->quickWidget()->quickWindow()->contentItem()))
            if (i->objectName() == name) return i;
        return nullptr;
    }
    bool shown(const QString &name) { auto *i = item(name); return i && i->isVisible(); }
    QString text(const QString &name) { auto *i = item(name); return i ? i->property("text").toString() : QString(); }
    void openSettings(const QString &name)
    {
        auto *view = window->quickWidget()->rootObject()->findChild<QQuickItem *>("mainView");
        QMetaObject::invokeMethod(view, "openSettings", Q_ARG(QVariant, name));
        QTest::qWait(250);
    }
    QAction *trayEntry(const QString &start)
    {
        for (QAction *a : window->trayMenu()->actions())
            if (a->text().startsWith(start)) return a;
        return nullptr;
    }
};
}

class TstCalendar : public QObject {
    Q_OBJECT
private slots:
    void initTestCase() { registerSwitchyardQmlTypes(); }

    void theAnswersReadAsTheFixtures()
    {
        const auto accounts = CalendarAccounts::fromJson(fixture("calendar_accounts.json"));
        QCOMPARE(accounts.clientId, QString("123456789012-example.apps.googleusercontent.com"));
        QCOMPARE(accounts.signInState, QString("failed"));
        QCOMPARE(accounts.signInProblem, QString("Sign-in was not finished."));
        QCOMPARE(accounts.accounts.size(), 2);
        QCOMPARE(accounts.accounts[0].account, QString("dana@example.com"));
        QCOMPARE(accounts.accounts[0].calendars.size(), 3);
        QCOMPARE(accounts.accounts[0].calendars[1].name, QString("Team"));
        QVERIFY(accounts.accounts[0].calendars[0].on && !accounts.accounts[0].calendars[1].on);
        QCOMPARE(accounts.accounts[1].state, QString("refused"));
        QCOMPARE(accounts.accounts[1].problem, QString("A Google login has expired. Sign in again."));

        const auto now = CalendarNow::fromJson(fixture("calendar_now.json"));
        QVERIFY(now.next && now.meeting);
        QCOMPARE(now.next->title, QString("Design talk"));
        QCOMPARE(now.next->start, at("2026-12-26T14:00:00Z"));
        QCOMPARE(now.next->joinUrl, QString("https://meet.google.com/abc-defg-hij"));
        QCOMPARE(now.meeting->until, at("2026-12-26T13:30:00Z"));
        QCOMPARE(now.problem, QString("dana@work.example must sign in again. Its meetings hold nothing."));
        const auto empty = CalendarNow::fromJson({});
        QVERIFY(!empty.next && !empty.meeting && empty.problem.isEmpty());

        const auto hold = HoldState::fromJson(fixture("hold.json"));
        QVERIFY(hold.on);
        QCOMPARE(hold.reason, QString("meeting"));
        QCOMPARE(hold.until, at("2026-12-26T13:30:00Z"));
        QCOMPARE(hold.held, 3);
    }

    void theRowHasFourForms_data()
    {
        QTest::addColumn<QJsonObject>("now");
        QTest::addColumn<QJsonObject>("hold");
        QTest::addColumn<QString>("clock");
        QTest::addColumn<QString>("text");
        QTest::addColumn<QString>("button");

        const QString title = "Sprint <b>review</b> & co";
        const QJsonObject meeting{{"title", title}, {"until", "2026-12-26T13:30:00Z"}};
        const QJsonObject next{{"title", title}, {"start", "2026-12-26T14:00:00Z"}, {"end", "2026-12-26T14:30:00Z"},
                               {"join_url", "https://meet.google.com/abc-defg-hij"}};
        QJsonObject noLink = next;
        noLink.remove("join_url");
        QJsonObject httpLink = next;
        httpLink.insert("join_url", "http://meet.google.com/abc");
        const auto held = [](const char *reason, int n) {
            return QJsonObject{{"on", true}, {"reason", reason}, {"until", "2026-12-26T14:10:00Z"}, {"held", n}};
        };
        const QJsonObject off{{"on", false}, {"held", 0}};
        const QString end = hhmm(at("2026-12-26T13:30:00Z")), until = hhmm(at("2026-12-26T14:10:00Z")),
                      start = hhmm(at("2026-12-26T14:00:00Z"));
        const QJsonObject all{{"meeting", meeting}, {"next", next}, {"problem", "dana@work.example must sign in again."}};
        const QString early = "2026-12-26T13:12:00Z";

        QTest::newRow("meeting held") << all << held("meeting", 3) << early << "In a meeting until " + end + ": " + title + " \u00b7 3 notifications held" << "Show them now";
        QTest::newRow("one held") << all << held("meeting", 1) << early << "In a meeting until " + end + ": " + title + " \u00b7 1 notification held" << "Show them now";
        QTest::newRow("none held yet") << all << held("meeting", 0) << early << "In a meeting until " + end + ": " + title + " \u00b7 notifications are held" << "Show them now";
        QTest::newRow("by hand") << all << held("manual", 3) << early << "Notifications are held until " + until + " \u00b7 3 held" << "Show them now";
        QTest::newRow("by hand, none") << QJsonObject{} << held("manual", 0) << early << "Notifications are held until " + until << "Show them now";
        QTest::newRow("meeting hold, no meeting told") << QJsonObject{} << held("meeting", 2) << early << "Notifications are held until " + until + " \u00b7 2 held" << "Show them now";
        QTest::newRow("problem") << all << off << early << "Google Calendar: dana@work.example must sign in again." << "Settings";
        QTest::newRow("in a meeting, not held") << QJsonObject{{"meeting", meeting}, {"next", next}} << off << early << "In a meeting until " + end + ": " + title << "";
        QTest::newRow("free") << QJsonObject{{"next", next}, {"free_minutes", 99}} << off << early << "Free for 48 minutes \u00b7 " + title + " at " + start + " (30 min)" << "Join";
        QTest::newRow("one minute") << QJsonObject{{"next", next}} << off << "2026-12-26T13:58:30Z" << "Free for 1 minute \u00b7 " + title + " at " + start + " (30 min)" << "Join";
        QTest::newRow("now") << QJsonObject{{"next", next}} << off << "2026-12-26T13:59:30Z" << "Now \u00b7 " + title + " at " + start + " (30 min)" << "Join";
        QTest::newRow("no link") << QJsonObject{{"next", noLink}} << off << early << "Free for 48 minutes \u00b7 " + title + " at " + start + " (30 min)" << "";
        QTest::newRow("not https") << QJsonObject{{"next", httpLink}} << off << early << "Free for 48 minutes \u00b7 " + title + " at " + start + " (30 min)" << "";
        QTest::newRow("a meeting that ended") << QJsonObject{{"meeting", meeting}} << off << "2026-12-26T13:31:00Z" << "" << "";
        QTest::newRow("nothing") << QJsonObject{} << off << early << "" << "";
    }
    void theRowHasFourForms()
    {
        QFETCH(QJsonObject, now);
        QFETCH(QJsonObject, hold);
        QFETCH(QString, clock);
        const RowText row = rowText(CalendarNow::fromJson(now), HoldState::fromJson(hold), QDateTime::fromString(clock, Qt::ISODate));
        QTEST(row.text, "text");
        QTEST(row.button, "button");
    }

    // The app counts by itself: no event comes for a minute that passed.
    void theRowCountsByItsOwnClock()
    {
        Harness s;
        QVERIFY(s.connected());
        QDateTime clock = QDateTime::currentDateTimeUtc();
        s.controller.calendar()->setClock([&clock] { return clock; }, 50);
        s.daemon.calendarFree(48);
        QTRY_VERIFY(s.controller.calendar()->row().value("text").toString().startsWith("Free for 4"));
        const int asked = s.server.countOf("calendar.now");
        clock = clock.addSecs(20 * 60);
        QTRY_VERIFY(s.controller.calendar()->row().value("text").toString().startsWith("Free for 2"));
        QCOMPARE(s.server.countOf("calendar.now"), asked);
    }

    void aChangeAsksOnceAndNoMore()
    {
        Harness s;
        QVERIFY(s.connected());
        QTRY_COMPARE(s.controller.calendar()->accounts().size(), 2);
        QTest::qWait(200);
        const int accounts = s.server.countOf("calendar.accounts"), now = s.server.countOf("calendar.now");
        s.daemon.calendarChanged();
        QTRY_COMPARE(s.server.countOf("calendar.accounts"), accounts + 1);
        QTest::qWait(300);
        QCOMPARE(s.server.countOf("calendar.accounts"), accounts + 1);
        QCOMPARE(s.server.countOf("calendar.now"), now + 1);
    }

    void signInOpensOnlyGooglesAddress_data()
    {
        QTest::addColumn<QString>("url");
        QTest::addColumn<bool>("opens");
        QTest::newRow("google") << "https://accounts.google.com/o/oauth2/v2/auth?state=x" << true;
        QTest::newRow("stand-in") << "http://127.0.0.1:8099/o/oauth2/v2/auth" << true;
        QTest::newRow("another host") << "https://evil.example/" << false;
        QTest::newRow("looks alike") << "https://accounts.google.com.evil.example/" << false;
        QTest::newRow("plain google") << "http://accounts.google.com/" << false;
        QTest::newRow("user in front") << "http://127.0.0.1:80@evil.example/" << false;
        QTest::newRow("file") << "file:///etc/passwd" << false;
    }
    void signInOpensOnlyGooglesAddress()
    {
        QFETCH(QString, url);
        QFETCH(bool, opens);
        Harness s;
        QVERIFY(s.connected());
        s.daemon.calendarSignInUrl = url;
        s.controller.calendar()->signIn();
        QTRY_COMPARE(s.server.countOf("calendar.sign_in"), 1);
        if (opens) {
            QTRY_COMPARE(s.opener.urls, QList<QUrl>{QUrl(url)});
            // The connection stays open while Core waits for the browser.
            QTest::qWait(200);
            QVERIFY(s.controller.calendar()->waiting());
            QCOMPARE(s.daemon.calendarCancelled, 0);
        } else {
            QTRY_COMPARE(s.daemon.calendarCancelled, 1);
            QVERIFY(s.opener.urls.isEmpty());
            QVERIFY(!s.controller.calendar()->failure().isEmpty());
        }
    }

    void cancelClosesTheSignInsConnection()
    {
        Harness s;
        QVERIFY(s.connected());
        s.controller.calendar()->signIn();
        QTRY_COMPARE(s.opener.urls.size(), 1);
        s.controller.calendar()->cancelSignIn();
        QTRY_COMPARE(s.daemon.calendarCancelled, 1);
        QTRY_VERIFY(!s.controller.calendar()->waiting());
    }

    void theSignInsConnectionClosesWhenItEnds()
    {
        Harness s;
        QVERIFY(s.connected());
        s.controller.calendar()->signIn();
        QTRY_COMPARE(s.opener.urls.size(), 1);
        QTRY_VERIFY(s.controller.calendar()->waiting());
        s.daemon.endSignIn("Sign-in was not finished.");
        QTRY_VERIFY(!s.controller.calendar()->waiting());
        QTRY_COMPARE(s.daemon.calendarSignInsClosed, 1);
        QCOMPARE(s.controller.calendar()->signInProblem(), QString("Sign-in was not finished."));
    }

    void theSecretIsSentOnceAndNotKept()
    {
        Harness s;
        s.daemon.calendarWithoutClient();
        QVERIFY(s.connected());
        s.openSettings("sources");
        QTRY_VERIFY(s.shown("calendarClientId"));
        QCOMPARE(s.item("calendarSecret")->property("echoMode").toInt(), 2); // TextInput.Password
        s.item("calendarClientId")->setProperty("text", "  9-new.apps.googleusercontent.com ");
        QMetaObject::invokeMethod(s.item("calendarClientId"), "textEdited");
        s.item("calendarSecret")->setProperty("text", " not-a-real-secret ");
        QMetaObject::invokeMethod(s.item("calendarSecret"), "textEdited");
        QMetaObject::invokeMethod(s.item("calendarClientSave"), "clicked");
        QCOMPARE(s.text("calendarSecret"), QString());
        QTRY_COMPARE(s.daemon.calendarClients.size(), 1);
        QCOMPARE(s.daemon.calendarClients[0].value("client_id").toString(), QString("9-new.apps.googleusercontent.com"));
        QCOMPARE(s.daemon.calendarClients[0].value("secret").toString(), QString("not-a-real-secret"));
        QTRY_VERIFY(s.shown("calendarClientShown"));
    }

    void aSwitchSavesTheWholeOfCalendar()
    {
        Harness s;
        QVERIFY(s.connected());
        s.openSettings("sources");
        QTRY_VERIFY(s.shown("calendarFocusTime"));
        const auto stored = [&] { return s.daemon.settings.toJson().value("calendar").toObject(); };
        // Two switches at once: the second save must not undo the first.
        s.controller.calendar()->setSwitch("focus_time", true);
        s.controller.calendar()->setCalendarOn("dana@example.com", "team@group.calendar.google.com", true);
        QTRY_COMPARE(stored().value("calendars").toArray().size(), 1);
        QCOMPARE(stored().value("focus_time").toBool(), true);
        QCOMPARE(stored().value("hold").toBool(), true);
        QCOMPARE(stored().value("without_guests").toBool(true), false);
        QCOMPARE(stored().value("before_minutes").toInt(), 10);
        s.controller.calendar()->setSwitch("before", false);
        QTRY_COMPARE(stored().value("before_minutes").toInt(-1), 0);
        QCOMPARE(stored().value("focus_time").toBool(), true);
        QCOMPARE(stored().value("calendars").toArray().size(), 1);
        QVERIFY(s.item("calendarFocusTime")->property("checked").toBool());
    }

    void theCardWithoutAClientShowsTheSteps()
    {
        Harness s;
        s.daemon.calendarWithoutClient();
        QVERIFY(s.connected());
        s.openSettings("sources");
        QTRY_VERIFY(s.shown("calendarSteps"));
        QVERIFY(s.text("calendarSteps").contains("Desktop app"));
        QVERIFY(s.shown("calendarConsole") && s.shown("calendarClientId") && s.shown("calendarSecret"));
        QCOMPARE(s.text("calendarUnverified"), QString("Google will say it has not verified this app. It is your own project."));
        QVERIFY(!s.shown("calendarDisconnect") && !s.shown("calendarAdd"));
        QMetaObject::invokeMethod(s.item("calendarConsole"), "clicked");
        QCOMPARE(s.opener.urls, QList<QUrl>{QUrl("https://console.cloud.google.com/")});
    }

    void anExpiredAccountOffersSignIn()
    {
        Harness s;
        QVERIFY(s.connected());
        s.openSettings("sources");
        QTRY_VERIFY(s.shown("calendarSignIn-dana@work.example"));
        QCOMPARE(s.text("calendarState-dana@work.example"), QString("Sign in again"));
        QCOMPARE(s.text("calendarState-dana@example.com"), QString("Connected"));
        QVERIFY(!s.shown("calendarSignIn-dana@example.com"));
        QVERIFY(s.shown("calendarRemove-dana@example.com"));
        QMetaObject::invokeMethod(s.item("calendarSignIn-dana@work.example"), "clicked");
        QTRY_COMPARE(s.server.countOf("calendar.sign_in"), 1);
    }

    void theTrayEntryStartsAndEndsAHold()
    {
        Harness s;
        QVERIFY(s.connected());
        QTRY_VERIFY(s.trayEntry("Hold notifications for an hour"));
        QVERIFY(!s.trayEntry("Show held notifications"));
        s.trayEntry("Hold notifications for an hour")->trigger();
        QTRY_VERIFY(s.trayEntry("Show held notifications (0)"));
        QCOMPARE(s.daemon.holdStarts, QList<int>{60});
        s.daemon.holdByHand(60, 3);
        QTRY_VERIFY(s.trayEntry("Show held notifications (3)"));
        s.trayEntry("Show held notifications")->trigger();
        QTRY_VERIFY(!s.trayEntry("Show held notifications"));
        QCOMPARE(s.server.countOf("hold.release"), 1);
    }

    void joinOpensTheMeetingsLink()
    {
        Harness s;
        QVERIFY(s.connected());
        s.daemon.calendarFree(48);
        QTRY_COMPARE(s.controller.calendar()->row().value("button").toString(), QString("Join"));
        s.controller.calendar()->actOnRow();
        QCOMPARE(s.opener.urls, QList<QUrl>{QUrl("https://meet.google.com/abc-defg-hij")});
    }

    void theNewNoticesOpenTheirPlaces()
    {
        Harness s;
        QVERIFY(s.connected());
        const auto click = [&] {
            QVERIFY(s.window->lastNotification() && s.window->lastNotification()->defaultAction());
            Q_EMIT s.window->lastNotification()->defaultAction()->activated();
        };
        const int before = s.window->shownNotifications();
        s.daemon.pushNotice("hold_summary", "While you were in <b>Sprint review</b>", "1 agent waits for you.");
        QTRY_COMPARE(s.window->shownNotifications(), before + 1);
        QCOMPARE(s.window->lastNotification()->title(), QString("While you were in &lt;b&gt;Sprint review&lt;/b&gt;"));
        click();
        QCOMPARE(s.controller.section(), QString("questions"));
        s.openSettings("general");
        s.daemon.pushNotice("meeting_soon", "Sprint review in 10 minutes", "2 agents wait for you: api-retry, docs-fix.");
        QTRY_COMPARE(s.window->shownNotifications(), before + 2);
        s.window->hide();
        click();
        QVERIFY(s.window->isVisible());
        QCOMPARE(s.controller.section(), QString("settings"));
        s.server.pushEvent({{"type", "notice"}, {"data", QJsonObject{{"kind", "connector_refused"}, {"title", "A Google login has expired"},
                                                                    {"body", "Sign in again."}, {"session_id", QJsonValue()}, {"connector", "calendar"}}}});
        QTRY_COMPARE(s.window->shownNotifications(), before + 3);
        click();
        QCOMPARE(s.controller.settingsSection(), QString("sources"));
    }

    void withoutTheCapabilityNothingIsShown()
    {
        Harness s(false);
        QVERIFY(s.connected());
        QTest::qWait(300);
        QVERIFY(!s.trayEntry("Hold notifications"));
        QVERIFY(!s.shown("holdRow"));
        s.openSettings("sources");
        QVERIFY(!s.shown("calendarCard"));
        QCOMPARE(s.server.countOf("calendar.accounts") + s.server.countOf("calendar.now") + s.server.countOf("hold.get"), 0);
        // A save of another setting sends no calendar.
        QVERIFY(!s.daemon.settings.toJson().contains("calendar"));
    }
};

int main(int argc, char **argv)
{
    if (!qEnvironmentVariableIsSet("QT_QUICK_BACKEND")) qputenv("QT_QUICK_BACKEND", "software");
    QApplication app(argc, argv);
    QQuickStyle::setStyle(QStringLiteral("org.kde.desktop"));
    TstCalendar test;
    return QTest::qExec(&test, argc, argv);
}
#include "tst_calendar.moc"

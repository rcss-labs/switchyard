// The calendar card, the row above the Inbox and the hold (docs/api.md "Calendar and held notifications").
#include <QApplication>
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QMenu>
#include <QQuickItem>
#include <QQmlComponent>
#include <QQmlContext>
#include <QQmlEngine>
#include <QQuickStyle>
#include <QQuickView>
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

// The app's controller against the fake Core, without a window: what most of this needs, and quickly there.
struct Env {
    QTemporaryDir dir;
    FakeServer server{dir.filePath("core.sock")};
    FakeDaemon daemon{server};
    Opener opener;
    AppController controller;
    explicit Env(const std::function<void(Env &)> &before = {})
    {
        daemon.seedCalendar();
        if (before) before(*this);
        server.listen();
        controller.setLinkOpener(&opener);
        controller.client()->setReconnectDelays(10, 50);
        controller.connectToCore(server.socketPath());
    }
    Calendar *calendar() { return controller.calendar(); }
    bool ready() { return QTest::qWaitFor([&] { return calendar()->listed() && !calendar()->accounts().isEmpty(); }, 5000); }
    int count(const char *method) const { return server.countOf(QLatin1String(method)); }
    QJsonObject stored() const { return daemon.settings.toJson().value("calendar").toObject(); }
    void store(const QString &key, const QJsonValue &value)
    {
        QJsonObject all = daemon.settings.toJson(), calendarSetting = all.value("calendar").toObject();
        calendarSetting.insert(key, value);
        all.insert("calendar", calendarSetting);
        daemon.settings = Settings::fromJson(all);
    }
    QJsonObject lastSaved() const
    {
        QJsonObject out;
        for (const auto &request : server.requests())
            if (request.first == "settings.save") out = request.second.value("settings").toObject();
        return out;
    }
    /// Whether that calendar of the first account is shown as on.
    bool on(int index)
    {
        return calendar()->accounts().value(0).toMap().value("calendars").toList().value(index).toMap().value("on").toBool();
    }
};

QQuickItem *named(QQuickItem *root, const QString &name)
{
    for (auto *i : visualItems(root))
        if (i->objectName() == name) return i;
    return nullptr;
}

/// The card alone, in a view of its own: the whole window is not needed for it.
struct CardView {
    QQuickView view;
    std::unique_ptr<QObject> root;
    explicit CardView(Env &env)
    {
        view.rootContext()->setContextProperty(QStringLiteral("app"), &env.controller);
        QQmlComponent component(view.engine());
        component.setData("import QtQuick\nimport Switchyard\nItem { width: 700; height: 1400; CalendarCard { width: parent.width } }",
                          QUrl(QStringLiteral("qrc:/calendar-test.qml")));
        root.reset(component.create());
        if (!root) qFatal("%s", qPrintable(component.errorString()));
        qobject_cast<QQuickItem *>(root.get())->setParentItem(view.contentItem());
        view.resize(700, 1400);
        view.show();
    }
    QQuickItem *item(const QString &name) { return named(view.contentItem(), name); }
    bool shown(const QString &name) { auto *i = item(name); return i && i->isVisible(); }
    QString text(const QString &name) { auto *i = item(name); return i ? i->property("text").toString() : QString(); }
    bool enabled(const QString &name) { auto *i = item(name); return i && i->isEnabled(); }
    void type(const QString &name, const QString &text)
    {
        item(name)->setProperty("text", text);
        QMetaObject::invokeMethod(item(name), "textEdited");
    }
    void emitOn(const QString &name, const char *signal) { QMetaObject::invokeMethod(item(name), signal); }
};

/// One window for the few tests that need the tray, the notifications and the pages: it is slow to make.
struct Window : Env {
    std::unique_ptr<MainWindow> window;
    Window() : Env()
    {
        window = std::make_unique<MainWindow>(&controller);
        window->setNotificationSender([](KNotification *) {}, [](KNotification *n) { n->deleteLater(); });
        window->resize(1360, 860);
        window->show();
    }
    bool connected() { return QTest::qWaitFor([&] { return controller.connectionState() == "connected" && calendar()->listed(); }, 10000); }
    bool shown(const QString &name) { auto *i = named(window->quickWidget()->quickWindow()->contentItem(), name); return i && i->isVisible(); }
    void openSettings(const QString &name)
    {
        auto *view = window->quickWidget()->rootObject()->findChild<QQuickItem *>("mainView");
        QMetaObject::invokeMethod(view, "openSettings", Q_ARG(QVariant, name));
    }
    QAction *trayEntry(const QString &start)
    {
        for (QAction *a : window->trayMenu()->actions())
            if (a->text().startsWith(start)) return a;
        return nullptr;
    }
    /// A Core with exactly these of the two capabilities, met anew.
    bool meet(bool hold, bool calendarToo)
    {
        daemon.capabilities.removeAll("hold");
        daemon.capabilities.removeAll("calendar");
        if (hold) daemon.capabilities << "hold";
        if (calendarToo) daemon.capabilities << "calendar";
        QJsonObject all = daemon.settings.toJson();
        if (calendarToo) all.insert("calendar", QJsonObject{{"hold", true}});
        else all.remove("calendar");
        daemon.settings = Settings::fromJson(all);
        server.clearLog();
        server.dropClients();
        return QTest::qWaitFor([&] { return count("sessions.list") > 0 && controller.connectionState() == "connected"; }, 5000);
    }
};
}

class TstCalendar : public QObject {
    Q_OBJECT
    std::unique_ptr<Window> m_window;
    Window &window()
    {
        if (!m_window) m_window = std::make_unique<Window>();
        return *m_window;
    }
private slots:
    void initTestCase() { registerSwitchyardQmlTypes(); }
    void cleanupTestCase() { m_window.reset(); }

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
        QTEST(mayOpenSignIn(url), "opens");
    }

    // The connection stays open while Core waits for the browser; Cancel closes it.
    void cancelClosesTheSignInsConnection()
    {
        Env e;
        QVERIFY(e.ready());
        e.calendar()->signIn();
        QTRY_COMPARE(e.opener.urls, QList<QUrl>{QUrl(e.daemon.calendarSignInUrl)});
        QTest::qWait(50);
        QVERIFY(e.calendar()->waiting());
        QCOMPARE(e.daemon.calendarSignInsClosed, 0);
        e.calendar()->cancelSignIn();
        QTRY_COMPARE(e.daemon.calendarCancelled, 1);
        QTRY_VERIFY(!e.calendar()->waiting());
    }

    void anAddressThatIsNotGooglesIsNotOpened()
    {
        Env e;
        e.daemon.calendarSignInUrl = "https://evil.example/";
        QVERIFY(e.ready());
        e.calendar()->signIn();
        QTRY_COMPARE(e.daemon.calendarCancelled, 1);
        QVERIFY(e.opener.urls.isEmpty());
        QVERIFY(e.calendar()->failure().contains("not Google's"));
    }

    void theSignInsConnectionClosesWhenItEnds()
    {
        Env e;
        QVERIFY(e.ready());
        e.calendar()->signIn();
        QTRY_COMPARE(e.opener.urls.size(), 1);
        e.daemon.endSignIn("Sign-in was not finished.");
        QTRY_COMPARE(e.daemon.calendarSignInsClosed, 1);
        QVERIFY(!e.calendar()->waiting());
        QCOMPARE(e.calendar()->signInProblem(), QString("Sign-in was not finished."));
    }

    void aCoreThatRestartsEndsTheSignInAndSaysSo()
    {
        Env e;
        QVERIFY(e.ready());
        e.calendar()->signIn();
        QTRY_COMPARE(e.opener.urls.size(), 1);
        e.server.dropClients();
        QTRY_COMPARE(e.daemon.calendarSignInsClosed, 1);
        QTRY_VERIFY(!e.calendar()->cancellable() && !e.calendar()->waiting());
        QVERIFY(e.ready()); // connected again, and the card is filled
        QVERIFY(e.calendar()->failure().contains("lost"));
    }

    // A list asked before the sign-in began says nothing of it, however late it comes.
    void aLateOldListingDoesNotCloseTheSignIn()
    {
        Env e;
        QVERIFY(e.ready());
        QTest::qWait(50);
        const QJsonObject old = e.daemon.calendarAccounts;
        const int asked = e.count("calendar.accounts");
        e.server.setHandler("calendar.accounts", [](const QJsonObject &) { return FakeReply::defer(); });
        e.calendar()->refresh();
        QTRY_COMPARE(e.count("calendar.accounts"), asked + 1);
        e.calendar()->signIn();
        QTRY_COMPARE(e.opener.urls.size(), 1);
        e.daemon.installCalendar();
        QVERIFY(e.server.release("calendar.accounts", FakeReply::ok(old)));
        QTRY_VERIFY(e.count("calendar.accounts") > asked + 1);
        QTest::qWait(50);
        QVERIFY(e.calendar()->cancellable() && e.calendar()->waiting());
        QCOMPARE(e.daemon.calendarSignInsClosed, 0);
    }

    void theClientWaitsForTheSignInToBeLeft_data()
    {
        QTest::addColumn<QString>("how");
        QTest::newRow("disconnect while it waits") << "disconnect";
        QTest::newRow("save while it waits") << "save";
        QTest::newRow("disconnect after cancel") << "cancel";
    }
    void theClientWaitsForTheSignInToBeLeft()
    {
        QFETCH(QString, how);
        Env e;
        e.daemon.calendarSignInEndsLate = true;
        QVERIFY(e.ready());
        e.calendar()->signIn();
        QTRY_COMPARE(e.opener.urls.size(), 1);
        if (how == "cancel") e.calendar()->cancelSignIn();
        if (how == "save") e.calendar()->setClient("9-new.apps.googleusercontent.com", "not-a-real-secret");
        else e.calendar()->disconnectCalendar();
        QTRY_COMPARE(e.daemon.calendarCancelled, 1);
        QTest::qWait(50);
        QVERIFY(e.daemon.calendarClients.isEmpty());
        QVERIFY(e.calendar()->saving() && !e.calendar()->waiting());
        e.daemon.endSignIn({});
        QTRY_COMPARE(e.daemon.calendarClients.size(), 1);
        QTRY_VERIFY(!e.calendar()->saving());
        QCOMPARE(e.calendar()->failure(), QString());
    }

    void aCancelledSignInIsWaitedForOnlySoLong()
    {
        Env e;
        e.daemon.calendarSignInEndsLate = true;
        QVERIFY(e.ready());
        e.calendar()->setCancelWait(50);
        e.calendar()->signIn();
        QTRY_COMPARE(e.opener.urls.size(), 1);
        e.calendar()->disconnectCalendar();
        QTRY_COMPARE(e.daemon.calendarClients.size(), 1);
        QTRY_COMPARE(e.calendar()->failure(), QString("A sign-in is waiting."));
    }

    // Core removes the stored secret when a save has none: a second Enter must not send one.
    void aSecondSubmitSendsNothing()
    {
        Env e;
        e.daemon.calendarClientDeferred = true;
        e.daemon.calendarWithoutClient();
        CardView card(e);
        QTRY_VERIFY(card.shown("calendarClientId"));
        card.type("calendarClientId", "9-new.apps.googleusercontent.com");
        card.type("calendarSecret", "not-a-real-secret");
        card.emitOn("calendarSecret", "accepted");
        card.emitOn("calendarSecret", "accepted");
        card.emitOn("calendarClientId", "accepted");
        e.calendar()->setClient("9-new.apps.googleusercontent.com", "");
        QTRY_COMPARE(e.daemon.calendarClients.size(), 1);
        QTest::qWait(50);
        QCOMPARE(e.daemon.calendarClients.size(), 1);
        QCOMPARE(e.daemon.calendarClients[0].value("secret").toString(), QString("not-a-real-secret"));
    }

    void theSecretIsSentOnceAndNotKept()
    {
        Env e;
        e.daemon.calendarWithoutClient();
        CardView card(e);
        QTRY_VERIFY(card.shown("calendarClientId"));
        QCOMPARE(card.item("calendarSecret")->property("echoMode").toInt(), 2); // TextInput.Password
        card.type("calendarClientId", "  9-new.apps.googleusercontent.com ");
        card.type("calendarSecret", " not-a-real-secret ");
        card.emitOn("calendarClientSave", "clicked");
        QCOMPARE(card.text("calendarSecret"), QString());
        QTRY_COMPARE(e.daemon.calendarClients.size(), 1);
        QCOMPARE(e.daemon.calendarClients[0].value("client_id").toString(), QString("9-new.apps.googleusercontent.com"));
        QCOMPARE(e.daemon.calendarClients[0].value("secret").toString(), QString("not-a-real-secret"));
        QTRY_VERIFY(card.shown("calendarClientShown"));
    }

    void anEmptySecretIsSaidAndAFailedSaveAsksForItAgain()
    {
        Env e;
        QVERIFY(e.ready());
        CardView card(e);
        QTRY_VERIFY(card.shown("calendarChange"));
        card.emitOn("calendarChange", "clicked");
        QTRY_COMPARE(card.text("calendarSecretHint"), QString("Without a secret the stored one is removed."));
        QVERIFY(card.enabled("calendarClientSave"));
        card.type("calendarSecret", "not-a-real-secret");
        QCOMPARE(card.text("calendarSecretHint"), QString());

        e.daemon.calendarClientFailure = {-32004, "The key store cannot be written."};
        card.emitOn("calendarClientSave", "clicked");
        QTRY_COMPARE(card.text("calendarSecretHint"), QString("Paste the secret again."));
        QCOMPARE(card.text("calendarSecret"), QString());
        QVERIFY(!card.enabled("calendarClientSave"));
        card.emitOn("calendarClientId", "accepted");
        QTest::qWait(50);
        QCOMPARE(e.daemon.calendarClients.size(), 1);
        // Typed and taken back: an empty one is what the owner means.
        card.type("calendarSecret", "");
        QVERIFY(card.enabled("calendarClientSave"));
        e.daemon.calendarClientFailure.reset();
        card.emitOn("calendarClientSave", "clicked");
        QTRY_COMPARE(e.daemon.calendarClients.size(), 2);
        QVERIFY(!e.daemon.calendarClients[1].contains("secret"));
    }

    void leavingThePageEndsTheChange()
    {
        Env e;
        QVERIFY(e.ready());
        CardView card(e);
        QTRY_VERIFY(card.shown("calendarChange"));
        card.emitOn("calendarChange", "clicked");
        card.type("calendarSecret", "not-a-real-secret");
        auto *page = qobject_cast<QQuickItem *>(card.root.get());
        page->setVisible(false);
        page->setVisible(true);
        QTRY_VERIFY(card.shown("calendarClientShown"));
        QVERIFY(!card.shown("calendarClientId"));
        QCOMPARE(card.text("calendarSecret"), QString());
    }

    void errorsAreShownAndNoFormWithoutAnAnswer()
    {
        Env e([](Env &env) {
            env.server.setHandler("calendar.accounts", [](const QJsonObject &) { return FakeReply::error(-32603, "no key store"); });
        });
        CardView card(e);
        QTRY_VERIFY(card.shown("calendarFailure"));
        QVERIFY(card.text("calendarFailure").contains("no key store"));
        QVERIFY(!card.shown("calendarSteps") && !card.shown("calendarClientId"));
        e.daemon.installCalendar();
        e.daemon.calendarWithoutClient();
        QTRY_VERIFY(card.shown("calendarSteps"));
        QVERIFY(!card.shown("calendarFailure"));
        e.server.setHandler("calendar.now", [](const QJsonObject &) { return FakeReply::error(-32603, "no clock"); });
        e.calendar()->refresh();
        QTRY_VERIFY(card.text("calendarFailure").contains("no clock"));
    }

    void anActionLostWithTheConnectionSaysSo()
    {
        Env e;
        QVERIFY(e.ready());
        e.server.setHandler("calendar.remove_account", [](const QJsonObject &) { return FakeReply::defer(); });
        e.calendar()->removeAccount("dana@example.com");
        QTRY_COMPARE(e.count("calendar.remove_account"), 1);
        e.server.dropClients();
        QTRY_VERIFY(!e.calendar()->listed());
        QVERIFY(e.ready());
        QVERIFY(e.calendar()->failure().contains("lost"));
    }

    // The app counts by itself: no event comes for a minute that passed.
    void theRowCountsByItsOwnClock()
    {
        Env e;
        QVERIFY(e.ready());
        QDateTime clock = QDateTime::currentDateTimeUtc();
        e.calendar()->setClock([&clock] { return clock; }, 10);
        e.daemon.calendarFree(48);
        QTRY_VERIFY(e.calendar()->row().value("text").toString().startsWith("Free for 4"));
        const int asked = e.count("calendar.now");
        clock = clock.addSecs(20 * 60);
        QTRY_VERIFY(e.calendar()->row().value("text").toString().startsWith("Free for 2"));
        QCOMPARE(e.count("calendar.now"), asked);
        e.calendar()->setClock([] { return QDateTime::currentDateTimeUtc(); }, 10000);
    }

    void joinOpensTheMeetingsLink()
    {
        Env e;
        QVERIFY(e.ready());
        e.daemon.calendarFree(48);
        QTRY_COMPARE(e.calendar()->row().value("button").toString(), QString("Join"));
        e.calendar()->actOnRow();
        QCOMPARE(e.opener.urls, QList<QUrl>{QUrl("https://meet.google.com/abc-defg-hij")});
    }

    void aChangeAsksOnceAndNoMore()
    {
        Env e;
        QVERIFY(e.ready());
        QTest::qWait(50);
        const int accounts = e.count("calendar.accounts"), now = e.count("calendar.now");
        e.daemon.calendarChanged();
        QTRY_COMPARE(e.count("calendar.accounts"), accounts + 1);
        QTest::qWait(100);
        QCOMPARE(e.count("calendar.accounts"), accounts + 1);
        QCOMPARE(e.count("calendar.now"), now + 1);
    }

    void whatCoreSendsAsOnWinsAndAnEditOnItsWayLiesOverIt()
    {
        Env e;
        // A choice that is stored, and a listing that says otherwise.
        e.store("calendars", QJsonArray{QJsonObject{{"account", "dana@example.com"}, {"id", "team@group.calendar.google.com"}, {"on", false}}});
        QVERIFY(e.ready());
        QJsonObject accounts = e.daemon.calendarAccounts;
        QJsonArray list = accounts.value("accounts").toArray();
        QJsonObject first = list.at(0).toObject();
        QJsonArray calendars = first.value("calendars").toArray();
        QJsonObject team = calendars.at(1).toObject();
        team.insert("on", true);
        calendars.replace(1, team);
        first.insert("calendars", calendars);
        list.replace(0, first);
        accounts.insert("accounts", list);
        e.daemon.calendarAccounts = accounts;
        e.daemon.calendarChanged();
        QTRY_VERIFY(e.on(1));
        // Another app switched focus time.
        e.store("focus_time", true);
        e.calendar()->refresh();
        QTRY_VERIFY(e.calendar()->switches().value("focus_time").toBool());

        e.server.setHandler("settings.save", [](const QJsonObject &) { return FakeReply::defer(); });
        e.calendar()->setCalendarOn("dana@example.com", "holidays@group.v.calendar.google.com", true);
        QTRY_COMPARE(e.count("settings.save"), 1);
        const int asked = e.count("calendar.accounts");
        e.calendar()->refresh();
        QTRY_COMPARE(e.count("calendar.accounts"), asked + 1);
        QTest::qWait(50);
        QVERIFY(e.on(2));
        QVERIFY(e.server.release("settings.save", FakeReply::error(-32602, "no")));
        QTRY_VERIFY(!e.on(2));
        QCOMPARE(e.calendar()->failure(), QString("no"));
    }

    void aSwitchSavesTheWholeOfCalendarAndNothingElse()
    {
        Env e;
        QVERIFY(e.ready());
        CardView card(e);
        QTRY_VERIFY(card.shown("calendarFocusTime"));
        QTest::qWait(50);
        // Changed by another app since this one last read it.
        e.store("without_guests", true);
        // Two switches at once: the second save must not undo the first.
        e.calendar()->setSwitch("focus_time", true);
        e.calendar()->setCalendarOn("dana@example.com", "team@group.calendar.google.com", true);
        QTRY_COMPARE(e.stored().value("calendars").toArray().size(), 1);
        QCOMPARE(e.stored().value("focus_time").toBool(), true);
        QCOMPARE(e.stored().value("without_guests").toBool(), true);
        QCOMPARE(e.stored().value("hold").toBool(), true);
        QCOMPARE(e.stored().value("before_minutes").toInt(), 10);
        QCOMPARE(e.lastSaved().keys(), QStringList{"calendar"});
        QCOMPARE(e.lastSaved().value("calendar").toObject().size(), 5);
        e.calendar()->setSwitch("before", false);
        QTRY_COMPARE(e.stored().value("before_minutes").toInt(-1), 0);
        QCOMPARE(e.stored().value("focus_time").toBool(), true);
        QVERIFY(card.item("calendarFocusTime")->property("checked").toBool());
    }

    // The Save bar of the other settings does not put back an older `calendar`.
    void theSaveBarLeavesCalendarOut()
    {
        Env e;
        QVERIFY(e.ready());
        e.store("focus_time", true);
        e.controller.saveSettings({{"scratch_root", "~/elsewhere"}}, QJSValue());
        QTRY_COMPARE(e.count("settings.save"), 1);
        QCOMPARE(e.lastSaved().value("scratch_root").toString(), QString("~/elsewhere"));
        QVERIFY(!e.lastSaved().contains("calendar"));
        QVERIFY(e.stored().value("focus_time").toBool());
    }

    void theCardWithoutAClientShowsTheSteps()
    {
        Env e;
        e.daemon.calendarWithoutClient();
        CardView card(e);
        QTRY_VERIFY(card.shown("calendarSteps"));
        QVERIFY(card.text("calendarSteps").contains("Desktop app"));
        QVERIFY(card.shown("calendarConsole") && card.shown("calendarClientId") && card.shown("calendarSecret"));
        QCOMPARE(card.text("calendarUnverified"), QString("Google will say it has not verified this app. It is your own project."));
        QVERIFY(!card.shown("calendarDisconnect") && !card.shown("calendarAdd"));
        card.emitOn("calendarConsole", "clicked");
        QCOMPARE(e.opener.urls, QList<QUrl>{QUrl("https://console.cloud.google.com/")});
    }

    void anExpiredAccountOffersSignIn()
    {
        Env e;
        CardView card(e);
        QTRY_VERIFY(card.shown("calendarSignIn-dana@work.example"));
        QCOMPARE(card.text("calendarState-dana@work.example"), QString("Sign in again"));
        QCOMPARE(card.text("calendarState-dana@example.com"), QString("Connected"));
        QVERIFY(!card.shown("calendarSignIn-dana@example.com"));
        QVERIFY(card.shown("calendarRemove-dana@example.com"));
        card.emitOn("calendarSignIn-dana@work.example", "clicked");
        QTRY_COMPARE(e.count("calendar.sign_in"), 1);
    }

    void theTrayEntryStartsAndEndsAHold()
    {
        Window &w = window();
        QVERIFY(w.connected());
        QTRY_VERIFY(w.trayEntry("Hold notifications for an hour"));
        QVERIFY(!w.trayEntry("Show held notifications"));
        w.trayEntry("Hold notifications for an hour")->trigger();
        QTRY_VERIFY(w.trayEntry("Show held notifications (0)"));
        QVERIFY(!w.trayEntry("Hold notifications for an hour"));
        QCOMPARE(w.daemon.holdStarts, QList<int>{60});
        w.daemon.holdByHand(60, 3);
        QTRY_VERIFY(w.trayEntry("Show held notifications (3)"));
        w.trayEntry("Show held notifications")->trigger();
        QTRY_VERIFY(w.trayEntry("Hold notifications for an hour"));
        QVERIFY(!w.trayEntry("Show held notifications"));
        QCOMPARE(w.count("hold.release"), 1);
    }

    void theNewNoticesOpenTheirPlaces()
    {
        Window &s = window();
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

    // Last: it changes what the window's Core can do.
    void withoutTheCapabilityNothingIsShown()
    {
        Window &w = window();
        QVERIFY(w.connected());
        QVERIFY(w.meet(false, false));
        QTest::qWait(100);
        QVERIFY(!w.trayEntry("Hold notifications") && !w.trayEntry("Show held"));
        QVERIFY(!w.shown("holdRow"));
        w.openSettings("sources");
        QVERIFY(!w.shown("calendarCard"));
        // A save of another setting sends no calendar.
        w.controller.saveSettings({{"scratch_root", "~/elsewhere"}}, QJSValue());
        QTRY_COMPARE(w.count("settings.save"), 1);
        QVERIFY(!w.lastSaved().contains("calendar"));
        QCOMPARE(w.count("calendar.accounts") + w.count("calendar.now") + w.count("hold.get"), 0);

        QVERIFY(w.meet(true, false));
        QTRY_VERIFY(w.trayEntry("Hold notifications for an hour"));
        QTest::qWait(100);
        QVERIFY(!w.shown("calendarCard"));
        QCOMPARE(w.count("calendar.accounts") + w.count("calendar.now"), 0);

        QVERIFY(w.meet(false, true));
        QTRY_VERIFY(w.shown("calendarCard"));
        QVERIFY(!w.trayEntry("Hold notifications") && !w.trayEntry("Show held"));
        QCOMPARE(w.count("hold.get"), 0);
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

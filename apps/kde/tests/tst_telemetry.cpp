// The page "Telemetry" (docs/api.md "Telemetry") as the owner sees it, against the fake Core. A QML warning fails a test.
// With SY_SCREENSHOT_DIR set it also takes the pictures of the page; SY_COLOR_SCHEME=light|dark chooses the colours.
#include <QClipboard>
#include <QJsonArray>
#include <QQuickItem>
#include <QQuickStyle>
#include <QQuickWidget>
#include <QQuickWindow>
#include <QTemporaryDir>
#include <QtTest>

#include "app/appcontroller.h"
#include "app/mainwindow.h"
#include "app/terminalslot.h"
#include "app/themeapplier.h"
#include "testing/fakedaemon.h"
#include "testing/fakeserver.h"

using namespace sy;

static QStringList g_qmlWarnings;
static QtMessageHandler g_previous = nullptr;
static void captureQmlWarnings(QtMsgType type, const QMessageLogContext &ctx, const QString &msg)
{
    if (type != QtDebugMsg && type != QtInfoMsg && (msg.contains(".qml") || msg.contains("qrc:/") || QByteArray(ctx.category).startsWith("qt.qml")))
        g_qmlWarnings << msg;
    if (g_previous) g_previous(type, ctx, msg);
}

static const auto kRefusal = QStringLiteral("Use https, or http to this computer.");

static QList<QQuickItem *> visualItems(QQuickItem *root)
{
    QList<QQuickItem *> out;
    for (auto *child : root->childItems()) { out << child; out << visualItems(child); }
    return out;
}

/// A request body as Core builds it, on one line, with this many figures.
static QString bodyOf(int figures)
{
    QJsonArray points;
    for (int i = 0; i < figures; ++i)
        points << QJsonObject{{"timeUnixNano", "1798293910000000000"}, {"asInt", QString::number(i)},
                              {"attributes", QJsonArray{QJsonObject{{"key", "state"}, {"value", QJsonObject{{"stringValue", "working"}}}}}}};
    const QJsonObject metric{{"name", "switchyard.agents"}, {"gauge", QJsonObject{{"dataPoints", points}}}};
    const QJsonObject body{{"resourceMetrics", QJsonArray{QJsonObject{{"scopeMetrics", QJsonArray{QJsonObject{{"metrics", QJsonArray{metric}}}}}}}}};
    return QString::fromUtf8(QJsonDocument(body).toJson(QJsonDocument::Compact));
}

static QJsonObject stored(const QString &endpoint = "http://localhost:4318", bool on = false, const QString &codex = "auto")
{
    return {{"on", on}, {"endpoint", endpoint},
            {"names", QJsonObject{{"agents", false}, {"repositories", false}, {"hosts", false}, {"custom_tools", false}}},
            {"own", QJsonObject{{"claude", "auto"}, {"codex", codex}}}};
}

struct Page {
    QTemporaryDir dir;
    FakeServer server{dir.filePath("core.sock")};
    FakeDaemon daemon{server};
    AppController controller;
    std::unique_ptr<MainWindow> window;
    explicit Page(const QJsonObject &telemetry = stored(), bool capable = true)
    {
        daemon.seedDemo();
        if (capable) {
            daemon.capabilities << "telemetry";
            daemon.settings.received.insert("telemetry", telemetry);
        }
        server.listen();
        window = std::make_unique<MainWindow>(&controller);
        window->resize(1360, 860);
        window->show();
        controller.connectToCore(server.socketPath());
    }
    bool connected() { return QTest::qWaitFor([&] { return controller.connectionState() == "connected" && controller.agentCount() > 0; }, 30000); }
    QQuickItem *mainView() { return window->quickWidget()->rootObject()->findChild<QQuickItem *>("mainView"); }
    QQuickItem *item(const QString &name)
    {
        for (auto *found : visualItems(window->quickWidget()->quickWindow()->contentItem()))
            if (found->objectName() == name) return found;
        return window->quickWidget()->rootObject()->findChild<QQuickItem *>(name);
    }
    bool shown(const QString &name) { auto *found = item(name); return found && found->isVisible(); }
    QString text(const QString &name) { auto *found = item(name); return found && found->isVisible() ? found->property("text").toString() : QString(); }
    void go(const QString &section)
    {
        QMetaObject::invokeMethod(mainView(), "openSettings", Q_ARG(QVariant, section));
        QTest::qWait(150);
    }
    bool open()
    {
        go("telemetry");
        return QTest::qWaitFor([&] { return shown("telemetryPane") && item("telemetryAddress")->property("text").toString() != ""; }, 5000)
            && QTest::qWaitFor([&] { return shown("telemetryState"); }, 5000);
    }
    void press(const QString &name) { QMetaObject::invokeMethod(item(name), "clicked"); }
    void flip(const QString &name) { QMetaObject::invokeMethod(item(name), "toggle"); }
    void type(const QString &name, const QString &value) { item(name)->setProperty("text", value); }
    void previewIs(const QString &body)
    {
        server.setHandler("telemetry.preview", [body](const QJsonObject &) {
            return FakeReply::ok(QJsonObject{{"path", "/v1/metrics"}, {"body", body}});
        });
    }
    QPoint middleOf(const QString &name)
    {
        auto *found = item(name);
        return found->mapToScene(QPointF(found->width() / 2, found->height() / 2)).toPoint();
    }
    void status(const QJsonObject &answer)
    {
        server.setHandler("telemetry.status", [answer](const QJsonObject &) { return FakeReply::ok(answer); });
    }
    /// What the last settings.save sent.
    QJsonObject saved() const
    {
        const auto requests = server.requests();
        for (auto it = requests.crbegin(); it != requests.crend(); ++it)
            if (it->first == "settings.save") return it->second.value("settings").toObject();
        return {};
    }
    void shot(const QString &name)
    {
        QTest::qWait(300);
        const QString to = qEnvironmentVariable("SY_SCREENSHOT_DIR");
        QDir().mkpath(to);
        QVERIFY(window->grab().save(to + "/" + name + ".png"));
    }
};

class TstTelemetry : public QObject {
    Q_OBJECT
private slots:
    void init() { g_qmlWarnings.clear(); }
    void cleanup() { QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join('\n'))); }

    void the_page_is_offered_only_with_the_capability()
    {
        {
            Page older(stored(), false);
            QVERIFY(older.connected());
            older.go("telemetry");
            QVERIFY(older.shown("settingsTab-general"));
            QVERIFY(!older.shown("settingsTab-telemetry"));
            QVERIFY(!older.shown("telemetryPane"));
            QCOMPARE(older.server.countOf("telemetry.status"), 0);
        }
        Page p;
        QVERIFY(p.connected());
        QVERIFY(p.open());
        QVERIFY(p.shown("settingsTab-telemetry"));
    }

    void a_save_sends_telemetry_and_nothing_else()
    {
        QJsonObject was = stored("http://127.0.0.1:4318", false, "later");
        was.insert("new_in_core", 7);
        Page p(was);
        QVERIFY(p.connected());
        QVERIFY(p.open());
        QVERIFY(!p.shown("telemetrySave"));
        QCOMPARE(p.item("telemetryOwn-codex")->property("displayText").toString(), QString("later"));
        p.flip("telemetrySwitch");
        p.flip("telemetryNames-agents");
        p.flip("telemetryNames-custom_tools");
        p.type("telemetryAddress", "https://collector.example");
        QTRY_VERIFY(p.shown("telemetrySave"));
        const int asked = p.server.countOf("telemetry.status");
        p.press("telemetrySave");
        QTRY_COMPARE(p.server.countOf("settings.save"), 1);
        QJsonObject wanted = stored("https://collector.example", true, "later");
        wanted.insert("names", QJsonObject{{"agents", true}, {"repositories", false}, {"hosts", false}, {"custom_tools", true}});
        wanted.insert("new_in_core", 7);
        QCOMPARE(p.saved(), (QJsonObject{{"telemetry", wanted}}));
        QTRY_VERIFY(!p.shown("telemetrySave"));
        QTRY_VERIFY(p.server.countOf("telemetry.status") > asked);
        QCOMPARE(p.item("telemetryAddress")->property("text").toString(), QString("https://collector.example"));
        QVERIFY(p.item("telemetrySwitch")->property("checked").toBool());
    }

    void a_refused_address_is_said_beside_the_field()
    {
        {
        Page p;
        QVERIFY(p.connected());
        p.server.setHandler("settings.save", [](const QJsonObject &) { return FakeReply::error(error_code::InvalidParams, kRefusal); });
        QVERIFY(p.open());
        p.type("telemetryAddress", "http://example.com");
        QTRY_VERIFY(p.shown("telemetrySave"));
        p.press("telemetrySave");
        QTRY_COMPARE(p.text("telemetryAddressProblem"), kRefusal);
        QVERIFY(p.shown("telemetrySave"));
        p.type("telemetryAddress", "http://example.org");
        QTRY_VERIFY(!p.shown("telemetryAddressProblem"));
        }

        // A stored address that is refused does not block switching off: it is sent as it is stored.
        Page q(stored("http://example.com", true));
        QVERIFY(q.connected());
        QVERIFY(q.open());
        q.flip("telemetrySwitch");
        QTRY_VERIFY(q.shown("telemetrySave"));
        q.press("telemetrySave");
        QTRY_COMPARE(q.saved().value("telemetry").toObject(), stored("http://example.com", false));
        QTRY_VERIFY(!q.shown("telemetrySave"));
    }

    /// `settings.save` replaces `telemetry` whole: only what was changed here may win over what is stored by now.
    void a_save_keeps_what_another_app_stored_meanwhile()
    {
        Page p(stored("http://localhost:4318", true));
        QVERIFY(p.connected());
        QVERIFY(p.open());
        p.flip("telemetryNames-agents");
        QTRY_VERIFY(p.shown("telemetrySave"));
        // Another app switches off and changes an overrule; no event tells this one.
        p.daemon.settings.received.insert("telemetry", stored("https://other.example", false, "leave"));
        p.press("telemetrySave");
        QTRY_COMPARE(p.server.countOf("settings.save"), 1);
        QJsonObject wanted = stored("https://other.example", false, "leave");
        wanted.insert("names", QJsonObject{{"agents", true}, {"repositories", false}, {"hosts", false}, {"custom_tools", false}});
        QCOMPARE(p.saved(), (QJsonObject{{"telemetry", wanted}}));
        QTRY_VERIFY(!p.shown("telemetrySave"));
        QVERIFY(!p.item("telemetrySwitch")->property("checked").toBool());
    }

    void test_and_the_preview_say_that_they_use_what_is_saved()
    {
        Page p;
        QVERIFY(p.connected());
        QVERIFY(p.open());
        QVERIFY(!p.shown("telemetryUnsaved"));
        p.flip("telemetryNames-hosts");
        QTRY_COMPARE(p.text("telemetryUnsaved"), QString("Test and the preview use what is saved."));
        p.press("telemetryShow");
        QTRY_COMPARE(p.text("telemetryPreviewUnsaved"), QString("Test and the preview use what is saved."));
        p.press("telemetryDiscard");
        QTRY_VERIFY(!p.shown("telemetryUnsaved"));
        QVERIFY(!p.shown("telemetryPreviewUnsaved"));
    }

    void a_click_in_a_long_preview_stays_where_it_is()
    {
        Page p;
        QVERIFY(p.connected());
        p.window->resize(960, 640);
        const QString body = bodyOf(200);
        p.previewIs(body);
        QVERIFY(p.open());
        p.press("telemetryShow");
        QTRY_COMPARE(p.text("telemetryPreviewBody"), body);
        QTest::qWait(300);
        auto *scroll = p.item("telemetryPreviewScroll");
        QVERIFY(scroll);
        const double height = scroll->height(), content = scroll->property("contentHeight").toDouble();
        QVERIFY2(height > 100 && height < 420, qPrintable(QString::number(height)));
        QVERIFY(content > height * 4);
        QCOMPARE(scroll->property("contentY").toDouble(), 0.0); // it opens at the start
        for (const double at : {content / 2, content - height, 10.0}) {
            scroll->setProperty("contentY", at);
            QTest::qWait(100);
            const QPointF corner = scroll->mapToScene(QPointF(0, 0));
            QTest::mouseClick(p.window->quickWidget(), Qt::LeftButton, {}, p.middleOf("telemetryPreviewScroll"));
            QTest::qWait(150);
            QCOMPARE(scroll->property("contentY").toDouble(), at);
            QCOMPARE(scroll->mapToScene(QPointF(0, 0)), corner); // nor did the dialog move
        }
        QCOMPARE(scroll->height(), height);
    }

    void a_preview_of_a_megabyte_does_not_freeze()
    {
        Page p;
        QVERIFY(p.connected());
        const QString body = "{\"x\":\"" + QString(1024 * 1024, 'a') + "\"}";
        p.previewIs(body);
        QVERIFY(p.open());
        QElapsedTimer took;
        took.start();
        p.press("telemetryShow");
        QTRY_VERIFY_WITH_TIMEOUT(!p.text("telemetryPreviewBody").isEmpty(), 60000);
        p.window->grab();
        const qint64 ms = took.elapsed();
        qInfo() << "1 MB preview shown after" << ms << "ms";
        QVERIFY2(ms < 5000, qPrintable(QString::number(ms)));
        QVERIFY(p.shown("telemetryPreviewCut"));
        QVERIFY(body.startsWith(p.text("telemetryPreviewBody")));
        p.press("telemetryPreviewCopy");
        QTRY_COMPARE(QGuiApplication::clipboard()->text().size(), body.size());
    }

    void a_refused_address_does_not_keep_telemetry_on()
    {
        Page p(stored("http://localhost:4318", true));
        QVERIFY(p.connected());
        p.server.setHandler("settings.save", [&p](const QJsonObject &params) {
            const QJsonObject sent = params.value("settings").toObject().value("telemetry").toObject();
            if (sent.value("endpoint").toString() == "http://example.com") return FakeReply::error(error_code::InvalidParams, kRefusal);
            p.daemon.settings.received.insert("telemetry", sent);
            return FakeReply::ok(p.daemon.settings.toJson());
        });
        QVERIFY(p.open());
        p.flip("telemetrySwitch");
        p.type("telemetryAddress", "http://example.com");
        QTRY_VERIFY(p.shown("telemetrySave"));
        p.press("telemetrySave");
        QTRY_COMPARE(p.server.countOf("settings.save"), 2);
        QCOMPARE(p.saved().value("telemetry").toObject(), stored("http://localhost:4318", false));
        QTRY_COMPARE(p.text("telemetryAddressProblem"), kRefusal);
        QCOMPARE(p.text("telemetrySaveState"), QString("Switched off. The address was not saved."));
        QCOMPARE(p.item("telemetryAddress")->property("text").toString(), QString("http://example.com"));
        QVERIFY(!p.item("telemetrySwitch")->property("checked").toBool());
    }

    /// Off already: there is nothing to switch off, so the refused address is not traded for the stored one.
    void a_refused_address_stays_when_telemetry_is_off_already()
    {
        Page p;
        QVERIFY(p.connected());
        p.server.setHandler("settings.save", [](const QJsonObject &) { return FakeReply::error(error_code::InvalidParams, kRefusal); });
        QVERIFY(p.open());
        p.flip("telemetryNames-agents");
        p.type("telemetryAddress", "http://example.com");
        QTRY_VERIFY(p.shown("telemetrySave"));
        p.press("telemetrySave");
        QTRY_COMPARE(p.text("telemetryAddressProblem"), kRefusal);
        QTest::qWait(200);
        QCOMPARE(p.server.countOf("settings.save"), 1);
        QCOMPARE(p.item("telemetryAddress")->property("text").toString(), QString("http://example.com"));
        QCOMPARE(p.text("telemetrySaveState"), QString("Not saved. See the address."));
    }

    void the_settings_are_read_again_when_the_page_is_shown()
    {
        Page p(stored("http://localhost:4318", true));
        QVERIFY(p.connected());
        QVERIFY(p.open());
        p.flip("telemetryNames-agents");
        p.go("general");
        p.daemon.settings.received.insert("telemetry", stored("https://other.example", false));
        p.go("telemetry");
        QTRY_COMPARE(p.item("telemetryAddress")->property("text").toString(), QString("https://other.example"));
        QVERIFY(!p.item("telemetrySwitch")->property("checked").toBool());
        QVERIFY(p.item("telemetryNames-agents")->property("checked").toBool()); // the draft stays
        QVERIFY(p.shown("telemetrySave"));
        QCOMPARE(p.server.countOf("settings.save"), 0);
    }

    void an_overrule_is_chosen_in_the_list()
    {
        Page p;
        QVERIFY(p.connected());
        QVERIFY(p.open());
        auto *list = p.item("telemetryOwn-claude");
        list->forceActiveFocus(Qt::TabFocusReason);
        QTest::keyClick(p.window->quickWidget(), Qt::Key_Down);
        QTRY_COMPARE(list->property("displayText").toString(), QString("Send anyway"));
        QTRY_VERIFY(p.shown("telemetrySave"));
        p.press("telemetrySave");
        QTRY_COMPARE(p.saved().value("telemetry").toObject().value("own").toObject(), (QJsonObject{{"claude", "send"}, {"codex", "auto"}}));
        QTRY_VERIFY(!p.shown("telemetrySave"));
        QCOMPARE(p.item("telemetryOwn-claude")->property("displayText").toString(), QString("Send anyway"));
    }

    void a_late_older_answer_is_not_shown()
    {
        Page p;
        QVERIFY(p.connected());
        p.server.setHandler("telemetry.status", [](const QJsonObject &) { return FakeReply::defer(); });
        p.go("telemetry");
        QTRY_COMPARE(p.server.countOf("telemetry.status"), 1);
        p.status({{"state", "off"}});
        p.go("general");
        p.go("telemetry");
        QTRY_COMPARE(p.text("telemetryState"), QString("Off. Nothing is sent."));
        QVERIFY(p.server.release("telemetry.status", FakeReply::ok(QJsonObject{{"state", "paused"}})));
        QTest::qWait(200);
        QCOMPARE(p.text("telemetryState"), QString("Off. Nothing is sent."));
    }

    void a_failed_status_call_has_a_line_of_its_own()
    {
        Page p;
        QVERIFY(p.connected());
        p.status({{"state", "problem"}, {"problem", "The collector did not accept the data: no"}});
        QVERIFY(p.open());
        QVERIFY(!p.shown("telemetryStatusError"));
        p.server.setHandler("telemetry.status", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "<b>busy</b>"); });
        p.go("general");
        p.go("telemetry");
        QTRY_COMPARE(p.text("telemetryStatusError"), QString("Could not read the status: <b>busy</b>"));
        QCOMPARE(p.text("telemetryProblem"), QString("The collector did not accept the data: no"));
        QCOMPARE(p.item("telemetryStatusError")->property("textFormat").toInt(), int(Qt::PlainText));
        QCOMPARE(p.item("telemetryStatusError")->property("color"), p.item("telemetryProblem")->property("color"));
    }

    void the_status_line_says_each_state()
    {
        Page p;
        QVERIFY(p.connected());
        QVERIFY(p.open());
        QTRY_COMPARE(p.text("telemetryState"), QString("Off. Nothing is sent."));
        const auto again = [&](const QJsonObject &answer) {
            p.status(answer);
            p.go("general");
            p.go("telemetry");
        };
        const QString at = "2026-12-20T14:05:10Z", next = "2026-12-20T14:06:10Z";
        const auto local = [](const QString &time) {
            return QLocale(QLocale::English).toString(QDateTime::fromString(time, Qt::ISODate).toLocalTime(), "d MMM HH:mm:ss");
        };
        again({{"state", "ok"}, {"last_sent_at", at}, {"last_answer", "200"}, {"figures", 212}});
        QTRY_COMPARE(p.text("telemetryState"), QString("Last sent %1 \u00b7 212 figures \u00b7 the collector said 200").arg(local(at)));
        QVERIFY(!p.shown("telemetryProblem"));

        const QString silent = "The collector does not answer. The figures are kept; next try 14:06.";
        again({{"state", "waiting"}, {"problem", silent}, {"next_try_at", next}, {"figures", 0}});
        QTRY_COMPARE(p.text("telemetryState"), QString("Waiting to send again \u00b7 next try %1").arg(local(next)));
        QCOMPARE(p.text("telemetryProblem"), silent);

        const QString refused = "The collector did not accept the data: <b>no</b>";
        again({{"state", "problem"}, {"problem", refused}, {"last_sent_at", at}, {"last_answer", "400"}, {"figures", 1}, {"without_names", true}});
        QTRY_COMPARE(p.text("telemetryState"), QString("Not accepted \u00b7 last sent %1 \u00b7 1 figure \u00b7 the collector said 400").arg(local(at)));
        QCOMPARE(p.text("telemetryProblem"), refused);
        QCOMPARE(p.item("telemetryProblem")->property("textFormat").toInt(), int(Qt::PlainText));
        QVERIFY(p.shown("telemetryWithoutNames"));

        again({{"state", "paused"}, {"figures", 0}});
        QTRY_COMPARE(p.text("telemetryState"), QString("paused"));
    }

    void a_tool_that_sends_its_own_says_what_is_left_out()
    {
        Page p;
        QVERIFY(p.connected());
        QVERIFY(p.open());
        QTRY_COMPARE(p.text("telemetryToolSays-claude"), QString("Sends its own (settings.json: CLAUDE_CODE_ENABLE_TELEMETRY)"));
        QCOMPARE(p.text("telemetryToolLeaves-claude"), QString("Tokens and cost left out"));
        QCOMPARE(p.text("telemetryToolSays-codex"), QString("Does not send its own"));
        QVERIFY(!p.shown("telemetryToolLeaves-codex"));
        QCOMPARE(p.item("telemetryOwn-claude")->property("displayText").toString(), QString("By itself"));

        p.status({{"state", "off"}, {"tools", QJsonArray{
            QJsonObject{{"agent", "claude"}, {"sends_itself", true}, {"why", "environment: OTEL_LOGS_EXPORTER"}, {"leaves", QJsonArray{"tool_calls"}}},
            QJsonObject{{"agent", "codex"}, {"sends_itself", true}, {"why", "config.toml: otel.exporter"}, {"leaves", QJsonArray{}}},
            QJsonObject{{"agent", "moonshot"}, {"sends_itself", true}, {"why", "its config"}, {"leaves", QJsonArray{"tokens", "traces"}}}}}});
        p.go("general");
        p.go("telemetry");
        QTRY_COMPARE(p.text("telemetryToolLeaves-claude"), QString("Tool calls and subagents left out"));
        QVERIFY(!p.shown("telemetryToolLeaves-codex"));
        QTRY_COMPARE(p.text("telemetryToolSays-moonshot"), QString("Sends its own (its config)"));
        QCOMPARE(p.text("telemetryToolLeaves-moonshot"), QString("Tokens and traces left out"));
        QVERIFY(!p.item("telemetryOwn-moonshot"));
    }

    void test_shows_the_answer()
    {
        Page p;
        QVERIFY(p.connected());
        QVERIFY(p.open());
        QVERIFY(!p.shown("telemetryAnswer"));
        const int asked = p.server.countOf("telemetry.status");
        p.press("telemetryTest");
        QTRY_COMPARE(p.text("telemetryAnswer"), QString("The collector said 200 {}"));
        QTRY_VERIFY(p.server.countOf("telemetry.status") > asked);
        p.server.setHandler("telemetry.test", [](const QJsonObject &) {
            return FakeReply::ok(QJsonObject{{"ok", false}, {"answer", "404 <html>not here</html>"}});
        });
        p.press("telemetryTest");
        QTRY_COMPARE(p.text("telemetryAnswer"), QString("The test failed: 404 <html>not here</html>"));
        QCOMPARE(p.item("telemetryAnswer")->property("textFormat").toInt(), int(Qt::PlainText));
    }

    void the_preview_is_shown_as_it_came()
    {
        Page p;
        QVERIFY(p.connected());
        const QString body = "{\"resourceMetrics\":[ {\"name\":\"<b>switchyard.agents</b>\"}  ]}\n";
        p.server.setHandler("telemetry.preview", [body](const QJsonObject &) {
            return FakeReply::ok(QJsonObject{{"path", "/v1/metrics"}, {"body", body}});
        });
        QVERIFY(p.open());
        p.press("telemetryShow");
        QTRY_COMPARE(p.text("telemetryPreviewBody"), body);
        auto *field = p.item("telemetryPreviewBody");
        QCOMPARE(field->property("textFormat").toInt(), int(Qt::PlainText));
        QVERIFY(field->property("readOnly").toBool());
        QVERIFY(field->property("selectByMouse").toBool());
        QCOMPARE(field->property("font").value<QFont>().family(), QString("monospace"));
        p.press("telemetryPreviewCopy");
        QTRY_COMPARE(QGuiApplication::clipboard()->text(), body);
        QCOMPARE(p.server.countOf("telemetry.test"), 0);
    }

    void status_is_not_asked_while_the_page_is_hidden()
    {
        Page p;
        QVERIFY(p.connected());
        QObject *telemetry = p.controller.property("telemetry").value<QObject *>();
        QVERIFY(telemetry);
        QCOMPARE(telemetry->property("interval").toInt(), 10000);
        telemetry->setProperty("interval", 40);
        QTest::qWait(150);
        QCOMPARE(p.server.countOf("telemetry.status"), 0);
        QVERIFY(p.open());
        QTRY_VERIFY(p.server.countOf("telemetry.status") >= 3);
        const auto stays = [&] {
            QTest::qWait(150); // what was out arrives
            const int before = p.server.countOf("telemetry.status");
            QTest::qWait(200);
            QCOMPARE(p.server.countOf("telemetry.status"), before);
        };
        p.go("general");
        stays();
        const int before = p.server.countOf("telemetry.status");
        p.go("telemetry");
        QTRY_VERIFY(p.server.countOf("telemetry.status") > before);
        p.controller.setWindowShown(false);
        stays();
    }

    /// The pictures of the page, in the usual window and the smallest.
    void pictures()
    {
        if (qEnvironmentVariable("SY_SCREENSHOT_DIR").isEmpty()) QSKIP("pictures only");
        const QString scheme = qEnvironmentVariable("SY_COLOR_SCHEME", "light");
        const QString sent = QDateTime::currentDateTimeUtc().addSecs(-20).toString(Qt::ISODate);
        const QString next = QDateTime::currentDateTimeUtc().addSecs(60).toString(Qt::ISODate);
        const QJsonArray tools{
            QJsonObject{{"agent", "claude"}, {"sends_itself", true}, {"why", "settings.json: CLAUDE_CODE_ENABLE_TELEMETRY"}, {"leaves", QJsonArray{"tokens", "cost"}}},
            QJsonObject{{"agent", "codex"}, {"sends_itself", false}, {"why", ""}, {"leaves", QJsonArray{}}}};
        Page p(stored("http://localhost:4318", true));
        QVERIFY(p.connected());
        p.status({{"state", "ok"}, {"last_sent_at", sent}, {"last_answer", "200"}, {"figures", 212}, {"tools", tools}});
        p.previewIs(bodyOf(200));
        QVERIFY(p.open());
        const auto pictures = [&](const QString &name) {
            for (const auto &[size, suffix] : {std::pair{QSize(1360, 860), ""}, std::pair{QSize(960, 640), "-small"}}) {
                p.window->resize(size);
                QTest::qWait(300);
                QQuickItem *body = p.item("telemetryPane")->findChild<QQuickItem *>("settingsBody");
                QVERIFY(body);
                body->setProperty("contentY", 0.0);
                p.shot(QString("kde-%1-%2%3").arg(scheme, name, suffix));
                const double end = body->property("contentHeight").toDouble() - body->height();
                if (end <= 0) continue;
                body->setProperty("contentY", end);
                p.shot(QString("kde-%1-%2%3-end").arg(scheme, name, suffix));
            }
        };
        pictures("ok");
        p.status({{"state", "problem"}, {"problem", "This collector asks for a login, and Switchyard has none to give yet. Use a collector on this computer."},
                  {"last_sent_at", sent}, {"last_answer", "401"}, {"next_try_at", next}, {"figures", 212}, {"tools", tools}});
        p.server.setHandler("settings.save", [](const QJsonObject &) { return FakeReply::error(error_code::InvalidParams, kRefusal); });
        p.go("general");
        p.go("telemetry");
        p.press("telemetryTest");
        p.type("telemetryAddress", "http://collector.example:4318");
        QTRY_VERIFY(p.shown("telemetrySave"));
        p.press("telemetrySave");
        QTRY_VERIFY(p.shown("telemetryAddressProblem"));
        pictures("problem");
        p.press("telemetryShow");
        QTRY_VERIFY(p.shown("telemetryPreviewBody"));
        for (const auto &[size, suffix] : {std::pair{QSize(1360, 860), ""}, std::pair{QSize(960, 640), "-small"}}) {
            p.window->resize(size);
            p.shot(QString("kde-%1-preview%2").arg(scheme, suffix));
        }
        QVERIFY(QMetaObject::invokeMethod(p.window->quickWidget()->rootObject()->findChild<QObject *>("telemetryPreview"), "close"));
        p.server.setHandler("settings.save", [](const QJsonObject &params) {
            const QJsonObject sent = params.value("settings").toObject().value("telemetry").toObject();
            if (sent.value("endpoint").toString().startsWith("http://collector.example")) return FakeReply::error(error_code::InvalidParams, kRefusal);
            return FakeReply::ok(QJsonObject{{"telemetry", sent}});
        });
        p.flip("telemetrySwitch");
        p.press("telemetrySave");
        QTRY_COMPARE(p.text("telemetrySaveState"), QString("Switched off. The address was not saved."));
        QTest::qWait(300);
        pictures("off");
    }
};

int main(int argc, char **argv)
{
    qputenv("QT_QUICK_BACKEND", "software");
    // The colours and icons of a Plasma session, so that the pictures show what the owner sees.
    QTemporaryDir config;
    const bool dark = qEnvironmentVariable("SY_COLOR_SCHEME") == "dark";
    if (QFile colors(QStringLiteral("/usr/share/color-schemes/") + (dark ? "BreezeDark" : "BreezeLight") + ".colors"); colors.open(QIODevice::ReadOnly)) {
        QFile out(config.filePath("kdeglobals"));
        if (out.open(QIODevice::WriteOnly))
            out.write(QByteArray("[General]\nColorScheme=") + (dark ? "BreezeDark" : "BreezeLight") + "\n[Icons]\nTheme=" + (dark ? "breeze-dark" : "breeze") + "\n\n" + colors.readAll());
        qputenv("XDG_CONFIG_HOME", config.path().toUtf8());
    }
    QApplication app(argc, argv);
    QIcon::setThemeSearchPaths({QStringLiteral("/usr/share/icons")});
    QIcon::setThemeName(dark ? "breeze-dark" : "breeze");
    QApplication::setFont(QFont("Noto Sans", 10));
    QQuickStyle::setStyle(QStringLiteral("org.kde.desktop"));
    registerSwitchyardQmlTypes();
    SystemAppearance desktop;
    SwitchyardSchemeApplier colours(&desktop);
    colours.apply(dark ? QStringLiteral("dark") : QStringLiteral("light"));
    g_previous = qInstallMessageHandler(captureQmlWarnings);
    TstTelemetry test;
    return QTest::qExec(&test, argc, argv);
}
#include "tst_telemetry.moc"

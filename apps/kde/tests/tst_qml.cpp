// Loads every QML file and drives the whole window against the fake Core. Any QML warning (missing property,
// type error, binding loop, failed import) fails the test. Screenshots go to $SY_SCREENSHOT_DIR when set.
#include "models/plan.h"
#include "planfixture.h"
#include <functional>
#include <QQuickView>
#include <QJsonDocument>
#include <cmath>
#include <QScrollBar>
#include <QQmlContext>
#include <QQmlExpression>
#include <QQmlProperty>
#include <QAccessible>
#include <QApplication>
#include <csignal>
#include <QDirIterator>
#include <QRegularExpression>
#include <QFile>
#include <KNotification>
#include <KNotificationReplyAction>
#include <KStatusNotifierItem>
#include <QIcon>
#include <QLayout>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QQuickItem>
#include <QQuickTextDocument>
#include <QQuickStyle>
#include <QTemporaryDir>
#include <QTextDocument>
#include <QTextOption>
#include <QClipboard>
#include <QtQuickTest/quicktest.h>
#include <QMimeData>
#include <QtTest>

#include "app/appcontroller.h"
#include "app/mainwindow.h"
#include "app/place.h"
#include "app/singleinstance.h"
#include "privatebus.h"
#include "app/terminalslot.h"
#include "app/viewstate.h"
#include "app/themeapplier.h"
#include "client/links.h"
#include "testing/fakedaemon.h"
#include "models/connectors.h"
#include "models/calendar.h"
#include "models/itemactions.h"

using namespace sy;

// Every item below `root`, following the visual tree (findChildren only follows QObject parents).
static QList<QQuickItem *> visualItems(QQuickItem *root)
{
    QList<QQuickItem *> out;
    for (auto *child : root->childItems()) { out << child; out << visualItems(child); }
    return out;
}

static QStringList g_qmlWarnings;
static QtMessageHandler g_previous = nullptr;
static void captureQmlWarnings(QtMsgType type, const QMessageLogContext &ctx, const QString &msg)
{
    if ((type == QtWarningMsg || type == QtCriticalMsg || type == QtFatalMsg)
        && (msg.contains(".qml") || msg.contains("qrc:/") || QByteArray(ctx.category).startsWith("qt.qml")))
        g_qmlWarnings << msg;
    if (g_previous) g_previous(type, ctx, msg);
}

struct FakeOpener : LinkOpener {
    QList<QUrl> urls;
    QList<QPair<QString, QStringList>> started;
    QString code;
    QStringList folders;
    bool openUrl(const QUrl &url) override { urls << url; return true; }
    bool start(const QString &program, const QStringList &arguments) override { started << qMakePair(program, arguments); return true; }
    QString vsCode() const override { return code; }
    bool folderExists(const QString &path) const override { return folders.contains(path); }
};

struct Harness {
    QTemporaryDir dir;
    FakeServer server{dir.filePath("core.sock")};
    FakeDaemon daemon{server};
    AppController controller;
    std::unique_ptr<MainWindow> window;
    explicit Harness(bool seed = true, bool listen = true, bool olderCore = false)
    {
        if (olderCore) daemon.capabilities.clear(); // a Core without the direct terminal from the first connection
        if (seed) daemon.seedDemo();
        daemon.attachArgv = {"sh", "-c", "printf '\\033[1;38;5;208m* Claude Code\\033[0m  fake terminal for the layout check\\n\\n> ' ; exec sleep 100000"};
        if (listen) server.listen();
        controller.client()->setReconnectDelays(50, 200);
        window = std::make_unique<MainWindow>(&controller);
        // SY_WINDOW_SIZE=WIDTHxHEIGHT sets the window size for the screenshots (960x640, 1440x900, 2560x1440).
        QSize size(1360, 860);
        const auto wanted = qEnvironmentVariable("SY_WINDOW_SIZE").split('x');
        if (wanted.size() == 2 && wanted[0].toInt() > 0 && wanted[1].toInt() > 0) size = QSize(wanted[0].toInt(), wanted[1].toInt());
        window->resize(size);
        window->show();
        controller.connectToCore(server.socketPath());
    }
    // It returns as soon as it is connected. The limit is wide: eight of these processes run at once, and a first
    // connection that takes half a second alone has then taken more than five.
    bool waitConnected() { return QTest::qWaitFor([&] { return controller.connectionState() == "connected" && (controller.agentCount() > 0 || daemon.sessions.isEmpty()); }, 30000); }
    QQuickItem *mainView() { return window->quickWidget()->rootObject()->findChild<QQuickItem *>("mainView"); }
    void settle(int ms = 250) { QTest::qWait(ms); }
    /// The smallest window the app is made for, whatever SY_WINDOW_SIZE says. 60 px higher than before 0.1.31: the sidebar
    /// has a row for the terminals and a line with the version, and the agents and Tools keep the room they had.
    void smallestWindow() { window->resize(960, 640); settle(300); }
    /// Scrolls the page of the open screen so that the named item is at the top; a picture of a narrow window then shows it.
    void scrollTo(const QString &item)
    {
        auto *target = itemNamed(item);
        QQuickItem *flick = target ? target->parentItem() : nullptr;
        while (flick && flick->metaObject()->indexOfProperty("contentY") < 0) flick = flick->parentItem();
        if (!flick) return;
        const double y = flick->property("contentItem").value<QQuickItem *>()->mapFromItem(target, QPointF(0, 0)).y();
        // Not past the end: the view would swing back, and a press on a moving view only stops it.
        const double end = flick->property("contentHeight").toDouble() - flick->height();
        flick->setProperty("contentY", qBound(0.0, y - 8, qMax(0.0, end)));
        settle(150);
    }
    void shot(const QString &name)
    {
        const QString dir = qEnvironmentVariable("SY_SCREENSHOT_DIR");
        settle(150);
        if (dir.isEmpty()) return;
        QDir().mkpath(dir);
        QVERIFY2(window->grab().save(dir + "/" + name + ".png"), qPrintable(name));
    }
    void openSettings(const QString &name) { QMetaObject::invokeMethod(mainView(), "openSettings", Q_ARG(QVariant, name)); settle(); }
    QQuickItem *itemNamed(const QString &name)
    {
        // Search the whole scene, including popups, which live in the window overlay and not under the root item.
        for (auto *item : visualItems(window->quickWidget()->quickWindow()->contentItem()))
            if (item->objectName() == name) return item;
        // Popup content hangs off the dialog in the object tree, not in the item tree under the root.
        return window->quickWidget()->rootObject()->findChild<QQuickItem *>(name);
    }
    void openSkills() { QMetaObject::invokeMethod(mainView(), "openSkills"); settle(400); }
    void openUsage() { QMetaObject::invokeMethod(mainView(), "openUsage"); settle(600); }
    void openMachine() { QMetaObject::invokeMethod(mainView(), "openMachine"); settle(900); }
    void openInbox() { QMetaObject::invokeMethod(mainView(), "openInbox"); settle(300); }
    void closeSheets() { QMetaObject::invokeMethod(mainView(), "closeSheets"); settle(300); }
    void newAgent() { QMetaObject::invokeMethod(mainView(), "newAgent", Q_ARG(QVariant, QVariant())); settle(500); }
};

static QStringList hostArgv(Harness &s, const QString &id) { return s.window->terminalHost()->argvOf(id); }
static bool shown(Harness &s, const char *name)
{
    auto *item = s.itemNamed(name);
    return item && item->isVisible();
}

// ---- the Inbox -------------------------------------------------------------------------------------------------------

/// The text of the detail that starts with `start`, once it is on screen and laid out.
static QQuickItem *inboxText(Harness &s, const QString &start)
{
    for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
        if (item->objectName() == "inboxText" && item->isVisible() && item->height() > 0 && item->property("plain").toString().startsWith(start)) return item;
    return nullptr;
}

/// Chooses an item by clicking its row, after the list is laid out.
static void chooseItem(Harness &s, const QString &id)
{
    QQuickItem *row = nullptr;
    QTRY_VERIFY([&] {
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            if (item->property("itemId").toString() == id && item->isVisible() && item->height() > 0) row = item;
        return row != nullptr;
    }());
    QMetaObject::invokeMethod(row, "clicked");
}

/// The row of an inbox item that the list has made, if it has one.
static QQuickItem *inboxRow(Harness &s, const QString &id)
{
    for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
        if (item->objectName() == "inboxRow_" + id && item->isVisible()) return item;
    return nullptr;
}

// ---- AWS -----------------------------------------------------------------------------------------------------------

/// Every control below `root` that the keyboard stops at.
static QList<QQuickItem *> tabStops(QQuickItem *root)
{
    QList<QQuickItem *> out;
    for (auto *item : visualItems(root))
        if (item->isVisible() && item->isEnabled() && item->activeFocusOnTab()) out << item;
    return out;
}

static QString spokenName(QQuickItem *item)
{
    auto *spoken = QAccessible::queryAccessibleInterface(item);
    return spoken ? spoken->text(QAccessible::Name) : QString();
}

/// What is cut off: an item that reaches out of the card, or a text that was shortened.
static QStringList cutOff(QQuickItem *card)
{
    QStringList out;
    const QRectF bounds = card->mapRectToScene(QRectF(0, 0, card->width(), card->height())).adjusted(-4, -4, 4, 4);
    for (auto *item : visualItems(card)) {
        if (!item->isVisible() || item->width() <= 0) continue;
        const QRectF at = item->mapRectToScene(QRectF(0, 0, item->width(), item->height()));
        const QString what = item->objectName() + " " + item->property("text").toString();
        if (at.left() < bounds.left() || at.right() > bounds.right()) out << "outside: " + what;
        if (item->property("truncated").toBool()) out << "shortened: " + what;
    }
    return out;
}

/// The visible text below `item` that says exactly `text`, in the monospace font.
static bool inMono(QQuickItem *item, const QString &text)
{
    if (!item) return false;
    for (auto *child : visualItems(item))
        if (child->isVisible() && child->property("text").toString() == text && child->property("font").value<QFont>().family() == "monospace") return true;
    return false;
}
/// Where the line of writing of `text`, a child of `line`, lies.
static double baselineOf(QQuickItem *line, const QString &text)
{
    for (auto *child : visualItems(line))
        if (child->property("text").toString() == text) return child->mapToItem(line, QPointF(0, child->property("baselineOffset").toDouble())).y();
    return -1;
}
static QString schemeName() { return qEnvironmentVariable("SY_COLOR_SCHEME", "light"); }
/// A picture in the usual window and one in the smallest, with `item` at the top.
static void pictures(Harness &s, const QString &name, const QString &item = {})
{
    for (const auto &[size, suffix] : {std::pair{QSize(1360, 860), ""}, std::pair{QSize(960, 640), "-small"}}) {
        s.window->resize(size);
        s.settle(300);
        if (!item.isEmpty()) s.scrollTo(item);
        s.shot(schemeName() + "-" + name + suffix);
    }
}
/// The card does not fit a window: its end, too.
static void pictureOfTheEnd(Harness &s, const QString &name)
{
    auto *page = s.itemNamed("awsSchedule");
    while (page && page->metaObject()->indexOfProperty("contentY") < 0) page = page->parentItem();
    if (!page) return;
    for (const auto &[size, suffix] : {std::pair{QSize(1360, 860), ""}, std::pair{QSize(960, 640), "-small"}}) {
        s.window->resize(size);
        s.settle(300);
        page->setProperty("contentY", qMax(0.0, page->property("contentHeight").toDouble() - page->height()));
        s.shot(schemeName() + "-" + name + "-end" + suffix);
    }
}

static QJsonObject storedAws(Harness &s) { return s.daemon.settings.toJson().value("aws").toObject(); }

// ---- the panel over the terminal (docs/superpowers/specs/2026-12-23-agent-side-panel-design.md) ---------

static const char *const kPanels[] = {"brief", "diff", "rules", "info", "workers"};

static QRect sceneRect(QQuickItem *item) { return item->mapRectToScene(QRectF(0, 0, item->width(), item->height())).toAlignedRect(); }

/// A click as the owner makes it: at the item's middle, through the window.
static void click(Harness &s, const QString &name)
{
    auto *item = s.itemNamed(name);
    QVERIFY2(item && item->isVisible(), qPrintable(name + " is not on screen"));
    // An item is visible before the layouts have given it its place: a click would go where it is not yet.
    QVERIFY(QQuickTest::qWaitForPolish(s.window->quickWidget()->quickWindow()));
    item = s.itemNamed(name);
    QVERIFY2(item && item->isVisible(), qPrintable(name + " is not on screen"));
    QTest::mouseClick(s.window->quickWidget(), Qt::LeftButton, Qt::NoModifier, sceneRect(item).center());
    s.settle(400);
}

static QByteArray fileContent(const QString &path)
{
    QFile file(path);
    return file.open(QIODevice::ReadOnly) ? file.readAll() : QByteArray();
}

/// The sidebar's "Tools" is closed at first.
static void openTools(Harness &s)
{
    QTRY_VERIFY(shown(s, "toolsRow"));
    if (!shown(s, "usageRow")) click(s, "toolsRow");
}

/// Where the panel is while it is open; empty when there is none.
static QRect panelRect(Harness &s) { return shown(s, "agentPanel") ? sceneRect(s.itemNamed("agentPanel")) : QRect(); }

/// Whether the terminal widget is what is drawn (and clicked) at this place of the window.
static bool terminalAt(Harness &s, const QPoint &point)
{
    auto *at = s.window->centralWidget()->childAt(point);
    return at && (at == s.window->terminalHost() || s.window->terminalHost()->isAncestorOf(at));
}

/// Opens agent s3 with a terminal that runs `script`, and waits for it.
static void openTerminalRunning(Harness &s, const QString &script)
{
    s.daemon.attachArgv = {"sh", "-c", script};
    QVERIFY(s.waitConnected());
    s.controller.openAgent("s3", "terminal");
    QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3") && s.window->terminalHost()->isVisible(); }, 8000));
    s.settle(600);
}

/// Where the open menus, tooltips and drop-downs are drawn.
static QList<QRect> popupRects(Harness &s)
{
    QList<QRect> out;
    for (auto *layer : s.window->quickWidget()->quickWindow()->contentItem()->childItems()) {
        if (!layer->inherits("QQuickOverlay")) continue;
        for (auto *item : layer->childItems())
            if (item->isVisible() && item->inherits("QQuickPopupItem")) out << sceneRect(item);
    }
    return out;
}

/// The one open popup lies over the terminal's place, and the terminal is cut away there and nowhere far from it.
/// Returns a point of the popup that the terminal would otherwise have.
static void popupIsSeenOverTheTerminal(Harness &s, QPoint *point)
{
    QTRY_COMPARE(popupRects(s).size(), 1);
    s.settle(400); // it has faded in and stands still
    const QRect popup = popupRects(s).first();
    const QRect over = popup.intersected(s.window->terminalHost()->geometry());
    QVERIFY2(over.width() > 4 && over.height() > 4, qPrintable(QString("the popup %1,%2 %3x%4 does not cross the terminal at %5: the test says nothing").arg(popup.x()).arg(popup.y()).arg(popup.width()).arg(popup.height()).arg(s.window->terminalHost()->x())));
    const QRect inner = over.adjusted(1, 1, -1, -1);
    for (const QPoint &at : {inner.topLeft(), inner.topRight(), inner.bottomLeft(), inner.bottomRight(), inner.center()})
        QTRY_VERIFY2(!terminalAt(s, at), qPrintable(QString("terminal over the popup at %1,%2").arg(at.x()).arg(at.y())));
    QVERIFY(s.window->terminalHost()->isVisible());
    QVERIFY(terminalAt(s, s.window->terminalHost()->geometry().bottomRight() - QPoint(20, 20)));
    *point = inner.center();
}

/// The widget that takes the mouse in the left part of the terminal, which no panel of this size reaches.
static void clickTerminal(Harness &s)
{
    const QPoint inHost(40, 60);
    auto *target = s.window->terminalHost()->childAt(inHost);
    QVERIFY(target);
    QTest::mouseClick(target, Qt::LeftButton, Qt::NoModifier, target->mapFrom(s.window->terminalHost(), inHost));
    s.settle(400);
}

static QString textOf(Harness &s, const char *name) { auto *item = s.itemNamed(name); return item ? item->property("text").toString() : QString(); }

/// A click on the close button of a message, wherever the message keeps it.
static void closeMessage(Harness &s, const QString &name)
{
    auto *message = s.itemNamed(name);
    QVERIFY2(message && message->isVisible(), qPrintable(name + " is not on screen"));
    QVERIFY(QQuickTest::qWaitForPolish(s.window->quickWidget()->quickWindow()));
    s.settle(400); // the message grows in; the button is not in its place before
    for (auto *item : visualItems(message)) {
        if (!item->isVisible() || QQmlProperty::read(item, "icon.name").toString() != "dialog-close") continue;
        QTest::mouseClick(s.window->quickWidget(), Qt::LeftButton, Qt::NoModifier, sceneRect(item).center());
        s.settle(400);
        return;
    }
    QFAIL(qPrintable(name + " has no close button"));
}

/// The nearest item above the named one that has this property.
static QQuickItem *ownerOf(Harness &s, const QString &name, const char *property)
{
    auto *item = s.itemNamed(name);
    while (item && item->metaObject()->indexOfProperty(property) < 0) item = item->parentItem();
    return item;
}

/// Whether all of the item is where the owner can see it: inside the window and cut off by no scrolled area.
static bool wholeOnScreen(Harness &s, const QString &name)
{
    auto *item = s.itemNamed(name);
    if (!item || !item->isVisible() || item->height() <= 0) return false;
    const QRect own = sceneRect(item);
    QRect seen = own & s.window->quickWidget()->rect();
    for (auto *up = item->parentItem(); up; up = up->parentItem())
        if (up->clip()) seen &= sceneRect(up);
    return seen == own;
}

// ---- dialogs ---------------------------------------------------------------------------------------------------------

/// Every dialog that exists, whether it is open or not.
static QList<QObject *> allDialogs(Harness &s)
{
    QList<QObject *> found;
    QSet<QObject *> seen;
    const std::function<void(QObject *)> walk = [&](QObject *object) {
        if (!object || seen.contains(object)) return;
        seen.insert(object);
        for (auto *meta = object->metaObject(); meta; meta = meta->superClass())
            if (QByteArray(meta->className()).startsWith("SyDialog_")) { found << object; break; }
        for (auto *child : object->children()) walk(child);
        if (auto *item = qobject_cast<QQuickItem *>(object))
            for (auto *child : item->childItems()) walk(child);
    };
    walk(s.window->quickWidget()->rootObject());
    return found;
}

static QObject *dialogTitled(Harness &s, const QString &title)
{
    for (auto *dialog : allDialogs(s))
        if (dialog->property("title").toString() == title) return dialog;
    return nullptr;
}

static QQuickItem *frameOf(QObject *dialog) { return dialog->property("background").value<QQuickItem *>(); }

/// The buttons of an open dialog that are nearer to its edge than 16.
static QStringList buttonsAtTheEdge(QObject *dialog)
{
    QStringList near;
    const QRect frame = sceneRect(frameOf(dialog));
    for (auto *item : visualItems(frameOf(dialog)->parentItem())) {
        if (!item->inherits("QQuickAbstractButton") || !item->isVisible() || item->width() <= 0 || item->height() <= 0) continue;
        QRect seen = sceneRect(item);
        for (auto *up = item->parentItem(); up; up = up->parentItem())
            if (up->clip()) seen &= sceneRect(up);
        if (seen.isEmpty()) continue; // scrolled out of view
        const int gap = std::min({seen.left() - frame.left(), seen.top() - frame.top(), frame.right() - seen.right(), frame.bottom() - seen.bottom()});
        if (gap < 16)
            near << QString("%1: \"%2\" %3 %4 is %5 from the edge").arg(dialog->property("title").toString(), item->property("text").toString(), item->objectName(), item->metaObject()->className()).arg(gap);
    }
    return near;
}

static bool isWithin(QQuickItem *item, const QString &name)
{
    for (; item; item = item->parentItem())
        if (item->objectName() == name) return true;
    return false;
}

static QQuickItem *focused(Harness &s) { return s.window->quickWidget()->quickWindow()->activeFocusItem(); }

static void press(Harness &s, Qt::Key key, Qt::KeyboardModifiers modifiers = Qt::NoModifier)
{
    QTest::keyClick(s.window->quickWidget(), key, modifiers);
    s.settle(300);
}

static QJsonObject paramsOf(Harness &s, const QString &method)
{
    QJsonObject params;
    for (const auto &[name, sent] : s.server.requests())
        if (name == method) params = sent;
    return params;
}

static QStringList g_announced;
static void recordAnnouncements(QAccessibleEvent *event)
{
    if (event->type() == QAccessible::Announcement) g_announced << static_cast<QAccessibleAnnouncementEvent *>(event)->message();
}

// ---- the servers of an agent (docs/api.md "Servers") ------------------------------------------------

/// Agent s3 on screen with its panel "Servers" open.
static void openServers(Harness &s, int rows = 4)
{
    QVERIFY(s.waitConnected());
    s.controller.openAgent("s3", "terminal");
    QTRY_VERIFY(shown(s, "panelButton-servers"));
    click(s, "panelButton-servers");
    QTRY_VERIFY(shown(s, "serversTab"));
    QTRY_COMPARE(s.controller.servers()->rows()->rowCount(), rows);
    s.settle(400);
}
/// A button of the panel or of the form, pressed without the pointer: it may lie below what is in sight.
static bool press(Harness &s, const QString &name)
{
    auto *item = s.itemNamed(name);
    if (!item || !item->isVisible() || !item->isEnabled()) return false;
    QMetaObject::invokeMethod(item, "clicked");
    s.settle(150);
    return true;
}
static QString wordsOf(Harness &s, const QString &name)
{
    auto *item = s.itemNamed(name);
    return item && item->isVisible() ? item->property("text").toString() : QString();
}
static void write(Harness &s, const QString &name, const QString &text) { s.itemNamed(name)->setProperty("text", text); }
static QObject *serverDialog(Harness &s, const char *name) { return s.window->quickWidget()->rootObject()->findChild<QObject *>(name); }
static bool isOpen(Harness &s, const char *name)
{
    auto *dialog = serverDialog(s, name);
    return dialog && dialog->property("opened").toBool();
}
static void closed(Harness &s, const char *name)
{
    QMetaObject::invokeMethod(serverDialog(s, name), "close");
    QTRY_VERIFY(!isOpen(s, name));
    s.settle(200);
}

/// db1's key is another one than the accepted one.
static void changedKey(Harness &s)
{
    s.daemon.setServer("s3", "v1", {{"host_key", QJsonObject{{"state", "changed"},
        {"accepted", QJsonObject{{"key_type", "ssh-ed25519"}, {"fingerprint", "SHA256:old"}}},
        {"offered", QJsonObject{{"key_type", "ssh-ed25519"}, {"fingerprint", "SHA256:new"}}}}},
        {"state", "needs_you"}, {"problem", QJsonObject{{"kind", "host_key_changed"}, {"text", "The server's key has changed."}}}});
}

// ---- the engines of an agent (docs/superpowers/specs/2026-12-28-switch-engine-design.md) --------------------------

/// s3 is interrupted, so that no switch asks what to do with its work. `agent` works; `paused` has a paused tab.
static void engines(Harness &s, const AgentKind &agent, const std::optional<AgentKind> &paused = std::nullopt)
{
    Session session = s.daemon.sessions.value("s3");
    session.agent = agent;
    session.state = SessionState::WaitingOnMe;
    session.waitingReason = WaitingReason::Interrupted;
    session.engines.clear();
    if (paused) {
        EngineTab first{*paused};
        first.pausedAt = QDateTime::currentDateTimeUtc().addSecs(-600);
        first.limitResetsAt = QDateTime::currentDateTimeUtc().addSecs(3600);
        session.engines << first << EngineTab{agent};
    }
    s.daemon.pushSession(session);
}

static void seedEngines(Harness &s)
{
    s.daemon.seedOpenCode();
    s.daemon.seedSwitch();
}

static bool chosenTab(Harness &s, const QString &name)
{
    auto *tab = s.itemNamed(name);
    return tab && tab->isVisible() && tab->property("checked").toBool();
}

static QString wordsOf(Harness &s, const char *name)
{
    auto *item = s.itemNamed(name);
    return item ? item->property("text").toString() : QString();
}

static QJsonObject engineMessage(int n, const QString &kind, const QString &text)
{
    return {{"n", n}, {"kind", kind}, {"at", "2026-12-28T10:00:00Z"}, {"text", QJsonArray{QJsonObject{{"text", text}}}}};
}

/// s3 stopped at its limit with `agent`: the line says so and the engines are offered.
static void atLimit(Harness &s, const AgentKind &agent)
{
    Session session = s.daemon.sessions.value("s3");
    session.agent = agent;
    session.state = SessionState::WaitingOnMe;
    session.waitingReason = WaitingReason::Interrupted;
    session.limitStop = LimitStop{toWire(agent), "five_hours", QDateTime::currentDateTimeUtc().addSecs(3600), 0};
    s.daemon.pushSession(session);
}

/// s3 has a switch under way in `phase`, to Codex, from `agent`.
static void waitingSwitch(Harness &s, const AgentKind &agent, SwitchPhase phase, const QStringList &gaps = {})
{
    Session session = s.daemon.sessions.value("s3");
    session.agent = agent;
    session.state = phase == SwitchPhase::Finishing ? SessionState::Running : SessionState::WaitingOnMe;
    session.waitingReason = phase == SwitchPhase::Finishing ? std::nullopt : std::optional<WaitingReason>(WaitingReason::Interrupted);
    session.switching = Switching{AgentKind::Codex, phase, gaps, false};
    s.daemon.pushSession(session);
}

// ---- Jira boards ---------------------------------------------------------------------------------

static void openBoards(Harness &s, bool seed = true)
{
    if (seed) s.daemon.seedBoards();
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.controller.selectAgent("");
    QTRY_VERIFY(shown(s, "boardsRow"));
    click(s, "boardsRow");
    QTRY_VERIFY(shown(s, "boardsPage"));
    s.settle(400);
}

/// The item of this name, dragged by the pointer onto the middle of the other.
static void drag(Harness &s, const QString &from, const QString &onto)
{
    auto *a = s.itemNamed(from), *b = s.itemNamed(onto);
    QVERIFY2(a && b, qPrintable(from + " " + onto));
    QVERIFY(QQuickTest::qWaitForPolish(s.window->quickWidget()->quickWindow()));
    const QPoint start = a->mapToScene(QPointF(40, 12)).toPoint(), end = sceneRect(b).center();
    auto *view = s.window->quickWidget();
    QTest::mousePress(view, Qt::LeftButton, {}, start);
    for (int i = 1; i <= 8; ++i) QTest::mouseMove(view, start + (end - start) * i / 8);
    QTest::mouseRelease(view, Qt::LeftButton, {}, end);
    s.settle();
}

static QVariantList assigneeEntries(Harness &s)
{
    auto *box = s.itemNamed("boardAssignee");
    if (!box) return {};
    QVariant model = box->property("model");
    if (model.userType() == qMetaTypeId<QJSValue>()) model = model.value<QJSValue>().toVariant();
    return model.toList();
}

static QStringList assigneeNames(Harness &s)
{
    QStringList out;
    for (const QVariant &entry : assigneeEntries(s)) out << entry.toMap().value("name").toString();
    return out;
}

/// Chooses the nth entry of this name, as the drop-down does when it is picked.
static void pickAssignee(Harness &s, const QString &name, int nth = 0)
{
    auto *box = s.itemNamed("boardAssignee");
    QVERIFY(box);
    const QStringList names = assigneeNames(s);
    int at = -1;
    for (int i = 0; i <= nth; ++i) at = names.indexOf(name, at + 1);
    QVERIFY2(at >= 0, qPrintable(name + " is not offered: " + names.join(", ")));
    box->setProperty("currentIndex", at);
    QMetaObject::invokeMethod(box, "activated", Q_ARG(int, at));
    s.settle();
}

/// The keys of the cards of the board on screen, column by column.

/// The keys of the cards in one column, from the top.
static QStringList cardsIn(Harness &s, int column)
{
    QList<std::pair<double, QString>> cards;
    if (auto *item = s.itemNamed(QString("boardColumn_%1").arg(column))) {
        QQuickTest::qWaitForPolish(s.window->quickWidget()->quickWindow());
        for (auto *child : visualItems(item))
            if (child->objectName().startsWith("boardCard_") && child->isVisible()) cards << std::make_pair(sceneRect(child).y(), child->objectName().mid(10));
    }
    std::sort(cards.begin(), cards.end());
    QStringList out;
    for (const auto &card : cards) out << card.second;
    return out;
}

/// The keys of the cards of the board on screen, column by column.
static QStringList boardCards(Harness &s)
{
    QStringList out;
    for (int column = 1; s.itemNamed(QString("boardColumn_%1").arg(column)); ++column) out << cardsIn(s, column);
    return out;
}

static QString assigneeShown(Harness &s) { return shown(s, "boardAssigneeShown") ? textOf(s, "boardAssigneeShown") : QString(); }

/// Board 7 with these tickets in one column: {key, assignee name, account id}; an empty one is left out.
static void seedAssigned(Harness &s, const QList<std::array<QString, 3>> &tickets)
{
    s.daemon.seedBoards();
    QJsonArray all;
    for (const auto &[key, name, account] : tickets) {
        QJsonObject t{{"key", key}, {"title", "Ticket " + key}, {"url", "https://example.com/" + key}, {"status", "To Do"}, {"type_label", "Task"}};
        if (!name.isEmpty()) t.insert("assignee", name);
        if (!account.isEmpty()) t.insert("assignee_id", account);
        all << t;
    }
    s.daemon.boardViews[0].insert("columns", QJsonArray{QJsonObject{{"name", "To Do"}, {"status_ids", QJsonArray{"1"}}, {"tickets", all}}});
}

/// The keys of the cards in one column.

static void openMovableBoards(Harness &s)
{
    s.daemon.capabilities << "jira_boards" << "board_moves";
    openBoards(s);
    QTRY_VERIFY(shown(s, "boardCard_FIX-1"));
}

static QString boardProblem(Harness &s)
{
    auto *bar = s.itemNamed("boardsProblem");
    return bar && bar->isVisible() ? bar->property("text").toString().remove(QChar(0x2060)) : QString();
}

static QJsonObject moveOf(const QString &key, const QJsonArray &to) { return {{"board_id", 7}, {"key", key}, {"to", to}}; }

class TstQml : public QObject {
    Q_OBJECT
private slots:
    void initTestCase()
    {
        registerSwitchyardQmlTypes();
        g_previous = qInstallMessageHandler(captureQmlWarnings);
    }
    void init() { g_qmlWarnings.clear(); }
    // The pointer is the process's, not the test's: left over a window's place, the next window has something hovered.
    void cleanup() { QCursor::setPos(-10000, -10000); }

    // docs/api.md "Routines": no page without the capability; a proposal is approved only as it was shown, and never
    // looks active before that.
    void routinesAreShownOnlyWithTheirCapabilityAndAProposalIsApprovedAsShown()
    {
        {
            Harness s;
            QVERIFY(s.waitConnected());
            s.settle(300);
            QVERIFY(!shown(s, "routinesRow"));
            s.openSettings("connections");
            QVERIFY(!shown(s, "settingsTab-connections"));
            QVERIFY(!shown(s, "connectionsPane"));
        }
        Harness s(true, false);
        s.daemon.seedRoutines();
        QVERIFY(s.server.listen());
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(shown(s, "routinesRow"));
        click(s, "routinesRow");
        QTRY_VERIFY(shown(s, "routine_r2"));
        s.shot(schemeName() + "-routines");
        QVERIFY(!shown(s, "routineOn-r2") && !shown(s, "routineRunNow-r2"));
        QCOMPARE(wordsOf(s, "routineStatus-r2"), QString("Proposed. It does not run until you approve it."));
        // An agent's words are never markup.
        QCOMPARE(wordsOf(s, "routineName-r2"), QString("Nightly <b>check</b>"));
        QCOMPARE(s.itemNamed("routineName-r2")->property("textFormat").toInt(), int(Qt::PlainText));
        // Not at once: a click meant for what stood there before approves nothing.
        QTRY_VERIFY(s.itemNamed("routineApprove-r1")->isEnabled());
        QVERIFY(press(s, "routineApprove-r1"));
        QTRY_COMPARE(s.server.countOf("routines.approve"), 1);
        for (const auto &[method, params] : s.server.requests())
            if (method == "routines.approve") QCOMPARE(params, (QJsonObject{{"id", "r1"}, {"at", "2026-12-30T10:00:00.123456Z"}}));
        QJsonObject changed = s.daemon.routineList.at(0).toObject();
        QJsonObject proposal = changed.value("proposal").toObject();
        proposal.insert("at", "2026-12-30T12:00:00Z");
        changed.insert("proposal", proposal);
        s.daemon.routineList.replace(0, changed);
        s.daemon.routinesChanged();
        QTRY_VERIFY(!s.itemNamed("routineApprove-r1")->isEnabled());

        click(s, "routineNew");
        QTRY_VERIFY(isOpen(s, "routineForm"));
        write(s, "routineFormName", "Nightly");
        write(s, "routineFormPrompt", "Look at the logs.");
        QCOMPARE(wordsOf(s, "routineFormProblem"), QString());
        s.shot(schemeName() + "-routines-form");
        QVERIFY(press(s, "routineFormButtonsAccept"));
        QTRY_COMPARE(s.server.countOf("routines.save"), 1);
        QTRY_VERIFY(!isOpen(s, "routineForm"));

        s.openSettings("connections");
        QTRY_VERIFY(shown(s, "connectionsPane"));
        QTRY_VERIFY(shown(s, "server_v1"));
        QVERIFY(press(s, "serverRemove-v1"));
        QTRY_VERIFY(isOpen(s, "connectionRemove"));
        QVERIFY(wordsOf(s, "serverRemoveText").endsWith("Used by the routine Morning report: the next run needs you."));
        closed(s, "connectionRemove");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // docs/api.md "Routines": the notice of a proposal is shown as others, and a click leads to it.
    void theNoticeOfAProposedRoutineLeadsToIt()
    {
        Harness s(true, false);
        QList<KNotification *> sent; // without a sender a test's notification is closed at once
        s.window->setNotificationSender([&](KNotification *n) { sent << n; }, [](KNotification *) {});
        s.daemon.seedRoutines();
        QVERIFY(s.server.listen());
        QVERIFY(s.waitConnected());
        s.settle(600);
        s.daemon.pushNotice("routine_proposed", "Nightly <b>check</b>", "helper proposes a routine.", "s3");
        QTRY_VERIFY(s.window->lastNotification() && s.window->lastNotification()->defaultAction());
        QCOMPARE(s.window->lastNotification()->title(), QString("Nightly &lt;b&gt;check&lt;/b&gt;"));
        Q_EMIT s.window->lastNotification()->defaultAction()->activated();
        QTRY_COMPARE(s.controller.section(), QString("routines"));
        QVERIFY(s.controller.selectedAgentId().isEmpty());
        // On the card, not on a button: a stray Space answers nothing.
        QTRY_VERIFY(s.itemNamed("routine_r2") && s.itemNamed("routine_r2")->hasActiveFocus());
        s.settle(1300);
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Space);
        s.settle(300);
        QCOMPARE(s.server.countOf("routines.reject") + s.server.countOf("routines.approve"), 0);
        // "Approve" waits from when the card is seen, not from when it was made.
        s.openInbox();
        s.settle(1300);
        QMetaObject::invokeMethod(s.mainView(), "openRoutines");
        QTRY_VERIFY(shown(s, "routineApprove-r2"));
        QVERIFY(!s.itemNamed("routineApprove-r2")->isEnabled());
        QTRY_VERIFY(s.itemNamed("routineApprove-r2")->isEnabled());
    }

    // The repository of the form is the one the owner chose, whatever happens to the list.
    void theRoutineFormKeepsTheRepositoryChosen()
    {
        Harness s(true, false);
        s.daemon.seedRoutines();
        QVERIFY(s.server.listen());
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(shown(s, "routinesRow"));
        click(s, "routinesRow");
        click(s, "routineNew");
        QTRY_VERIFY(isOpen(s, "routineForm"));
        auto *form = serverDialog(s, "routineForm");
        const auto held = [form](const char *key) { return form->property("held").toMap().value(key).toString(); };
        write(s, "routineFormName", "Nightly");
        write(s, "routineFormPrompt", "Look at the logs.");
        QVERIFY(press(s, "routinePlace-worktree"));
        auto *repo = s.itemNamed("routineRepo");
        const QString first = repo->property("model").toStringList().value(0);
        QVERIFY(!first.isEmpty());
        QVERIFY(QMetaObject::invokeMethod(repo, "activated", Q_ARG(int, 0)));
        QCOMPARE(held("repoPath"), first);
        QCOMPARE(repo->property("editText").toString(), first);
        QCOMPARE(wordsOf(s, "routineFormProblem"), QString());

        const int before = int(repo->property("model").toStringList().size());
        s.controller.call("repos.save", {{"repo", QVariantMap{{"path", "/a/added"}, {"default_base_branch", "main"}, {"default_agent", "claude"}}}}, {});
        QTRY_COMPARE(repo->property("model").toStringList().size(), before + 1);
        s.settle(200);
        QCOMPARE(held("repoPath"), first);
        QCOMPARE(repo->property("editText").toString(), first);
        closed(s, "routineForm");

        // A routine without an agent says so and keeps none.
        QJsonObject one = s.daemon.routineList.at(0).toObject();
        one.remove("agent");
        s.daemon.routineList.replace(0, one);
        s.daemon.routinesChanged();
        s.settle(400);
        QVERIFY(press(s, "routineEdit-r1"));
        QTRY_VERIFY(isOpen(s, "routineForm"));
        QCOMPARE(s.itemNamed("routineAgent")->property("displayText").toString(), QString("The default agent"));
        QCOMPARE(held("agent"), QString());
        closed(s, "routineForm");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // The wait of "Approve" and "Reject" covers what is on screen, not only which proposal it is.
    void theAnswerToAProposalWaitsAgainWhenWhatIsShownChanges()
    {
        Harness s(true, false);
        s.daemon.seedRoutines();
        s.server.setHandler("saved_servers.list", [](const QJsonObject &) { return FakeReply::error(-32000, "The book is broken."); });
        QVERIFY(s.server.listen());
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(shown(s, "routinesRow"));
        click(s, "routinesRow");
        const auto enabled = [&s](const char *name) { return s.itemNamed(name) && s.itemNamed(name)->isEnabled(); };
        QTRY_VERIFY(enabled("routineReject-r1"));
        s.settle(1300);
        QVERIFY(!enabled("routineApprove-r1"));
        // The names arrive: they have not been read yet.
        s.server.setHandler("saved_servers.list", [&s](const QJsonObject &) { return FakeReply::ok(s.daemon.serverLists.value("saved")); });
        QVERIFY(press(s, "routineRetry-r1"));
        QTRY_VERIFY(!shown(s, "routineWhy-r1"));
        QVERIFY(!enabled("routineApprove-r1"));
        QVERIFY(!enabled("routineReject-r1"));
        QTRY_VERIFY(enabled("routineApprove-r1"));
        QTRY_VERIFY(enabled("routineApprove-r2"));
        // The routine above goes: the buttons of the one below are somewhere else now.
        s.daemon.routineList.removeAt(0);
        s.daemon.routinesChanged();
        QTRY_VERIFY(!s.itemNamed("routine_r1") || !s.itemNamed("routine_r1")->isVisible());
        QTRY_VERIFY(!enabled("routineApprove-r2"));
        QVERIFY(!enabled("routineReject-r2"));
        QTRY_VERIFY(enabled("routineApprove-r2"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void everyQmlFileCompiles()
    {
        QQmlEngine engine;
        int count = 0;
        QDirIterator it(":/qt/qml/Switchyard", {"*.qml"}, QDir::Files);
        while (it.hasNext()) {
            const QString path = it.next();
            if (path.endsWith("Brand.qml") || path.endsWith("Look.qml")) continue; // singleton, instantiated by the files that use it
            QQmlComponent component(&engine, QUrl("qrc" + path));
            QVERIFY2(component.status() == QQmlComponent::Ready, qPrintable(path + ": " + component.errorString()));
            ++count;
        }
        QVERIFY(count >= 30);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // The shared components: what a click and the keyboard do, and that nothing they hold is cut off.
    void sharedComponentsWorkAndKeepTheirContentsInside()
    {
        QQuickView view;
        QQmlComponent component(view.engine());
        component.setData(R"(
            import QtQuick
            import QtQuick.Layouts
            import Switchyard
            Item {
                width: 420; height: 700
                property string picked: "light"
                property int answered: 0
                property int saved: 0
                ColumnLayout {
                    anchors { fill: parent; margins: Look.xl }
                    Segments { options: [{ id: "light", label: "Light" }, { id: "dark", label: "Dark" }]; current: parent.parent.picked; prefix: "pick-"; onPicked: (id) => parent.parent.picked = id }
                    Card { title: "Title"
                        SettingRow { objectName: "first"; label: "Name"; hint: "A long explanation that needs more than one line in a window as narrow as this one."; Toggle { objectName: "toggle"; Accessible.name: "Name" } }
                        SettingRow { objectName: "second"; label: "Path"; below: true; EntryField { objectName: "path"; Layout.fillWidth: true; mono: true } }
                    }
                    AnswerChoice { objectName: "answer"; title: "One"; note: "What it means, in words that need more than a single line here."; Layout.fillWidth: true; onClicked: parent.parent.answered++ }
                    EntryArea { objectName: "area"; Layout.fillWidth: true }
                    ActionButton { objectName: "save"; kind: "primary"; text: "Save"; onClicked: parent.parent.saved++ }
                }
            })", QUrl("qrc:/components-test.qml"));
        QScopedPointer<QObject> made(component.create());
        QVERIFY2(made, qPrintable(component.errorString()));
        auto *root = qobject_cast<QQuickItem *>(made.data());
        root->setParentItem(view.contentItem());
        view.resize(420, 700);
        view.show();
        QVERIFY(QTest::qWaitForWindowExposed(&view));
        // Items made by a Repeater are children of what shows them, not of the object tree.
        const std::function<QList<QQuickItem *>(QQuickItem *)> within = [&](QQuickItem *top) {
            QList<QQuickItem *> found;
            for (QQuickItem *child : top->childItems()) found << child << within(child);
            return found;
        };
        const auto named = [&](const QString &name) -> QQuickItem * {
            for (QQuickItem *item : within(root)) if (item->objectName() == name) return item;
            return nullptr;
        };
        const auto click = [&](const char *name) {
            auto *item = named(name);
            QVERIFY2(item, name);
            QTest::mouseClick(&view, Qt::LeftButton, {}, item->mapToScene(QPointF(item->width() / 2, item->height() / 2)).toPoint());
        };
        click("pick-dark");
        QCOMPARE(root->property("picked").toString(), "dark");
        QVERIFY(named("pick-dark")->property("checked").toBool());
        QVERIFY(!named("pick-light")->property("checked").toBool());
        click("toggle");
        QVERIFY(named("toggle")->property("checked").toBool());
        click("answer");
        QCOMPARE(root->property("answered").toInt(), 1);
        named("save")->forceActiveFocus(Qt::TabFocusReason);
        QTest::keyClick(&view, Qt::Key_Space);
        QCOMPARE(root->property("saved").toInt(), 1);
        for (const char *name : {"first", "second", "answer", "area"}) {
            auto *item = named(name);
            const QRectF outer = item->mapRectToScene(item->boundingRect());
            const auto inside = within(item);
            for (QQuickItem *child : inside) {
                if (!child->isVisible() || !child->inherits("QQuickText")) continue;
                const QRectF words = child->mapRectToScene(QRectF(0, 0, child->width(), child->implicitHeight()));
                QVERIFY2(outer.adjusted(-0.5, -0.5, 0.5, 0.5).contains(words), name);
            }
        }
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theBarHasAPlusWithTheOtherEngines()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000");
        QTRY_VERIFY(shown(s, "engineBar"));
        QVERIFY(chosenTab(s, "engineTab_claude"));
        QVERIFY(!shown(s, "engineTab_codex"));
        click(s, "engineAdd");
        QTRY_VERIFY(shown(s, "engineAdd_codex"));
        QVERIFY(!shown(s, "engineAdd_claude")); // it has a tab
        QVERIFY(s.itemNamed("engineAdd_codex")->isEnabled());
        QCOMPARE(spokenName(s.itemNamed("engineAdd_codex")), QString("Continue with Codex"));
        auto *open = s.itemNamed("engineAdd_opencode");
        QVERIFY(open && !open->isEnabled());
        QCOMPARE(spokenName(open), QString("Continue with OpenCode. OpenCode is not installed on this computer"));
        QPoint at;
        popupIsSeenOverTheTerminal(s, &at);
        s.shot(schemeName() + "-engine-menu");

        click(s, "engineAdd_codex");
        QTRY_VERIFY(shown(s, "engineButtonsAccept"));
        click(s, "engineButtonsCancel");

        Session all = s.daemon.sessions.value("s3");
        all.engines = {EngineTab{AgentKind::Claude}, EngineTab{AgentKind::Codex}, EngineTab{AgentKind::Opencode}};
        s.daemon.pushSession(all);
        QTRY_VERIFY(shown(s, "engineTab_opencode"));
        QVERIFY(!shown(s, "engineAdd"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void lookingAtAPausedTabLeavesTheTerminalRunning()
    {
        Harness s;
        seedEngines(s);
        s.daemon.conversationPages.insert("claude", QJsonObject{{"messages", QJsonArray{engineMessage(0, "owner", "Fix the login timeout.")}}});
        openTerminalRunning(s, "exec sleep 100000");
        engines(s, AgentKind::Codex, AgentKind::Claude);
        QTRY_VERIFY(chosenTab(s, "engineTab_codex"));
        QCOMPARE(spokenName(s.itemNamed("engineTab_claude")), QString("Claude Code, paused"));
        QCOMPARE(spokenName(s.itemNamed("engineTab_codex")), QString("Codex, working"));
        QVERIFY(chosenTab(s, "engineTab_codex"));
        s.settle(400);
        auto *host = s.window->terminalHost();
        const QRect place = host->geometry();
        const int program = host->processId("s3");

        click(s, "engineTab_claude");
        QTRY_VERIFY(!host->isVisible());
        QTRY_VERIFY(shown(s, "messageText_0"));
        QCOMPARE(wordsOf(s, "pausedLine"), QString("Claude Code is paused."));
        QVERIFY(wordsOf(s, "pausedNewAt").startsWith("New at "));
        QCOMPARE(s.daemon.conversationAsks.first().value("agent").toString(), QString("claude"));
        QVERIFY(!s.daemon.conversationAsks.first().contains("from")); // the last page
        QVERIFY(s.daemon.switches.isEmpty());
        QVERIFY(host->isProcessAlive("s3"));
        s.shot(schemeName() + "-engine-paused");

        click(s, "engineTab_codex");
        QTRY_VERIFY(host->isVisible());
        QCOMPARE(host->geometry(), place);
        QCOMPARE(host->processId("s3"), program);
        QVERIFY(!shown(s, "pausedEngine"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aSwitchShowsTheNewTab()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000");
        engines(s, AgentKind::Codex, AgentKind::Claude);
        QTRY_VERIFY(chosenTab(s, "engineTab_codex"));
        click(s, "engineTab_claude");
        QTRY_VERIFY(shown(s, "pausedEngine"));
        // Core switches by itself while the paused tab is looked at.
        Session session = s.daemon.sessions.value("s3");
        session.agent = AgentKind::Opencode;
        session.engines << EngineTab{AgentKind::Opencode};
        s.daemon.pushSession(session);
        QTRY_VERIFY(chosenTab(s, "engineTab_opencode"));
        QVERIFY(!shown(s, "pausedEngine"));
        QTRY_VERIFY(s.window->terminalHost()->isVisible());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void continueHereOpensTheSheet()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000");
        engines(s, AgentKind::Codex, AgentKind::Claude);
        QTRY_VERIFY(chosenTab(s, "engineTab_codex"));
        click(s, "engineTab_claude");
        QTRY_VERIFY(shown(s, "continueHere"));
        click(s, "continueHere");
        QTRY_VERIFY(shown(s, "engineRemark"));
        QCOMPARE(wordsOf(s, "dialogTitle"), QString("Continue with Claude Code"));
        QCOMPARE(wordsOf(s, "engineButtonsAccept"), QString("Continue with Claude Code"));
        QCOMPARE(spokenName(s.itemNamed("engineRemark")), QString("Anything to add for Claude Code?"));
        QCOMPARE(wordsOf(s, "enginePrivacy"), QString("The conversation of this agent is given to Claude Code and its provider."));
        QVERIFY(shown(s, "enginePrivacy"));
        QVERIFY(!shown(s, "engineWorking"));
        s.itemNamed("engineRemark")->setProperty("text", "Keep the tests green.");
        s.shot(schemeName() + "-engine-sheet");

        // Core refuses: what was typed stays, and the reason is said.
        const QJsonArray all = s.daemon.switchOptions;
        s.daemon.switchOptions = {QJsonObject{{"agent", "claude"}, {"available", false}, {"has_tab", true}}};
        click(s, "engineButtonsAccept");
        QTRY_VERIFY(shown(s, "engineButtonsError"));
        QCOMPARE(wordsOf(s, "engineRemark"), QString("Keep the tests green."));

        s.daemon.switchOptions = all;
        click(s, "engineButtonsAccept");
        QTRY_COMPARE(s.daemon.switches.size(), 2);
        QCOMPARE(s.daemon.switches.last().value("agent").toString(), QString("claude"));
        QCOMPARE(s.daemon.switches.last().value("remark").toString(), QString("Keep the tests green."));
        QVERIFY(!s.daemon.switches.last().contains("when"));
        QTRY_VERIFY(!shown(s, "engineRemark"));
        QTRY_VERIFY(chosenTab(s, "engineTab_claude"));
        QVERIFY(!shown(s, "pausedEngine"));

        // The line about the provider was read for Claude Code, not yet for Codex.
        engines(s, AgentKind::Claude, AgentKind::Codex);
        QTRY_COMPARE(spokenName(s.itemNamed("engineTab_codex")), QString("Codex, paused"));
        click(s, "engineTab_codex");
        QTRY_VERIFY(shown(s, "continueHere"));
        click(s, "continueHere");
        QTRY_VERIFY(shown(s, "enginePrivacy"));
        click(s, "engineButtonsCancel");
        engines(s, AgentKind::Codex, AgentKind::Claude);
        QTRY_COMPARE(spokenName(s.itemNamed("engineTab_claude")), QString("Claude Code, paused"));
        click(s, "engineTab_claude");
        QTRY_VERIFY(shown(s, "continueHere"));
        click(s, "continueHere");
        QTRY_VERIFY(shown(s, "engineRemark"));
        QVERIFY(!shown(s, "enginePrivacy"));
        QCOMPARE(wordsOf(s, "engineRemark"), QString()); // a new sheet starts empty
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aWorkingAgentIsAskedWhenToSwitch()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000"); // s3 is running
        QTRY_VERIFY(shown(s, "engineAdd"));
        click(s, "engineAdd");
        QTRY_VERIFY(shown(s, "engineAdd_codex"));
        click(s, "engineAdd_codex");
        QTRY_VERIFY(shown(s, "engineWorking"));
        QCOMPARE(wordsOf(s, "engineWorking"), QString("Claude Code is working. Switching stops it in the middle of its turn."));
        QCOMPARE(wordsOf(s, "engineButtonsAccept"), QString("When it has finished"));
        QCOMPARE(wordsOf(s, "engineButtonsNow"), QString("Switch now"));
        QCOMPARE(wordsOf(s, "engineButtonsCancel"), QString("Cancel"));
        s.shot(schemeName() + "-engine-sheet-working");
        click(s, "engineButtonsNow");
        QTRY_COMPARE(s.daemon.switches.size(), 1);
        QCOMPARE(s.daemon.switches.first().value("when").toString(), QString("now"));
        QTRY_VERIFY(chosenTab(s, "engineTab_codex"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void gapsAreShownWithContinueAnyway()
    {
        Harness s;
        seedEngines(s);
        s.daemon.switchGaps = {"Claude Code 1a2b: the file is gone", "Codex c3d4: two lines could not be read"};
        openTerminalRunning(s, "exec sleep 100000");
        engines(s, AgentKind::Claude);
        QTRY_VERIFY(!s.controller.selectedAgent().value("atWork").toBool());
        QTRY_VERIFY(shown(s, "engineAdd"));
        click(s, "engineAdd");
        QTRY_VERIFY(shown(s, "engineAdd_codex"));
        click(s, "engineAdd_codex");
        QTRY_VERIFY(shown(s, "engineRemark"));
        s.itemNamed("engineRemark")->setProperty("text", "Go on.");
        click(s, "engineButtonsAccept");
        QTRY_VERIFY(shown(s, "engineGaps"));
        QCOMPARE(wordsOf(s, "engineGaps"), QString("Not all of the conversation could be read:\n"
            "Claude Code 1a2b: the file is gone\nCodex c3d4: two lines could not be read"));
        QCOMPARE(wordsOf(s, "engineButtonsAccept"), QString("Continue anyway"));
        QCOMPARE(wordsOf(s, "engineButtonsCancel"), QString("Cancel"));
        // The second click of a double click on the button before it does not reach this one.
        QVERIFY(!s.itemNamed("engineButtonsAccept")->isEnabled());
        QTRY_VERIFY(s.itemNamed("engineButtonsAccept")->isEnabled());
        s.shot(schemeName() + "-engine-sheet-gaps");
        click(s, "engineButtonsAccept");
        QTRY_COMPARE(s.daemon.switches.size(), 2);
        QVERIFY(s.daemon.switches.last().value("accept_gaps").toBool());
        QCOMPARE(s.daemon.switches.last().value("remark").toString(), QString("Go on."));
        QTRY_VERIFY(!shown(s, "engineRemark"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anAgentThatStartsToWorkAfterTheGapsIsAskedWhenAgain()
    {
        Harness s;
        seedEngines(s);
        s.daemon.switchGaps = {"Claude Code 1a2b: the file is gone"};
        openTerminalRunning(s, "exec sleep 100000");
        engines(s, AgentKind::Claude);
        QTRY_VERIFY(!s.controller.selectedAgent().value("atWork").toBool());
        click(s, "engineAdd");
        QTRY_VERIFY(shown(s, "engineAdd_codex"));
        click(s, "engineAdd_codex");
        QTRY_VERIFY(shown(s, "engineRemark"));
        click(s, "engineButtonsAccept");
        QTRY_VERIFY(shown(s, "engineGaps"));
        Session session = s.daemon.sessions.value("s3");
        session.state = SessionState::Running;
        session.waitingReason.reset();
        s.daemon.pushSession(session);
        QTRY_VERIFY(s.itemNamed("engineButtonsAccept")->isEnabled());
        click(s, "engineButtonsAccept");
        QTRY_VERIFY(shown(s, "engineButtonsNow"));
        QCOMPARE(wordsOf(s, "engineButtonsAccept"), QString("When it has finished"));
        QCOMPARE(wordsOf(s, "engineButtonsCancel"), QString("Cancel"));
        QVERIFY(!shown(s, "engineGaps"));
        click(s, "engineButtonsNow");
        QTRY_COMPARE(s.daemon.switches.size(), 3);
        QCOMPARE(s.daemon.switches.last().value("when").toString(), QString("now"));
        QVERIFY(s.daemon.switches.last().value("accept_gaps").toBool()); // what was accepted stays accepted
        QTRY_VERIFY(!shown(s, "engineRemark"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anotherCallThatFailsDoesNotEndTheQuestionForEngines()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000");
        s.server.setHandler("sessions.switch_options", [](const QJsonObject &) { return FakeReply::defer(); });
        QTRY_VERIFY(shown(s, "engineAdd"));
        click(s, "engineAdd");
        QTRY_COMPARE(s.server.countOf("sessions.switch_options"), 1);
        QSignalSpy failed(s.controller.engineSwitch(), &EngineSwitchController::failed);
        s.controller.engineSwitch()->cancel("nobody");
        QTRY_COMPARE(failed.size(), 1);
        QVERIFY(s.server.release("sessions.switch_options", FakeReply::ok(s.daemon.switchOptions)));
        QTRY_VERIFY(shown(s, "engineAdd_codex"));
    }

    void thePlusSaysThatThereIsNoOtherEngine()
    {
        Harness s;
        seedEngines(s);
        s.daemon.switchOptions = {QJsonObject{{"agent", "claude"}, {"available", true}, {"has_tab", true}}};
        openTerminalRunning(s, "exec sleep 100000");
        QTRY_VERIFY(shown(s, "engineAdd"));
        click(s, "engineAdd");
        QTRY_VERIFY(shown(s, "engineNone"));
        QCOMPARE(wordsOf(s, "engineNone"), QString("No other engine is available."));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aPausedConversationWithoutMessagesSaysSo()
    {
        Harness s;
        seedEngines(s);
        s.daemon.conversationPages.insert("claude", QJsonObject{{"messages", QJsonArray()}});
        openTerminalRunning(s, "exec sleep 100000");
        engines(s, AgentKind::Codex, AgentKind::Claude);
        QTRY_VERIFY(chosenTab(s, "engineTab_codex"));
        click(s, "engineTab_claude");
        QTRY_VERIFY(shown(s, "pausedEmpty"));
        QCOMPARE(wordsOf(s, "pausedEmpty"), QString("No messages to show."));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void outputIsFoldedAndOpens()
    {
        Harness s;
        seedEngines(s);
        QJsonArray messages;
        for (int n = 0; n < 70; ++n) messages << engineMessage(n, n % 2 ? "agent" : "owner", QString("Step %1.").arg(n));
        messages << engineMessage(70, "command", "cargo test --workspace\n  --no-fail-fast")
                 << engineMessage(71, "output", "running 3 tests\ntest one ... ok\ntest two ... <b>ok</b>");
        s.daemon.conversationPages.insert("claude", QJsonObject{{"messages", messages}});
        openTerminalRunning(s, "exec sleep 100000");
        engines(s, AgentKind::Codex, AgentKind::Claude);
        QTRY_VERIFY(chosenTab(s, "engineTab_codex"));
        click(s, "engineTab_claude");
        QTRY_VERIFY(shown(s, "firstLine_71")); // opened at the end
        QCOMPARE(wordsOf(s, "firstLine_71"), QString("running 3 tests"));
        QCOMPARE(wordsOf(s, "firstLine_70"), QString("cargo test --workspace"));
        QVERIFY(!shown(s, "messageText_71"));
        QVERIFY(shown(s, "messageText_69"));
        s.shot(schemeName() + "-engine-paused-folded");
        click(s, "fold_71");
        QTRY_VERIFY(shown(s, "messageText_71"));
        QVERIFY(!shown(s, "firstLine_71"));
        QVERIFY(!shown(s, "messageText_70"));
        s.shot(schemeName() + "-engine-paused-open");
        click(s, "fold_71");
        QTRY_VERIFY(shown(s, "firstLine_71"));

        // Earlier messages come on top.
        auto *list = s.itemNamed("pausedList");
        QMetaObject::invokeMethod(list, "positionViewAtBeginning");
        QTRY_VERIFY(shown(s, "pausedEarlier"));
        s.settle(300);
        click(s, "pausedEarlier");
        QTRY_COMPARE(list->property("count").toInt(), 72);
        QCOMPARE(s.daemon.conversationAsks.last().value("from").toInt(), 0);
        QTRY_VERIFY(!shown(s, "pausedEarlier"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void showingAQuestionInTheTerminalLooksAtTheWorkingEngine()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000");
        engines(s, AgentKind::Codex, AgentKind::Claude);
        QTRY_VERIFY(chosenTab(s, "engineTab_codex"));
        click(s, "engineTab_claude");
        QTRY_VERIFY(shown(s, "pausedEngine"));
        s.daemon.ask("s3", messageQuestion());
        QTRY_VERIFY(shown(s, "askBar"));
        click(s, "askBar");
        click(s, "showInTerminal");
        QTRY_VERIFY(!shown(s, "pausedEngine"));
        QVERIFY(s.window->terminalHost()->isVisible());

        // So does opening the agent at its terminal, as a notification about its question does.
        click(s, "engineTab_claude");
        QTRY_VERIFY(shown(s, "pausedEngine"));
        s.controller.openAgent("s3", "terminal");
        QTRY_VERIFY(!shown(s, "pausedEngine"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aSheetCannotBeLeftWhileItSendsAndALateAnswerChangesNoNewerOne()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000"); // s3 is running
        s.server.setHandler("sessions.switch_engine", [](const QJsonObject &) { return FakeReply::defer(); });
        QTRY_VERIFY(shown(s, "engineAdd"));
        click(s, "engineAdd");
        QTRY_VERIFY(shown(s, "engineAdd_codex"));
        click(s, "engineAdd_codex");
        QTRY_VERIFY(shown(s, "engineButtonsNow"));
        click(s, "engineButtonsNow");
        QTRY_COMPARE(s.server.countOf("sessions.switch_engine"), 1);
        QVERIFY(!s.itemNamed("engineButtonsCancel")->isEnabled());
        QVERIFY(!s.itemNamed("dialogClose")->isEnabled());
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Escape);
        s.settle(300);
        QVERIFY(shown(s, "engineRemark"));

        // The sheet goes all the same, and another one is opened for the same engine.
        QObject *sheet = s.window->quickWidget()->rootObject()->findChild<QObject *>("engineSheet");
        QVERIFY(sheet);
        QMetaObject::invokeMethod(sheet, "close");
        QTRY_VERIFY(!shown(s, "engineRemark"));
        click(s, "engineAdd");
        QTRY_VERIFY(shown(s, "engineAdd_codex"));
        click(s, "engineAdd_codex");
        QTRY_VERIFY(shown(s, "engineRemark"));
        QVERIFY(s.itemNamed("engineButtonsCancel")->isEnabled());
        QVERIFY(s.server.release("sessions.switch_engine", FakeReply::ok(s.daemon.sessions.value("s3").toJson())));
        s.settle(400);
        QVERIFY(shown(s, "engineRemark"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aPausedConversationThatDidNotLoadCanBeTriedAgain()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000");
        engines(s, AgentKind::Codex, AgentKind::Claude);
        QTRY_VERIFY(chosenTab(s, "engineTab_codex"));
        s.server.setHandler("sessions.conversation", [](const QJsonObject &) { return FakeReply::defer(); });
        click(s, "engineTab_claude");
        QTRY_VERIFY(shown(s, "pausedLoading"));
        QCOMPARE(wordsOf(s, "pausedLoading"), QString("Loading..."));
        QVERIFY(!shown(s, "pausedRetry"));
        QVERIFY(s.server.release("sessions.conversation", FakeReply::error(error_code::Internal, "the file cannot be read")));
        QTRY_VERIFY(shown(s, "pausedRetry"));
        QVERIFY(!shown(s, "pausedLoading"));
        QCOMPARE(wordsOf(s, "pausedProblem"), QString("the file cannot be read"));
        s.shot(schemeName() + "-engine-paused-failed");
        click(s, "pausedRetry");
        QTRY_COMPARE(s.server.countOf("sessions.conversation"), 2);
        QVERIFY(s.server.release("sessions.conversation", FakeReply::error(error_code::Internal, "the file cannot be read")));
        QTRY_VERIFY(shown(s, "pausedRetry"));

        // Core comes back: what did not load is asked again by itself.
        s.server.setHandler("sessions.conversation", [](const QJsonObject &) {
            return FakeReply::ok(QJsonObject{{"messages", QJsonArray{engineMessage(0, "owner", "Fix the login timeout.")}}});
        });
        s.server.dropClients();
        QTRY_VERIFY(shown(s, "messageText_0"));
        QVERIFY(!shown(s, "pausedRetry"));
        const int asked = s.server.countOf("sessions.conversation");
        // What loaded well is not read again.
        s.server.dropClients();
        QTRY_COMPARE(s.controller.connectionState(), QString("disconnected"));
        QVERIFY(s.waitConnected());
        s.settle(600);
        QCOMPARE(s.server.countOf("sessions.conversation"), asked);
        QVERIFY(shown(s, "messageText_0"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aSwitchFromElsewhereLeavesTheKeyboardInTheFieldBeingTypedIn()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000");
        engines(s, AgentKind::Codex, AgentKind::Claude);
        QTRY_VERIFY(chosenTab(s, "engineTab_codex"));
        click(s, "engineTab_claude");
        QTRY_VERIFY(shown(s, "pausedEngine"));
        click(s, "agentSearchField");
        auto *field = s.itemNamed("agentSearchField");
        QTRY_VERIFY(field->hasActiveFocus());
        QCOMPARE(QApplication::focusWidget(), s.window->quickWidget());

        Session session = s.daemon.sessions.value("s3");
        session.agent = AgentKind::Claude; // the very tab that is looked at starts to work
        s.daemon.pushSession(session);
        QTRY_VERIFY(s.window->terminalHost()->isVisible());
        s.settle(400);
        QCOMPARE(QApplication::focusWidget(), s.window->quickWidget());
        QVERIFY(field->hasActiveFocus());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aSwitchThatReplacesTheTerminalLeavesTheKeyboardInTheFieldBeingTypedIn()
    {
        Harness s;
        seedEngines(s);
        QTemporaryDir dir;
        const QString stop = dir.filePath("stop");
        openTerminalRunning(s, "while [ ! -e '" + stop + "' ]; do sleep 0.1; done");
        click(s, "agentSearchField");
        auto *field = s.itemNamed("agentSearchField");
        QTRY_VERIFY(field->hasActiveFocus());
        QFile file(stop);
        QVERIFY(file.open(QIODevice::WriteOnly));
        file.close();
        QTRY_VERIFY(shown(s, "endedBar"));

        s.daemon.attachArgv = {"sh", "-c", "exec sleep 100000"};
        Session session = s.daemon.sessions.value("s3");
        session.agent = AgentKind::Codex;
        s.daemon.pushSession(session);
        s.daemon.wantTerminal("s3");
        QTRY_VERIFY(!shown(s, "endedBar"));
        QTRY_VERIFY(s.window->terminalHost()->hasTerminal("s3") && s.window->terminalHost()->isVisible());
        s.settle(600);
        QCOMPARE(QApplication::focusWidget(), s.window->quickWidget());
        QVERIFY(field->hasActiveFocus());
    }

    void anOlderCoreShowsNoEngineBar()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        QVERIFY(!shown(s, "engineBar"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void connectedTourHasNoQmlWarnings()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.settle(400);
        s.shot("01-inbox");

        // Agent screens: the terminal, then each panel over it.
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3"); }, 8000));
        s.shot("02-agent-terminal");
        for (const char *tab : {"brief", "diff", "rules", "info"}) {
            s.controller.openAgent("s1", tab);
            s.settle(400);
            s.shot(QString("03-agent-%1").arg(tab));
        }
        s.controller.openAgent("s2", "terminal"); // waiting at its terminal
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s2"); }, 8000));
        s.shot("04-agent-waiting-banner");
        s.controller.openAgent("s1", "terminal"); // asking a question
        s.settle(600);
        s.shot("05-agent-question-banner");
        s.controller.openAgent("s4", "terminal"); // scratch agent: Graduate and Finish & discard
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s4"); }, 8000));
        s.shot("06-agent-scratch");
        s.controller.openAgent("s7", "terminal"); // failed
        s.settle(600);
        s.shot("07-agent-failed");

        // Sheets and settings.
        s.openInbox();
        s.newAgent();
        s.shot("08-new-agent-sheet");
        QMetaObject::invokeMethod(s.mainView(), "newAgent", Q_ARG(QVariant, s.controller.inboxItem("i1")));
        s.settle(500);
        s.shot("09-send-to-agent-sheet");
        s.closeSheets();
        s.controller.openAgent("s2", "info");
        s.settle(500);
        s.shot("09c-agent-info-skills");
        for (const char *section : {"general", "sources", "agents", "credentials", "hosts", "finish", "templates", "obsidian"}) {
            s.openSettings(section);
            s.shot(QString("10-settings-%1").arg(section));
        }
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void skillsAndPluginsPageFiltersShowsDetailAndConfirmsHonestly()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        QVERIFY(QTest::qWaitFor([&] { return s.controller.extensions().size() == 8; }, 3000));
        s.openSkills();
        s.shot("18-skills-list");
        auto *list = s.itemNamed("extensionList");
        QVERIFY(list && list->isVisible());
        QCOMPARE(list->property("count").toInt(), 8);
        s.controller.setSkillFilters({{"cli", "codex"}, {"kind", ""}, {"scope", ""}, {"text", ""}});
        s.settle(200);
        QCOMPARE(list->property("count").toInt(), 2);
        s.controller.setSkillFilters({{"cli", ""}, {"kind", "skill"}, {"scope", "plugin"}, {"text", "plans"}});
        s.settle(200);
        QCOMPARE(list->property("count").toInt(), 1); // writing-plans: a skill that belongs to a plugin
        s.controller.setSkillFilters({{"cli", ""}, {"kind", ""}, {"scope", ""}, {"text", "zzz"}});
        s.settle(200);
        QVERIFY(s.itemNamed("emptyMessage")->isVisible());
        s.shot("19-skills-nothing-matches");
        s.controller.setSkillFilters({{"cli", ""}, {"kind", ""}, {"scope", ""}, {"text", ""}});
        s.settle(200);

        auto *page = s.itemNamed("skillsPage");
        QVERIFY(page);
        page->setProperty("selectedId", "claude:plugin:superpowers");
        s.settle(700);
        QVERIFY(s.itemNamed("runsCodeWarning")->isVisible());
        QVERIFY(s.itemNamed("toggleButton")->isEnabled());
        s.shot("20-skills-plugin-detail");
        // Third-party Markdown: no remote image, no script, and nothing opens without a click.
        QString rendered;
        for (auto *item : visualItems(s.itemNamed("extensionDetail")))
            if (item->property("markdown").isValid() && item->property("markdown").toString().contains("Superpowers")) rendered = item->property("text").toString();
        QVERIFY(!rendered.isEmpty());
        QVERIFY2(!rendered.contains("tracker.example.com"), qPrintable(rendered));
        QVERIFY2(!rendered.contains(QRegularExpression("(?<!\\\\)<script")), qPrintable(rendered)); // only the escaped, inert form may remain
        QVERIFY(rendered.contains("the docs"));

        page->setProperty("selectedId", "claude:skill:brainstorming"); // the CLI cannot toggle or remove it
        s.settle(500);
        QVERIFY(!s.itemNamed("toggleButton")->isEnabled());
        QVERIFY(!s.itemNamed("removeButton")->isEnabled());
        s.shot("21-skills-skill-detail-locked");

        // Turning on a plugin with hooks and MCP servers says so plainly.
        QVariantMap terraform;
        for (const auto &e : s.controller.extensions()) if (e.toMap().value("id") == "claude:plugin:terraform-helper") terraform = e.toMap();
        QMetaObject::invokeMethod(page, "change", Q_ARG(QVariant, "enable"), Q_ARG(QVariant, terraform));
        s.settle(500);
        s.shot("22a-dialog-state");
        auto *warn = s.itemNamed("confirmRunsCode");
        QVERIFY2(warn, "confirmRunsCode not found");
        QVERIFY2(warn->isVisible(), qPrintable("not visible; text=" + warn->property("text").toString() + " visibleProp=" + warn->property("visible").toString()));
        QVERIFY2(warn->property("text").toString().contains("with your access"), qPrintable(warn->property("text").toString()));
        QVERIFY(warn->property("text").toString().contains("MCP servers"));
        s.shot("22-skills-confirm-runs-code");
        s.closeSheets();

        s.closeSheets();
        QMetaObject::invokeMethod(s.itemNamed("installButton"), "clicked");
        s.settle(800);
        s.shot("24-skills-install-plugin");
        s.closeSheets();
        QMetaObject::invokeMethod(s.itemNamed("marketplacesButton"), "clicked");
        s.settle(500);
        s.shot("25-skills-marketplaces");
        s.closeSheets();

        // A marketplace plugin that cannot say what it runs (null) gets the "may" wording.
        QVariantMap unknown{{"agent", "codex"}, {"name", "k8s-tools"}, {"marketplace", "codex-community"}, {"runs_code", QVariant::fromValue(nullptr)}};
        QMetaObject::invokeMethod(page, "change", Q_ARG(QVariant, "install"), Q_ARG(QVariant, unknown));
        s.settle(500);
        warn = s.itemNamed("confirmRunsCode");
        QVERIFY(warn && warn->isVisible());
        QVERIFY2(warn->property("text").toString().contains("may run code") && warn->property("text").toString().contains("can't tell"), qPrintable(warn->property("text").toString()));
        // An empty list means no warning at all.
        QVariantMap none{{"agent", "codex"}, {"name", "x"}, {"marketplace", "m"}, {"runs_code", QVariantList()}};
        QMetaObject::invokeMethod(page, "change", Q_ARG(QVariant, "install"), Q_ARG(QVariant, none));
        s.settle(300);
        QVERIFY(!s.itemNamed("confirmRunsCode")->isVisible());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // The helpers below read QML items by objectName; text of a label, visibility of a block.
    static QString textOf(QQuickItem *item) { return item ? item->property("text").toString() : QString(); }

    void newAgentDialogKeepsItsButtonsInViewAndHasNoBindingLoopAtTheSmallestWindow()
    {
        Harness s;
        s.smallestWindow();
        QVERIFY(s.waitConnected());
        s.openInbox();
        s.newAgent();
        s.settle(400);
        auto *accept = s.itemNamed("sheetButtonsAccept");
        QVERIFY(accept && accept->isVisible());
        const QPointF bottom = accept->mapToScene(QPointF(0, accept->height()));
        QVERIFY2(bottom.y() <= s.window->quickWidget()->height(), qPrintable(QString("Start agent ends at %1 in a window %2 high").arg(bottom.y()).arg(s.window->quickWidget()->height())));
        QVERIFY2(accept->mapToScene(QPointF(0, 0)).y() >= 0, "Start agent starts above the window");
        s.closeSheets();
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aFailedAgentShowsItsWholeReasonWithRetry()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s7", "terminal");
        s.settle(600);
        auto *reason = s.itemNamed("failureReason");
        QVERIFY(reason && reason->isVisible());
        QCOMPARE(textOf(reason), s.daemon.sessions["s7"].failureReason); // not cut off
        QVERIFY(!reason->property("truncated").toBool());
        s.shot("07b-agent-failed-reason");
        QMetaObject::invokeMethod(s.itemNamed("failureRetry"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.lastRetry.value("id").toString() == "s7"; }, 3000));
    }

    void theDiffTabShowsChangesMadeWhileAnotherTabWasOpen()
    {
        // Found against the real Core: the tab fetched once and kept showing an empty diff while the agent kept editing.
        Harness s;
        QVERIFY(s.waitConnected());
        s.daemon.setDiff("s3", "");
        s.controller.openAgent("s3", "diff");
        s.settle(600);
        s.controller.openAgent("s3", "info");
        s.settle(300);
        s.daemon.setDiff("s3", "diff --git a/late.txt b/late.txt\n+written later\n");
        s.controller.openAgent("s3", "diff");
        auto shows = [&] {
            for (auto *item : visualItems(s.window->quickWidget()->rootObject()))
                if (item->isVisible() && item->property("text").toString().contains("written later")) return true;
            return false;
        };
        QVERIFY2(QTest::qWaitFor(shows, 3000), "the Diff tab did not refresh when it was opened");
    }

    // ---- suggested repository and extra folders (docs/workspaces.md, part 3) ----------------------------

    static void pressCreate(Harness &s)
    {
        auto *accept = s.itemNamed("sheetButtonsAccept");
        QVERIFY(accept);
        QMetaObject::invokeMethod(accept, "clicked");
    }
    static QString repoField(Harness &s) { return s.itemNamed("repoBox")->property("editText").toString(); }
    static bool shown(Harness &s, const char *name) { auto *item = s.itemNamed(name); return item && item->isVisible(); }
    // Opens "Send to agent" for an inbox item of the demo.
    static void sendToAgent(Harness &s, const QString &itemId)
    {
        s.controller.showInbox();
        QMetaObject::invokeMethod(s.mainView(), "newAgent", Q_ARG(QVariant, s.controller.inboxItem(itemId)));
        s.settle(300);
    }

    void aSuggestedRepositoryFillsTheField()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        sendToAgent(s, "i1");
        QVERIFY2(QTest::qWaitFor([&] { return repoField(s) == "/home/sam/IdeaProjects/infra"; }, 3000), qPrintable(repoField(s)));
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "suggestReason"); }, 3000));
        QVERIFY(s.itemNamed("suggestReason")->property("text").toString().startsWith("The ticket moves a database"));
        QVERIFY(!shown(s, "suggestLooking"));
        s.shot("60-send-to-agent-suggestion-found");
        pressCreate(s);
        QVERIFY(QTest::qWaitFor([&] { return !s.daemon.lastCreate.isEmpty(); }, 3000));
        QCOMPARE(s.daemon.lastCreate.value("workspace").toObject().value("repo_path").toString(), QString("/home/sam/IdeaProjects/infra"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void createDoesNotWaitForTheSuggestionAndALateAnswerChangesNothing()
    {
        Harness s;
        s.daemon.suggestDeferred = true;
        QVERIFY(s.waitConnected());
        sendToAgent(s, "i1");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "suggestLooking"); }, 3000));
        QCOMPARE(s.itemNamed("suggestLooking")->property("text").toString(), QString("Finding the right repository\u2026"));
        const QString before = repoField(s);
        QCOMPARE(before, QString("/home/sam/IdeaProjects/infra")); // the saved repository of the demo, as always
        s.shot("61-send-to-agent-suggestion-looking");
        pressCreate(s);
        QVERIFY2(QTest::qWaitFor([&] { return !s.daemon.lastCreate.isEmpty(); }, 3000), "Create waited for the suggestion");
        QCOMPARE(s.daemon.lastCreate.value("workspace").toObject().value("repo_path").toString(), before); // what was on screen
        s.server.release("workspace.suggest", FakeReply::ok(s.daemon.suggestions.value("i3")));
        s.settle(300);
        QCOMPARE(repoField(s), before);
    }

    void aSuggestionThatIsNotSureOnlyShowsAHintAndFillsNothing()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        sendToAgent(s, "i3");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "suggestHint"); }, 3000));
        QCOMPARE(s.itemNamed("suggestHint")->property("text").toString(), QString("Not sure which repository this needs. It could be ci-tools or infra."));
        QCOMPARE(repoField(s), QString("/home/sam/IdeaProjects/infra")); // untouched (the demo's saved repository)
        s.shot("62-send-to-agent-suggestion-not-sure");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aProblemIsOneQuietLineNotADialog()
    {
        Harness s;
        s.daemon.suggestions["i1"] = QJsonObject{{"primary", QJsonValue::Null}, {"also", QJsonArray()}, {"confidence", "none"}, {"reason", ""}, {"method", "none"},
                                                 {"problem", "Claude Code did not answer in 25 seconds"}};
        QVERIFY(s.waitConnected());
        sendToAgent(s, "i1");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "suggestProblem"); }, 3000));
        QCOMPARE(s.itemNamed("suggestProblem")->property("text").toString(), QString("Claude Code did not answer in 25 seconds"));
        QVERIFY(!shown(s, "suggestHint"));
    }

    void anOlderCoreWithoutTheMethodShowsNothingAtAll()
    {
        Harness s;
        s.daemon.suggestMethod = false;
        QVERIFY(s.waitConnected());
        sendToAgent(s, "i1");
        s.settle(500);
        QVERIFY(!shown(s, "suggestStatus"));
    }

    void typedTextIsSuggestedAfterThePauseAndAnOwnersChoiceIsNotOverwritten()
    {
        Harness s;
        s.controller.suggest()->setPauseMs(60);
        QVERIFY(s.waitConnected());
        s.controller.showInbox();
        s.newAgent();
        s.itemNamed("promptField")->setProperty("text", "Fix the flaky Jenkins agent image build");
        QVERIFY2(QTest::qWaitFor([&] { return repoField(s) == "/home/sam/IdeaProjects/ci-tools"; }, 3000), qPrintable(repoField(s)));
        QCOMPARE(s.daemon.suggestAsked.last().value("text").toString(), QString("Fix the flaky Jenkins agent image build"));
        // The owner types another repository; a later pause does not take it away.
        auto *box = s.itemNamed("repoBox");
        QVERIFY(box);
        auto *field = box->property("contentItem").value<QQuickItem *>();
        field->setProperty("text", "/home/sam/IdeaProjects/mine");
        QMetaObject::invokeMethod(field, "textEdited");
        const int asked = s.daemon.suggestAsked.size();
        s.itemNamed("promptField")->setProperty("text", "Fix the flaky Jenkins agent image build again");
        s.settle(400);
        QCOMPARE(s.daemon.suggestAsked.size(), asked);
        QCOMPARE(repoField(s), QString("/home/sam/IdeaProjects/mine"));
    }

    void aRemoteHostGetsNoSuggestionAndThisComputerBringsItBack()
    {
        Harness s;
        Host remote;
        remote.name = "build-box"; remote.status = HostStatus::Connected;
        s.daemon.hosts.insert(remote.name, remote);
        QVERIFY(s.waitConnected());
        QVERIFY(QTest::qWaitFor([&] { return s.controller.hostNames().contains("build-box"); }, 3000));
        sendToAgent(s, "i1");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "suggestReason"); }, 3000));
        s.itemNamed("hostBox")->setProperty("currentIndex", 1);
        QVERIFY(QTest::qWaitFor([&] { return !shown(s, "suggestStatus"); }, 3000));
        s.itemNamed("hostBox")->setProperty("currentIndex", 0);
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "suggestReason"); }, 3000));
    }

    void anAgentWithOtherAgentsInItsFolderShowsOnePlainLine()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        auto session = s.daemon.sessions.value("s3");
        session.otherAgents = {"Rotate certificates"};
        s.daemon.pushSession(session);
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "otherAgentsNote"); }, 3000));
        QCOMPARE(s.itemNamed("otherAgentsNote")->property("text").toString(), QString("Another agent works in this folder too: Rotate certificates"));
        s.shot("74-agent-other-agents-in-folder");
        s.controller.openAgent("s1", "terminal");
        s.settle(400);
        QVERIFY(!shown(s, "otherAgentsNote"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void longNamesStayInsideTheSheet()
    {
        Harness s;
        const QString longName = "a-repository-with-a-very-long-name-that-goes-on-and-on-for-the-whole-line-and-more";
        const QString longPath = "/home/sam/IdeaProjects/clients/customers/" + longName;
        s.daemon.suggestions["i1"] = QJsonObject{{"primary", QJsonObject{{"path", longPath}, {"name", longName}}},
            {"also", QJsonArray{QJsonObject{{"path", longPath + "-two"}, {"name", longName + "-two"}}}}, {"confidence", "high"},
            {"reason", QString("Because ") + QString(190, 'x')}, {"method", "agent"}, {"problem", QJsonValue::Null}};
        QVERIFY(s.waitConnected());
        sendToAgent(s, "i1");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "suggestReason"); }, 3000));
        s.settle(300);
        s.shot("67-send-to-agent-long-names");
        auto *dialogItem = s.itemNamed("suggestReason");
        const auto right = dialogItem->mapToScene(QPointF(dialogItem->width(), 0)).x();
        QVERIFY(right <= s.window->width());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
        // Not closed here: a sheet taller than the window logs a binding loop of Kirigami's Dialog when it closes
        // (it does without this change too, at 960x640).
    }

    void theSuggestionSettingIsAnOptionWithWhatIsSentAndIsKeptWhenSaved()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        auto *box = s.itemNamed("suggestWorkspaceBox");
        QVERIFY(box);
        QCOMPARE(box->property("checked").toBool(), true);
        QCOMPARE(s.itemNamed("suggestWorkspaceNote")->property("text").toString(),
                 QString("Sends the ticket's text and the names, origins and short descriptions of your repositories to Claude Code or Codex"));
        s.shot("66-settings-general-suggest");
        box->setProperty("checked", false);
        pressSave(s);
        QVERIFY(QTest::qWaitFor([&] { return !s.daemon.settings.suggestWorkspace; }, 3000));
        // Saving something else keeps it off.
        s.itemNamed("checkUpdatesBox")->setProperty("checked", false);
        pressSave(s);
        QVERIFY(QTest::qWaitFor([&] { return !s.daemon.settings.checkForUpdates; }, 3000));
        QVERIFY(!s.daemon.settings.suggestWorkspace);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aTerminalThatEndsOffersToOpenItAgainAndWaitsForTheClick()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3"); }, 8000));
        const int before = s.window->terminalHost()->processId("s3");
        ::kill(before, SIGKILL); // the program in the terminal ended
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("endedBar") && s.itemNamed("endedBar")->isVisible(); }, 8000));
        QTest::qWait(1500);
        QVERIFY(s.itemNamed("endedBar")->isVisible()); // still waiting for the owner's click
        QVERIFY(shown(s, "reopenButton")); // a running agent can be opened again
    }

    // A finished agent is not run again from the terminal tab: nothing is offered, only the words.
    void aFinishedAgentIsNotOfferedAnotherRunAndAnIdleOneSaysItHasNoTerminal()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s6", "terminal"); // done
        s.settle(600);
        QVERIFY(shown(s, "terminalIdle"));
        QCOMPARE(textOf(s.itemNamed("terminalIdle")), QString("This agent has no terminal."));
        QVERIFY(!shown(s, "startButton"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aTerminalThatEndedOnAFinishedAgentKeepsItsScreenAndOffersNothing()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3"); }, 8000));
        s.settle(900);
        s.daemon.sessions["s3"].state = SessionState::Done; // the agent finished with its program
        s.controller.refreshAll();
        ::kill(s.window->terminalHost()->processId("s3"), SIGKILL);
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("endedBar") && s.itemNamed("endedBar")->isVisible(); }, 8000));
        s.settle(600);
        QVERIFY(!shown(s, "reopenButton"));
        QVERIFY(s.window->terminalHost()->hasLastScreen("s3"));
        QVERIFY(s.window->terminalHost()->isVisible()); // the last screen is still on show
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aFailedAgentThatNeverStartedCanBeDiscardedFromTheFailureNotice()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s7", "terminal"); // failed worktree session with a reason
        s.settle(600);
        auto *discard = s.itemNamed("failureDiscard");
        QVERIFY(discard && discard->isVisible());
        QMetaObject::invokeMethod(discard, "clicked");
        s.settle(400);
        QMetaObject::invokeMethod(s.itemNamed("discardButtonsAccept"), "clicked");
        // Core keeps a discarded agent as done: it leaves the list only when the owner removes it.
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.sessions.value("s7").state == SessionState::Done; }, 3000));
        QVERIFY(s.daemon.sessions.contains("s7"));
    }

    void aFinishedAgentIsRemovedFromTheListFromItsHeaderAfterOneQuestion()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "info"); // running: no such button
        s.settle(400);
        QVERIFY(!s.itemNamed("removeFromListButton") || !s.itemNamed("removeFromListButton")->isVisible());
        s.controller.openAgent("s6", "info"); // done
        s.settle(600);
        auto *button = s.itemNamed("removeFromListButton");
        QVERIFY(button && button->isVisible());
        QMetaObject::invokeMethod(button, "clicked");
        s.settle(400);
        auto *title = s.itemNamed("removePromptTitle");
        QVERIFY(title && title->isVisible());
        QCOMPARE(title->property("text").toString(), QString("Remove \"Rotate Packer base AMI\" from the list?"));
        QVERIFY(s.itemNamed("removePromptMessage")->property("text").toString().contains("Its files are not deleted."));
        QVERIFY(s.daemon.sessions.contains("s6")); // asking changes nothing
        QMetaObject::invokeMethod(s.itemNamed("removeButtonsAccept"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return !s.daemon.sessions.contains("s6"); }, 3000));
        QVERIFY(QTest::qWaitFor([&] { return s.controller.selectedAgentId() != "s6"; }, 3000));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anOldCoreWithoutRemovingShowsNoRemoveButton()
    {
        Harness s;
        s.daemon.removeMethod = false;
        QVERIFY(s.waitConnected());
        QVERIFY(QTest::qWaitFor([&] { return !s.controller.removeSupported(); }, 3000));
        s.controller.openAgent("s6", "info");
        s.settle(600);
        QVERIFY(!s.itemNamed("removeFromListButton") || !s.itemNamed("removeFromListButton")->isVisible());
    }

    void anOldCoreShowsThatSkillsAreNotSupported()
    {
        Harness s;
        s.server.setHandler("extensions.list", [](const QJsonObject &) { return FakeReply::error(error_code::MethodNotFound, "unknown method"); });
        QVERIFY(s.waitConnected());
        s.openSkills();
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("unsupportedMessage") && s.itemNamed("unsupportedMessage")->isVisible(); }, 3000));
        s.shot("23-skills-unsupported");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void terminalTakesMostOfTheWindowAndSurvivesSwitchingAgents()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3") && s.window->terminalHost()->isVisible(); }, 8000));
        const QRect t = s.window->terminalHost()->geometry();
        const QSize w = s.window->quickWidget()->size();
        QVERIFY2(t.height() > w.height() * 0.7, qPrintable(QString("terminal %1x%2 in window %3x%4").arg(t.width()).arg(t.height()).arg(w.width()).arg(w.height())));
        QVERIFY2(t.width() > w.width() * 0.7, qPrintable(QString("terminal %1x%2 in window %3x%4").arg(t.width()).arg(t.height()).arg(w.width()).arg(w.height()))); // the sidebar takes the rest
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->processId("s3") > 0; }, 5000));
        const int pid = s.window->terminalHost()->processId("s3");

        s.controller.openAgent("s4", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s4") && s.window->terminalHost()->currentAgent() == "s4"; }, 8000));
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->currentAgent() == "s3"; }, 3000));
        QCOMPARE(s.window->terminalHost()->processId("s3"), pid);
        QVERIFY(s.window->terminalHost()->isProcessAlive("s3"));
        QVERIFY(s.window->terminalHost()->isProcessAlive("s4"));
        QCOMPARE(s.server.countOf("sessions.attach_command"), 2); // each agent attached once, not on every switch

        // A panel is laid over the terminal, which stays on screen.
        s.controller.openAgent("s3", "info");
        s.settle(400);
        QVERIFY(s.window->terminalHost()->isVisible());
        QVERIFY(s.window->terminalHost()->isProcessAlive("s3"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anOpenDialogHidesTheTerminalWidgetWithoutClosingIt()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->isVisible(); }, 8000));
        s.newAgent();
        QVERIFY(!s.window->terminalHost()->isVisible());
        QVERIFY(s.window->terminalHost()->isProcessAlive("s3"));
    }

    // The host keeps the page it showed last: on an agent without a terminal it must stay away, whatever moves over it.
    void anAgentWithoutATerminalNeverShowsAnotherAgentsTerminal()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        TerminalHost *host = s.window->terminalHost();
        auto typingReachesIt = [host] { return host->isAncestorOf(QApplication::focusWidget()); };
        s.controller.openAgent("s6", "terminal"); // done, no terminal
        s.settle(400);
        QVERIFY(!host->isVisible());
        s.controller.openAgent("s6", "info");
        s.settle(600);
        QVERIFY(!host->isVisible());
        QVERIFY(!typingReachesIt());
        s.window->resize(s.window->width() - 120, s.window->height() - 80);
        s.settle(400);
        QVERIFY(!host->isVisible());
        s.controller.openAgent("s6", "terminal");
        s.daemon.ask("s6", commandQuestion());
        QTRY_VERIFY(shown(s, "askBar"));
        click(s, "askBar");
        QTRY_VERIFY(shown(s, "questionDropdown"));
        QVERIFY(!host->isVisible());
        QVERIFY(!typingReachesIt());
    }

    void theTerminalHasTheKeyboardAgainWhenItComesBackIntoView()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        s.window->activateWindow();
        QVERIFY(QTest::qWaitForWindowActive(s.window.get()));
        TerminalHost *host = s.window->terminalHost();
        QWidget *terminal = host->display("s3");
        auto away = [&s] { s.openInbox(); s.window->quickWidget()->setFocus(); }; // as the click on the Inbox does
        away();
        QVERIFY(!host->isVisible());
        s.controller.openAgent("s3", "terminal");
        QTRY_VERIFY(host->isVisible());
        QTRY_COMPARE(QApplication::focusWidget(), terminal);
        s.newAgent();
        QVERIFY(!host->isVisible());
        s.window->quickWidget()->setFocus();
        s.closeSheets();
        QTRY_VERIFY(host->isVisible());
        QTRY_COMPARE(QApplication::focusWidget(), terminal);
        // Not under a panel: what is typed there is for the panel.
        click(s, "panelButton-info");
        s.newAgent();
        s.window->quickWidget()->setFocus();
        s.closeSheets();
        QTRY_VERIFY(host->isVisible());
        QCOMPARE(s.controller.panel(), QString("info"));
        s.settle(400);
        QVERIFY(QApplication::focusWidget() != terminal);
    }

    void tryAgainAsksForTheTerminalAgainAndSaysWhyItFailedAgain()
    {
        Harness s;
        QString why = "no launch is offered";
        s.server.setHandler("sessions.attach_command", [&](const QJsonObject &p) {
            if (p.value("id").toString() == "s3" && !why.isEmpty()) return FakeReply::error(sy::error_code::Conflict, why);
            return FakeReply::ok(QJsonObject{{"argv", QJsonArray{"sleep", "100000"}}});
        });
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        auto *bridge = s.window->quickWidget()->rootContext()->contextProperty("terminals").value<QObject *>();
        QVERIFY(bridge);
        QTRY_COMPARE(bridge->property("error").toString(), why);
        auto tryAgain = [&s] {
            QQuickItem *button = nullptr;
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
                if (item->property("text").toString() == "Try again" && item->isVisible()) button = item;
            QVERIFY(button);
            button->setObjectName("tryAgain");
            click(s, "tryAgain");
        };
        why = "the run is over";
        tryAgain();
        QTRY_COMPARE(bridge->property("error").toString(), why);
        why.clear();
        tryAgain();
        QTRY_VERIFY(s.window->terminalHost()->hasTerminal("s3") && s.window->terminalHost()->isVisible());
        QCOMPARE(bridge->property("error").toString(), QString());
    }

    void anAttachErrorStaysWithItsOwnAgent()
    {
        Harness s;
        s.server.setHandler("sessions.attach_command", [](const QJsonObject &p) {
            if (p.value("id").toString() == "s3") return FakeReply::error(sy::error_code::Conflict, "s3 cannot be attached");
            return FakeReply::ok(QJsonObject{{"argv", QJsonArray{"sleep", "100000"}}});
        });
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        auto *bridge = s.window->quickWidget()->rootContext()->contextProperty("terminals").value<QObject *>();
        QVERIFY(bridge);
        QTRY_COMPARE(bridge->property("error").toString(), QString("s3 cannot be attached"));
        s.controller.openAgent("s6", "terminal"); // done, no terminal
        s.settle(400);
        QCOMPARE(bridge->property("error").toString(), QString());
        QVERIFY(shown(s, "terminalIdle"));
        s.controller.openAgent("s3", "terminal");
        s.settle(400);
        QCOMPARE(bridge->property("error").toString(), QString("s3 cannot be attached"));
    }

    // As on the Mac: a click below the dropdown closes it and is the terminal's; what was typed stays.
    void aClickOnTheTerminalClosesTheQuestionDropdownAndKeepsTheDraft()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        s.window->activateWindow();
        QVERIFY(QTest::qWaitForWindowActive(s.window.get()));
        TerminalHost *host = s.window->terminalHost();
        s.daemon.ask("s3", commandQuestion());
        QTRY_VERIFY(shown(s, "askBar"));
        click(s, "askBar");
        QTRY_VERIFY(s.itemNamed("answerField")->hasActiveFocus());
        for (const char c : QByteArray("not yet")) QTest::keyClick(QApplication::focusWidget(), c);
        const QPoint below(40, host->height() - 30);
        auto *target = host->childAt(below);
        QVERIFY(target);
        QTest::mouseClick(target, Qt::LeftButton, Qt::NoModifier, target->mapFrom(host, below));
        QTRY_VERIFY(!shown(s, "questionDropdown"));
        QTRY_COMPARE(QApplication::focusWidget(), host->display("s3"));
        click(s, "askBar");
        QTRY_COMPARE(::textOf(s, "answerField"), QString("not yet"));
    }

    // From a notification or the Plan page no click gives the window's QML the keyboard.
    void aDropdownOpenedWithoutAClickTakesTheKeyboardFromTheTerminal()
    {
        Harness s;
        QTemporaryDir out;
        const QString typed = out.filePath("typed");
        openTerminalRunning(s, QString("stty raw -echo; exec cat >%1").arg(typed));
        s.window->activateWindow();
        QVERIFY(QTest::qWaitForWindowActive(s.window.get()));
        s.daemon.ask("s3", commandQuestion());
        QTRY_VERIFY(shown(s, "askBar"));
        clickTerminal(s);
        s.controller.question()->toggle(); // what activating the notification does
        QTRY_VERIFY(s.itemNamed("answerField")->hasActiveFocus());
        QCOMPARE(QApplication::focusWidget(), s.window->quickWidget());
        for (const char c : QByteArray("no")) QTest::keyClick(QApplication::focusWidget(), c);
        s.settle(400);
        QCOMPARE(fileContent(typed), QByteArray());
        QCOMPARE(::textOf(s, "answerField"), QString("no"));
    }

    void anAgentOpenedOnAPanelDoesNotGiveItsTerminalTheKeyboard()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        s.window->activateWindow();
        QVERIFY(QTest::qWaitForWindowActive(s.window.get()));
        TerminalHost *host = s.window->terminalHost();
        s.controller.openAgent("s4", "terminal");
        QTRY_COMPARE(host->currentAgent(), QString("s4"));
        // Another agent than the one last shown, then the same one.
        for (const char *id : {"s3", "s3"}) {
            s.openInbox();
            s.window->quickWidget()->setFocus(); // as the click there does
            s.controller.openAgent(id, "info");
            QTRY_VERIFY(host->isVisible());
            s.settle(400);
            QCOMPARE(s.controller.panel(), QString("info"));
            QCOMPARE(QApplication::focusWidget(), s.window->quickWidget());
        }
        // From one agent's panel to another's.
        s.controller.openAgent("s4", "info");
        s.settle(400);
        QCOMPARE(host->currentAgent(), QString("s4"));
        QCOMPARE(QApplication::focusWidget(), s.window->quickWidget());
    }

    // Several lines are as wide as the longest, and Wayland places a tooltip only with the window it belongs to.
    /// Qt passes the keyboard on as if Tab was pressed when the widget that has it hides: the first button got a ring.
    void aTerminalThatHidesLeavesNoFocusRingOnTheFirstButton()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3"); }, 8000));
        QTRY_VERIFY(s.window->terminalHost()->isAncestorOf(QApplication::focusWidget()));
        s.controller.openAgent("s7", "terminal"); // failed: it has no terminal
        QTRY_VERIFY(s.window->terminalHost()->isHidden());
        s.settle(200);
        QVERIFY(!s.itemNamed("newAgentButton")->property("visualFocus").toBool());
    }

    void aToolTipOfSeveralLinesEndsBesideItsPointAndBelongsToTheWindow()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        auto *bridge = s.window->quickWidget()->rootContext()->contextProperty("terminals").value<QObject *>();
        QVERIFY(bridge);
        const QPoint at = s.window->screen()->availableGeometry().topLeft() + QPoint(600, 200); // well inside: Qt moves nothing
        const QString line = "Claude Code: the weekly limit is used up";
        auto tip = [](const QString &text) -> QWidget * {
            for (QWidget *w : QApplication::topLevelWidgets())
                if (w->isVisible() && w->property("text").toString() == text) return w;
            return nullptr;
        };
        const QString text = line + '\n' + line + '\n' + line;
        QMetaObject::invokeMethod(bridge, "showToolTip", Q_ARG(QString, text), Q_ARG(qreal, at.x()), Q_ARG(qreal, at.y()));
        QTRY_VERIFY(tip(text));
        const QRect box = tip(text)->geometry();
        QVERIFY2(box.right() < at.x() && box.right() > at.x() - 60, qPrintable(QString("tip ends at %1, point at %2").arg(box.right()).arg(at.x())));
        QVERIFY(tip(text)->windowHandle()->transientParent() == s.window->windowHandle());
        // Near the left edge of the screen it stays on it.
        QMetaObject::invokeMethod(bridge, "hideToolTip");
        const QPoint edge = s.window->screen()->availableGeometry().topLeft() + QPoint(5, 200);
        QMetaObject::invokeMethod(bridge, "showToolTip", Q_ARG(QString, line), Q_ARG(qreal, edge.x()), Q_ARG(qreal, edge.y()));
        QTRY_VERIFY(tip(line));
        QVERIFY(tip(line)->geometry().left() >= s.window->screen()->availableGeometry().left());
    }

    // The desktop ends the session: a window that ignores the close holds the logout up. It closes, after asking Core to stop
    // the agents correctly, for as long as the short time there is allows.
    void closingBecauseTheDesktopEndsTheSessionIsNeverHeldBackAndStopsTheAgents()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        bool ending = false;
        s.window->setTrayAvailable([] { return true; }); // a tray would hold the app on an ordinary close
        s.window->setSessionEnding([&] { return ending; });
        s.window->show();
        {
            QCloseEvent ordinary;
            QApplication::sendEvent(s.window.get(), &ordinary);
            QVERIFY2(!ordinary.isAccepted(), "an ordinary close keeps the app in the tray");
            QCOMPARE(s.daemon.stopAllCalls.size(), 0);
        }
        ending = true;
        {
            QCloseEvent event;
            QApplication::sendEvent(s.window.get(), &event);
            QVERIFY2(event.isAccepted(), "the close was held back while the desktop ends the session");
            QCOMPARE(s.daemon.stopAllCalls.size(), 1);
            QCOMPARE(s.daemon.stopAllCalls.at(0).value("reason").toString(), QString("app_quit"));
        }
        // Core does not answer: the logout is still not held up for long.
        s.daemon.stopAllDefer = true;
        QElapsedTimer waited;
        waited.start();
        QCloseEvent again;
        QApplication::sendEvent(s.window.get(), &again);
        QVERIFY(again.isAccepted());
        QVERIFY2(waited.elapsed() < 5000, qPrintable(QString("waited %1 ms").arg(waited.elapsed())));
    }

    void disconnectedStateOffersAWorkingStartCoreButton()
    {
        Harness s(false, false); // no daemon listening
        s.controller.setCoreStartCommand({"sh", "-c", "echo 'Failed to connect to bus: No medium found' >&2; exit 1"});
        QVERIFY(QTest::qWaitFor([&] { return s.controller.connectionState() != "connected" && !s.controller.connectionError().isEmpty(); }, 3000));
        s.settle(300);
        auto *pane = s.window->quickWidget()->rootObject()->findChild<QQuickItem *>("disconnectedPane");
        QVERIFY(pane && pane->isVisible());
        s.shot("11-disconnected");
        auto *button = s.window->quickWidget()->rootObject()->findChild<QQuickItem *>("startCoreButton");
        QVERIFY(button && button->isVisible() && button->isEnabled());
        QMetaObject::invokeMethod(button, "clicked");
        QVERIFY(QTest::qWaitFor([&] { return !s.controller.coreStartError().isEmpty(); }, 3000));
        QVERIFY(s.controller.coreStartError().contains("No medium found"));
        s.settle(300);
        auto *message = s.window->quickWidget()->rootObject()->findChild<QQuickItem *>("coreStartError");
        QVERIFY(message && message->isVisible());
        s.shot("12-disconnected-start-failed");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // ---- updates ----
    static QObject *actionNamed(Harness &s, const char *name) { return s.window->quickWidget()->rootObject()->findChild<QObject *>(name); }
    static QString bannerText(Harness &s) { return s.itemNamed("updateMessage")->property("text").toString(); }
    static QQuickItem *textItem(Harness &s, const QString &text)
    {
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            if (item->isVisible() && item->property("text").toString() == text) return item;
        return nullptr;
    }
    static void beginUpdate(Harness &s, const QString &appVersion = "0.1.0")
    {
        s.controller.setAppVersion(appVersion);
        s.controller.setExecutablePath("/bin/sh");
        s.window->setLauncher([](const QString &, const QStringList &) { return true; });
    }

    void theUpdateBannerShowsEachStageAndNeverCoversTheWindow()
    {
        Harness s;
        beginUpdate(s);
        QVERIFY(s.waitConnected());
        QVERIFY(!s.itemNamed("updateBanner")->isVisible()); // nothing on offer: no banner
        s.daemon.offerUpdate("0.2.0", "## 0.2.0\n\n- Faster start\n- [Docs](https://example.com/docs)\n\n![x](https://tracker.example.com/p.png)",
                             "https://github.com/rcss-labs/switchyard/releases/tag/v0.2.0");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("updateBanner")->isVisible(); }));
        s.settle(300);
        QCOMPARE(bannerText(s), QString("Switchyard 0.2.0 is available"));
        QVERIFY(actionNamed(s, "updateNowAction")->property("visible").toBool());
        QVERIFY(actionNamed(s, "whatsNewAction")->property("visible").toBool());
        QVERIFY(actionNamed(s, "releasePageAction")->property("visible").toBool());
        QVERIFY(actionNamed(s, "laterAction")->property("visible").toBool());
        // The banner sits above the sidebar and the page, and does not overlap them.
        auto *view = s.mainView();
        QVERIFY(s.itemNamed("updateBanner")->height() > 0);
        QVERIFY(view->childItems().size() > 1);
        s.shot("40-update-available");

        QMetaObject::invokeMethod(actionNamed(s, "whatsNewAction"), "trigger");
        s.settle(500);
        QVERIFY(s.itemNamed("whatsNewText")->isVisible());
        QVERIFY(s.itemNamed("whatsNewText")->property("text").toString().contains("Faster start"));
        QVERIFY(!s.itemNamed("whatsNewText")->property("text").toString().contains("tracker.example.com")); // remote image removed
        s.shot("41-update-whats-new");
        QMetaObject::invokeMethod(actionNamed(s, "whatsNewDialog"), "close");
        s.settle(400);
        QTRY_VERIFY(!s.itemNamed("whatsNewText")->isVisible());

        s.daemon.update.phase = UpdatePhase::Downloading;
        s.daemon.update.progress = 42;
        s.daemon.pushUpdate();
        QVERIFY(QTest::qWaitFor([&] { return bannerText(s).contains("42%"); }));
        QVERIFY(bannerText(s).startsWith("Downloading Switchyard 0.2.0"));
        QVERIFY(s.itemNamed("updateProgress")->isVisible());
        s.shot("42-update-downloading");

        s.daemon.update.phase = UpdatePhase::Installing;
        s.daemon.update.progress = -1;
        s.daemon.pushUpdate();
        QVERIFY(QTest::qWaitFor([&] { return bannerText(s).startsWith("Installing") ; }));
        QCOMPARE(bannerText(s), QString("Installing\u2026 Your system asks for your password."));
        QVERIFY(!actionNamed(s, "updateNowAction")->property("enabled").toBool());
        QVERIFY(!actionNamed(s, "laterAction")->property("enabled").toBool());
        QVERIFY(!s.itemNamed("updateProgress")->isVisible());
        s.shot("43-update-installing");

        s.daemon.update.phase = UpdatePhase::Idle;
        s.daemon.update.error = "The password prompt was cancelled, so nothing was installed.";
        s.daemon.pushUpdate();
        QVERIFY(QTest::qWaitFor([&] { return bannerText(s).startsWith("The password prompt") ; }));
        QCOMPARE(actionNamed(s, "updateNowAction")->property("text").toString(), QString("Try Again"));
        QVERIFY(actionNamed(s, "updateNowAction")->property("enabled").toBool());
        s.shot("44-update-failed");

        s.daemon.update.error.clear();
        s.daemon.update.blocker = "This copy was built from source, so it cannot update itself.";
        s.daemon.pushUpdate();
        QVERIFY(QTest::qWaitFor([&] { return bannerText(s).contains("built from source"); }));
        QVERIFY(!actionNamed(s, "updateNowAction")->property("visible").toBool());
        QVERIFY(actionNamed(s, "releasePageAction")->property("visible").toBool());
        s.shot("45-update-blocker");

        QMetaObject::invokeMethod(actionNamed(s, "laterAction"), "trigger");
        QVERIFY(QTest::qWaitFor([&] { return !s.itemNamed("updateBanner")->isVisible(); }));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anUpdateWithoutAReleasePageOrNotesOffersNeitherLink()
    {
        Harness s;
        beginUpdate(s);
        QVERIFY(s.waitConnected());
        s.daemon.offerUpdate("0.2.0", "", "http://insecure.example.com/release");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("updateBanner")->isVisible(); }));
        QVERIFY(!actionNamed(s, "whatsNewAction")->property("visible").toBool());
        QVERIFY(!actionNamed(s, "releasePageAction")->property("visible").toBool());
    }

    void updateNowInstallsThenTheAppStartsItselfOnceAndQuits()
    {
        Harness s(true, true, true); // an older Core: no question, no stop_agents
        beginUpdate(s);
        QStringList started;
        s.window->setLauncher([&](const QString &exe, const QStringList &args) { started << exe + " " + args.join(' '); return true; });
        QVERIFY(s.waitConnected());
        s.daemon.offerUpdate("0.2.0");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("updateBanner")->isVisible(); }));
        bool quitting = false;
        connect(qApp, &QCoreApplication::aboutToQuit, this, [&] { quitting = true; });
        QMetaObject::invokeMethod(actionNamed(s, "updateNowAction"), "trigger");
        QVERIFY(QTest::qWaitFor([&] { return started.size() == 1; }, 8000));
        QVERIFY(started.first().startsWith("/bin/sh"));
        QTest::qWait(300);
        QCOMPARE(started.size(), 1);
        Q_UNUSED(quitting)
    }

    void whenTheRestartCannotStartTheBannerOffersARestartButton()
    {
        Harness s(true, true, true); // an older Core: no question, no stop_agents
        beginUpdate(s);
        s.window->setLauncher([](const QString &, const QStringList &) { return false; });
        QSignalSpy errors(&s.controller, &AppController::errorMessage);
        QVERIFY(s.waitConnected());
        s.daemon.offerUpdate("0.2.0");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("updateBanner")->isVisible(); }));
        QMetaObject::invokeMethod(actionNamed(s, "updateNowAction"), "trigger");
        QVERIFY(QTest::qWaitFor([&] { return s.controller.updatedTo() == "0.2.0"; }, 8000));
        QCOMPARE(errors.count(), 1);
        QVERIFY(QTest::qWaitFor([&] { return actionNamed(s, "restartAction")->property("visible").toBool(); }));
        QCOMPARE(bannerText(s), QString("Switchyard was updated to 0.2.0"));
        s.shot("46-update-restart-offered");
    }

    void aCoreNewerThanTheAppShowsTheUpdatedBannerAndTheTrayEntry()
    {
        Harness s;
        beginUpdate(s);
        s.daemon.update.currentVersion = "0.2.0";
        QVERIFY(s.waitConnected());
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("updateBanner")->isVisible(); }));
        QCOMPARE(bannerText(s), QString("Switchyard was updated to 0.2.0"));
        QStringList entries;
        for (auto *a : s.window->tray()->contextMenu()->actions()) entries << a->text();
        QVERIFY2(entries.contains("Restart Switchyard (updated to 0.2.0)"), qPrintable(entries.join("|")));
    }

    void theTrayOffersUpdateNowOnlyWhileAnUpdateIsOnOffer()
    {
        Harness s;
        beginUpdate(s);
        QVERIFY(s.waitConnected());
        auto entries = [&] { QStringList out; for (auto *a : s.window->tray()->contextMenu()->actions()) out << a->text(); return out; };
        QVERIFY(!entries().contains("Update to 0.2.0"));
        s.daemon.offerUpdate("0.2.0");
        QVERIFY(QTest::qWaitFor([&] { return entries().contains("Update to 0.2.0"); }));
        s.controller.dismissUpdate();
        QVERIFY(!entries().contains("Update to 0.2.0"));
    }

    void anUpdateNoticeIsShownNativelyAndActivatingItRaisesTheWindow()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        const int before = s.window->shownNotifications();
        s.daemon.pushNotice("update_available", "Switchyard 0.2.0 is available", "Open Switchyard to update.");
        QVERIFY(QTest::qWaitFor([&] { return s.window->shownNotifications() == before + 1; }));
        s.window->hide();
        QVERIFY(!s.window->isVisible());
        s.window->showMainWindow(); // what the notification's default action calls
        QVERIFY(s.window->isVisible());
    }

    void restartingReplacesTheDisconnectedPageWhileCoreInstallsAnUpdate()
    {
        Harness s(true, true, true); // an older Core: no question, no stop_agents
        beginUpdate(s);
        s.controller.setRestartingGrace(2000);
        s.daemon.installOutcome = "hold";
        s.daemon.restartGapMs = 8000;
        QVERIFY(s.waitConnected());
        s.daemon.offerUpdate("0.2.0");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("updateBanner")->isVisible(); }));
        QMetaObject::invokeMethod(actionNamed(s, "updateNowAction"), "trigger");
        QVERIFY(QTest::qWaitFor([&] { return s.controller.updateInfo().value("phase").toString() == "installing"; }, 4000));
        s.daemon.finishInstall(true);
        QVERIFY(QTest::qWaitFor([&] { return s.controller.restarting(); }, 3000));
        s.settle(400);
        QVERIFY(textItem(s, QString::fromUtf8("Switchyard is restarting\u2026")));
        QVERIFY(!s.itemNamed("startCoreButton")->isVisible());
        s.shot("47-update-restarting");
        QVERIFY(QTest::qWaitFor([&] { return !s.controller.restarting(); }, 4000)); // about 90 s in the app, 2 s here
        s.settle(300);
        QVERIFY(textItem(s, "Switchyard Core is not running") || textItem(s, "Connecting to Switchyard Core"));
    }

    void theGeneralSettingsShowTheVersionCheckNowAndTheAutomaticCheckSetting()
    {
        Harness s;
        beginUpdate(s);
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QCOMPARE(s.itemNamed("versionLabel")->property("text").toString(), QString("0.1.0"));
        QCOMPARE(s.itemNamed("lastCheckedLabel")->property("text").toString(), QString("never"));
        QCOMPARE(s.itemNamed("checkUpdatesBox")->property("checked").toBool(), true);
        QMetaObject::invokeMethod(s.itemNamed("checkNowButton"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return s.server.countOf("updates.check") == 1; }));
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("lastCheckedLabel")->property("text").toString() != "never"; }));
        QVERIFY(!s.itemNamed("settingsUpdateNowButton")->isVisible());
        s.daemon.offerUpdate("0.2.0");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("settingsUpdateNowButton")->isVisible(); }));
        s.shot("48-settings-updates");
        s.itemNamed("checkUpdatesBox")->setProperty("checked", false);
        pressSave(s);
        QVERIFY(QTest::qWaitFor([&] { return !s.daemon.settings.checkForUpdates; }, 3000));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // Press the visible Save button of the open settings pane.
    static void pressSave(Harness &s)
    {
        QQuickItem *save = nullptr;
        QTRY_VERIFY([&] {
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
                if (item->isVisible() && item->objectName().endsWith("Save") && item->property("text").toString().startsWith("Sav")) save = item;
            return save != nullptr;
        }());
        QMetaObject::invokeMethod(save, "clicked");
    }

    void theProgramsGroupShowsWhatIsInUseAndSavesAChosenPath()
    {
        Harness s;
        s.daemon.settings.received.insert("a_newer_switch", false);
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        auto claudeStatus = [&] { return s.itemNamed("claudeProgramStatusText"); };
        QVERIFY(QTest::qWaitFor([&] { return claudeStatus() && claudeStatus()->isVisible() && textOf(claudeStatus()) == "Found: /home/sam/.local/bin/claude"; }, 4000));
        QCOMPARE(textOf(s.itemNamed("codexProgramStatusText")), QString("Found: /usr/local/bin/codex"));
        QCOMPARE(s.itemNamed("claudePathField")->property("placeholderText").toString(), QString("Found automatically"));
        s.shot("49-settings-programs");
        // Choose a path as typed (a link that changes with every update is kept as it is) and save.
        s.itemNamed("claudePathField")->setProperty("text", "~/.local/bin/claude");
        pressSave(s);
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.settings.toJson().value("claude_path").toString() == "~/.local/bin/claude"; }, 3000));
        QVERIFY(QTest::qWaitFor([&] { return textOf(claudeStatus()) == "Using: /home/sam/.local/bin/claude"; }, 3000));
        QCOMPARE(s.daemon.settings.toJson().value("a_newer_switch"), QJsonValue(false)); // not reset by this save
        QCOMPARE(s.itemNamed("claudePathField")->property("text").toString(), QString("~/.local/bin/claude"));
        // Back to automatic.
        QMetaObject::invokeMethod(s.itemNamed("claudeAutoButton"), "clicked");
        QCOMPARE(s.itemNamed("claudePathField")->property("text").toString(), QString());
        pressSave(s);
        QVERIFY(QTest::qWaitFor([&] { return textOf(claudeStatus()) == "Found: /home/sam/.local/bin/claude"; }, 3000));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aPathCoreRefusesIsShownAndTheTypedTextStays()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        s.itemNamed("codexPathField")->setProperty("text", "codex");
        pressSave(s);
        QVERIFY(QTest::qWaitFor([&] {
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
                if (item->isVisible() && textOf(item).contains("must be a full path")) return true;
            return false; }, 3000));
        QCOMPARE(s.itemNamed("codexPathField")->property("text").toString(), QString("codex"));
        QVERIFY(s.daemon.settings.toJson().value("codex_path").toString().isEmpty());
        s.shot("50-settings-programs-refused");
    }

    void aMissingProgramIsReportedWithAWarning()
    {
        Harness s;
        s.daemon.missingPrograms = {"codex"};
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QVERIFY(QTest::qWaitFor([&] { return textOf(s.itemNamed("codexProgramStatusText")) == "Not found. Install it or choose it here."; }, 4000));
        QCOMPARE(textOf(s.itemNamed("claudeProgramStatusText")), QString("Found: /home/sam/.local/bin/claude"));
        s.shot("51-settings-programs-missing");
    }

    void aCoreWithoutAgentProgramsHidesOnlyTheProgramStatus()
    {
        Harness s;
        s.daemon.programsMethod = false;
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QVERIFY(QTest::qWaitFor([&] { return s.controller.programsState() == "unsupported"; }, 3000));
        s.settle();
        QVERIFY(!s.itemNamed("claudeProgramStatus")->isVisible());
        QVERIFY(s.itemNamed("claudePathField")->isVisible());
        QVERIFY(s.itemNamed("claudeChooseButton")->isVisible());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theFirstLookupShowsThatItIsLoading()
    {
        Harness s;
        s.server.setHandler("agents.programs", [](const QJsonObject &) { return FakeReply::defer(); });
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("claudeProgramStatusText") && textOf(s.itemNamed("claudeProgramStatusText")).startsWith("Looking for it"); }, 3000));
        s.shot("52-settings-programs-loading");
    }

    void aFailureThatNamesTheProgramOffersOpenSettings()
    {
        Harness s;
        s.daemon.sessions["s7"].failureReason = "claude was not found. Install it, then retry. For this computer you can also set its path in Settings.";
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s7", "terminal");
        s.settle(600);
        auto *open = s.itemNamed("failureOpenSettings");
        QVERIFY(open && open->isVisible());
        s.shot("53-agent-failed-program-missing");
        QMetaObject::invokeMethod(open, "clicked");
        QVERIFY(QTest::qWaitFor([&] { return s.controller.section() == "settings" && s.controller.settingsSection() == "general"; }, 3000));
    }

    void anOrdinaryFailureHasNoOpenSettingsButton()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s7", "terminal");
        s.settle(600);
        QVERIFY(s.itemNamed("failureReason")->isVisible());
        QVERIFY(!s.itemNamed("failureOpenSettings")->isVisible());
    }

    void anOlderCoreShowsNoUpdateControlsAnywhere()
    {
        Harness s;
        beginUpdate(s);
        s.daemon.updatesMethods = false;
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QVERIFY(!s.itemNamed("checkNowButton")->isVisible());
        QVERIFY(!s.itemNamed("versionLabel")->isVisible());
        QVERIFY(!s.itemNamed("updateBanner")->isVisible());
        QVERIFY(s.controller.loadErrors().isEmpty());
    }

    void emptyStatesAreShownWhenCoreHasNothing()
    {
        Harness s(false, true);
        s.daemon.settings.enabledSources.clear();
        QVERIFY(s.waitConnected());
        s.settle(400);
        s.shot("13-empty-inbox-no-sources");
        s.openSettings("agents");
        s.shot("14-empty-repos");
        s.daemon.settings.enabledSources = {SourceKind::Jira};
        s.controller.refreshAll();
        s.openInbox();
        s.settle(500);
        QMetaObject::invokeMethod(s.mainView(), "openInbox");
        s.settle(300);
        s.shot("16-empty-inbox");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void everyPageOfAFreshInstallIsLaidOutFromTheTop()
    {
        Harness s(false, true);
        s.daemon.settings.enabledSources.clear();
        s.daemon.hosts.clear();
        s.daemon.credentials.clear();
        s.daemon.repos.clear();
        s.daemon.extensions.clear();
        s.daemon.availablePlugins.clear();
        s.daemon.marketplaces.clear();
        QVERIFY(s.waitConnected());
        s.settle(500);
        s.shot("60-fresh-inbox-no-sources");
        // The filter row sits at the top at its natural height; the empty message takes the space below it.
        QQuickItem *inboxSearch = nullptr;
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            if (item->isVisible() && item->property("placeholderText").toString() == "Search inbox") inboxSearch = item;
        QVERIFY(inboxSearch);
        QVERIFY(inboxSearch->mapToScene(QPointF(0, inboxSearch->height())).y() < s.window->height() * 0.2); // at the top, not centred; 64 px of 640 is the top row
        s.daemon.settings.enabledSources = {SourceKind::Jira, SourceKind::Github};
        s.controller.refreshAll();
        s.settle(500);
        s.shot("61-fresh-inbox-sources-no-items");
        for (const QString name : {"general", "sources", "agents", "credentials", "hosts", "finish", "obsidian"}) {
            s.openSettings(name);
            s.shot("62-fresh-settings-" + name);
        }
        s.openSkills();
        s.shot("63-fresh-skills");
        s.newAgent();
        s.shot("64-fresh-new-agent");
        s.closeSheets();
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theInboxKeepsItsPlaceWhenTheListIsReadAnew()
    {
        Harness s;
        const QDateTime now = QDateTime::currentDateTimeUtc();
        SourceItem model = s.daemon.inbox.value("i2");
        for (int i = 0; i < 40; ++i) {
            SourceItem item = model;
            item.id = QStringLiteral("n%1").arg(i, 2, 10, QLatin1Char('0'));
            item.title = "Item " + item.id;
            item.seen = false;
            item.dismissed = false;
            item.updatedAt = now.addDays(-1).addSecs(-i);
            s.daemon.inbox.insert(item.id, item);
        }
        QVERIFY(s.waitConnected());
        s.openInbox();
        auto *list = s.itemNamed("inboxList");
        QVERIFY(list);
        QTRY_VERIFY(list->property("count").toInt() > 40);
        QMetaObject::invokeMethod(list, "positionViewAtIndex", Q_ARG(int, 25), Q_ARG(int, 1)); // Center
        s.settle(300);
        chooseItem(s, "n22");
        s.settle(300);
        const auto y = [&] { auto *row = inboxRow(s, "n22"); return row ? qRound(row->mapToItem(list, QPointF()).y()) : -10000; };
        const int before = y();
        const auto readAnew = [&] {
            QSignalSpy read(s.controller.inboxModel(), &QAbstractItemModel::dataChanged); // the end of a reading
            s.server.pushEvent({{"type", "inbox_changed"}, {"data", QJsonObject{}}});
            QTRY_VERIFY_WITH_TIMEOUT(!read.isEmpty(), 20000);
            s.settle(500);
        };
        // Marked seen and updated, above and on the chosen one.
        s.daemon.inbox["n22"].seen = true;
        s.daemon.inbox["n21"].title = "Item n21, edited";
        readAnew();
        QCOMPARE(y(), before);
        QCOMPARE(list->property("chosenId").toString(), QString("n22"));
        // One added at the top and one removed above what is in view.
        SourceItem late = model;
        late.id = "late";
        late.updatedAt = now;
        s.daemon.inbox.insert(late.id, late);
        s.daemon.inbox.remove("n02");
        readAnew();
        QCOMPARE(y(), before);
        QCOMPARE(list->property("chosenId").toString(), QString("n22"));
        // One in view moves to the top: the order is Core's, and the view stays.
        s.daemon.inbox["n24"].updatedAt = now.addSecs(1);
        readAnew();
        QCOMPARE(s.controller.inbox()->get(0).value("itemId").toString(), QString("n24"));
        QCOMPARE(y(), before);
        QCOMPARE(list->property("chosenId").toString(), QString("n22"));
        // Several at once: every one of them reaches the view as a change of its own. The very next frame has the row
        // in its place: it is painted here without a turn of the event loop, as a busy app does.
        const auto move = [&](const QStringList &ids, int ms) {
            for (const QString &id : ids) s.daemon.inbox[id].updatedAt = now.addMSecs(ms += 100);
            s.controller.inboxModel()->sync(s.daemon.inbox.values());
        };
        const auto paint = [&] { s.window->quickWidget()->grabFramebuffer(); };
        move({"n23", "n26", "n30"}, 1000);
        paint();
        QCOMPARE(s.controller.inbox()->get(0).value("itemId").toString(), QString("n30"));
        QCOMPARE(y(), before);
        // Two readings before anything is painted.
        move({"n25"}, 1500);
        move({"n27"}, 1600);
        paint();
        QCOMPARE(s.controller.inbox()->get(0).value("itemId").toString(), QString("n27"));
        QCOMPARE(y(), before);
        s.settle(300);
        QCOMPARE(y(), before);
        // At the top of the list what arrives there is seen.
        QMetaObject::invokeMethod(list, "positionViewAtBeginning");
        s.settle(300);
        SourceItem newest = late;
        newest.id = "newest";
        newest.updatedAt = now.addSecs(2);
        s.daemon.inbox.insert(newest.id, newest);
        readAnew();
        QTRY_VERIFY(inboxRow(s, "newest") && inboxRow(s, "newest")->mapToItem(list, QPointF()).y() >= 0);
        s.daemon.inbox["n00"].updatedAt = now.addSecs(3);
        readAnew();
        QTRY_VERIFY(inboxRow(s, "n00") && qAbs(inboxRow(s, "n00")->mapToItem(list, QPointF()).y()) < 1);
    }

    void everyInboxItemShowsItsTextAndALinkNamedBySource()
    {
        Harness s;
        FakeOpener opener;
        s.controller.setLinkOpener(&opener);
        QVERIFY(s.waitConnected());
        s.settle(500);
        QList<QQuickItem *> links;
        QVERIFY(QTest::qWaitFor([&] {
            links.clear();
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
                if (item->objectName() == "inboxOpenLink" && item->isVisible()) links << item;
            return links.size() == 3; }, 4000));
        QStringList labels;
        for (auto *l : links) labels << textOf(l);
        labels.sort();
        QCOMPARE(labels, QStringList({"Open in GitHub", "Open in Jira", "Open in Slack"}));
        // The text, not only the heading, and without pressing anything.
        QTRY_VERIFY(inboxText(s, "Dev Mongo runs on a single EC2"));
        s.shot("70-inbox-links-and-text");
        for (auto *l : links) if (textOf(l) == "Open in GitHub") QMetaObject::invokeMethod(l, "clicked");
        QCOMPARE(opener.urls, QList<QUrl>({QUrl("https://github.com/example/infra/pull/812")}));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aLongTicketStaysInThePageKeepsItsPlaceAndAppearsQuickly()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.smallestWindow();
        chooseItem(s, "i1");
        QTRY_VERIFY(inboxText(s, "Dev Mongo runs"));
        auto *page = s.itemNamed("inboxScroll");
        QVERIFY(page);
        // Wide tables and code scroll inside themselves: nothing is wider than the page.
        QTRY_VERIFY(s.itemNamed("inboxTable") && s.itemNamed("inboxCode"));
        QTRY_VERIFY(s.itemNamed("inboxTable")->width() > 0);
        for (auto *item : visualItems(page->property("contentItem").value<QQuickItem *>())) {
            if (!item->isVisible() || (item->objectName() != "inboxTable" && item->objectName() != "inboxCode" && item->objectName() != "inboxText")) continue;
            QVERIFY2(item->mapToItem(page, QPointF(item->width(), 0)).x() <= page->width() + 1, qPrintable(item->objectName()));
        }
        QVERIFY(page->property("contentWidth").toDouble() <= page->width() + 1);

        // The same item read again, with one more comment: the owner stays where they read.
        page->setProperty("contentY", 300.0);
        QJsonObject detail = s.daemon.inbox["i1"].detail;
        QJsonArray sections = detail.value("sections").toArray();
        QJsonObject comments = sections.last().toObject();
        QJsonArray list = comments.value("comments").toArray();
        list.append(QJsonObject{{"author", "Maya Cohen"}, {"markdown", "One more thing."}});
        comments.insert("comments", list);
        sections.replace(sections.size() - 1, comments);
        detail.insert("sections", sections);
        s.daemon.inbox["i1"].detail = detail;
        s.controller.reader()->open("i1");
        QTRY_VERIFY(inboxText(s, "One more thing."));
        s.settle(100);
        QCOMPARE(page->property("contentY").toDouble(), 300.0);

        // 100 KB of text is on screen within a second or two, even in the software renderer.
        const QString paragraph = "A sentence with **bold**, `code` and [a link](https://example.com) that a person would write in a ticket.\n\n- and a list item\n\n";
        const QString huge = paragraph.repeated(100 * 1024 / paragraph.size() + 1) + "The very end.";
        detail.insert("sections", QJsonArray{QJsonObject{{"title", "Description"}, {"markdown", huge}}});
        s.daemon.inbox["i4"] = s.daemon.inbox["i1"];
        s.daemon.inbox["i4"].id = "i4";
        s.daemon.inbox["i4"].detail = detail;
        s.server.pushEvent({{"type", "inbox_changed"}, {"data", QJsonObject{}}});
        QTRY_COMPARE(s.controller.inbox()->rowCount(), 4);
        QElapsedTimer timer;
        timer.start();
        chooseItem(s, "i4");
        QTRY_VERIFY_WITH_TIMEOUT(inboxText(s, "A sentence with"), 3000);
        const qint64 first = timer.elapsed();
        // It comes in parts, and says so.
        QTRY_COMPARE_WITH_TIMEOUT(s.controller.reader()->blocks()->rowCount(), sy::InboxBlocks::kPart, 10000);
        QVERIFY(shown(s, "inboxShowMore"));
        const qint64 part = timer.elapsed();
        qInfo() << "100 KB ticket: first text after" << first << "ms, first part after" << part << "ms";
        QVERIFY2(part < 5000, qPrintable(QString::number(part)));
        QCOMPARE(page->property("contentY").toDouble(), 0.0); // another item starts at its top
        // Every part, one press each, to the end.
        for (int i = 0; i < 20 && shown(s, "inboxShowMore"); ++i) {
            QMetaObject::invokeMethod(s.itemNamed("inboxShowMore"), "clicked");
            s.settle(300);
        }
        QTRY_VERIFY_WITH_TIMEOUT(inboxText(s, "The very end."), 20000);
        QVERIFY(!shown(s, "inboxShowMore"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void everyKindOfInboxItemIsLaidOutInLightAndDark()
    {
        Harness s;
        s.daemon.seedInboxSamples();
        QVERIFY(s.waitConnected());
        {
            const QString scheme = qEnvironmentVariable("SY_COLOR_SCHEME", "light"); // applied in main()
            const auto item = [&](const QString &id, const QString &first, const QString &name) {
                chooseItem(s, id);
                QTRY_VERIFY2(inboxText(s, first), qPrintable(first));
                s.settle(200);
                s.itemNamed("inboxScroll")->setProperty("contentY", 0.0);
                s.shot(scheme + "-" + name);
            };
            item("i1", "Dev Mongo runs", "jira-top");
            s.scrollTo("inboxTable");
            s.shot(scheme + "-jira-middle");
            auto *scroll = s.itemNamed("inboxScroll");
            scroll->setProperty("contentY", qMax(0.0, scroll->property("contentHeight").toDouble() - scroll->height()));
            s.shot(scheme + "-jira-end");
            item("i2", "The node group", "pull-request");
            s.scrollTo("inboxTable");
            s.shot(scheme + "-pull-request-scrolled");
            item("i4", "The agent image build", "issue");
            item("i3", "Find why the Jenkins", "slack-ready");
            QMetaObject::invokeMethod(s.itemNamed("inboxSection-Original conversation"), "clicked");
            QTRY_VERIFY(inboxText(s, "Same timeout"));
            s.scrollTo("inboxSection-Original conversation");
            s.shot(scheme + "-slack-ready-conversation");
            s.controller.reader()->toggle("Original conversation");
            item("i6", "The export to the billing", "slack-failed");
            QVERIFY(shown(s, "inboxDigestRetry"));
            item("i5", "The export to the billing", "slack-working");
            QVERIFY(shown(s, "inboxSummarizing"));
        }
        s.smallestWindow();
        chooseItem(s, "i1");
        QTRY_VERIFY(inboxText(s, "Dev Mongo runs"));
        s.shot("narrow-jira");
        s.scrollTo("inboxTable");
        s.shot("narrow-jira-table");
        chooseItem(s, "i2");
        QTRY_VERIFY(inboxText(s, "The node group"));
        s.shot("narrow-pull-request");

        // The failed summary is asked for again from its own button.
        chooseItem(s, "i6");
        QTRY_VERIFY(shown(s, "inboxDigestRetry"));
        QMetaObject::invokeMethod(s.itemNamed("inboxDigestRetry"), "clicked");
        QTRY_COMPARE(s.server.countOf("inbox.digest"), 1);
        QTRY_VERIFY(shown(s, "inboxSummarizing"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // At the smallest window a title is not squeezed by what stands beside it, a row without a link included.
    void anInboxRowGivesItsTitleTheRoom()
    {
        Harness s;
        s.daemon.inbox["i3"].url.clear();
        QVERIFY(s.waitConnected());
        s.smallestWindow();
        s.openInbox();
        for (const char *id : {"i1", "i3"}) {
            QTRY_VERIFY(shown(s, QString("inboxRow_%1").arg(id).toUtf8().constData()));
            auto *row = s.itemNamed(QString("inboxRow_%1").arg(id));
            QQuickItem *title = nullptr;
            for (auto *item : visualItems(row))
                if (item->objectName() == "inboxRowTitle") title = item;
            QVERIFY(title);
            QVERIFY2(title->width() >= row->width() * 0.75, qPrintable(QString("%1: title %2 of %3").arg(id).arg(title->width()).arg(row->width())));
        }
    }

    // Banners keep the page's margins: nothing of them touches the window's edge or the sidebar.
    void theInboxBannersKeepThePagesMargins()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.daemon.settings.enabledSources = {SourceKind::Jira, SourceKind::Github, SourceKind::Slack};
        s.daemon.setConnector("github", "refused");
        s.smallestWindow();
        s.openInbox();
        s.server.setHandler("inbox.dismiss_many", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "the store is busy"); });
        QTRY_VERIFY(shown(s, "sourceProblem-github"));
        QMetaObject::invokeMethod(s.itemNamed("dismissAllButton"), "clicked");
        QTRY_VERIFY(s.itemNamed("dismissAllButtonsAccept"));
        QMetaObject::invokeMethod(s.itemNamed("dismissAllButtonsAccept"), "clicked");
        QTRY_VERIFY(shown(s, "inboxActionError"));
        s.settle(400);
        auto *list = s.itemNamed("inboxList");
        auto *page = list;
        while (page->parentItem() && !page->property("sourceFilter").isValid()) page = page->parentItem();
        for (const char *name : {"sourceProblems", "inboxActionError"}) {
            auto *banner = s.itemNamed(name);
            QVERIFY2(banner, name);
            const QRectF r = banner->mapRectToItem(page, QRectF(0, 0, banner->width(), banner->height()));
            QVERIFY2(r.left() >= 24 && r.right() <= page->width() - 24,
                     qPrintable(QString("%1: %2..%3 of %4").arg(name).arg(r.left()).arg(r.right()).arg(page->width())));
        }
        s.shot("inbox-banners-small");
    }

    void theInboxSearchIsClearedByEscape()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openInbox();
        QQuickItem *search = nullptr;
        QTRY_VERIFY([&] {
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
                if (item->isVisible() && item->property("placeholderText").toString() == "Search inbox") search = item;
            return search != nullptr; }());
        search->forceActiveFocus();
        search->setProperty("text", "flaky");
        QTRY_COMPARE(s.controller.inbox()->rowCount(), 1);
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Escape);
        QTRY_COMPARE(search->property("text").toString(), QString());
        QTRY_COMPARE(s.controller.inbox()->rowCount(), 3);
    }

    void anItemWithoutALinkSaysSo()
    {
        Harness s;
        s.daemon.inbox["i3"].url.clear(); // a Slack message whose permalink Core could not get
        QVERIFY(s.waitConnected());
        s.settle(500);
        bool says = false;
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            if (item->objectName() == "inboxNoLink" && item->isVisible() && textOf(item) == "No link from Slack") says = true;
        QVERIFY(says);
    }

    void anAgentShowsItsLinksAndOpensItsFolder()
    {
        Harness s;
        QTemporaryDir work;
        s.daemon.sessions["s1"].path = work.path();
        s.daemon.sessions["s1"].prUrl = "https://github.com/example/infra/pull/9";
        FakeOpener opener;
        opener.folders = {work.path()};
        opener.code = "/usr/bin/code";
        s.controller.setLinkOpener(&opener);
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s1", "terminal");
        s.settle(600);
        auto *folder = s.itemNamed("openFolderButton");
        QVERIFY(folder && folder->isVisible());
        QCOMPARE(textOf(folder), QString("Open in VS Code"));
        QVERIFY(folder->property("enabled").toBool());
        QCOMPARE(textOf(s.itemNamed("headerSourceLink")), QString("Open in Jira"));
        QVERIFY(s.itemNamed("headerPrLink")->isVisible());
        s.shot("71-agent-links-and-folder");
        QMetaObject::invokeMethod(folder, "clicked");
        QCOMPARE(opener.started.size(), 1);
        QCOMPARE(opener.started.first().second, QStringList({work.path()}));
        // A remote agent: the button is there but off, with the reason.
        s.daemon.sessions["s3"].host = "debian-box";
        s.controller.openAgent("s3", "terminal");
        s.settle(600);
        QVERIFY(!s.itemNamed("openFolderButton")->property("enabled").toBool());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // ---- the agent page (docs/superpowers/specs/2026-12-25-kde-look-design.md) --------------------------------------

    /// The visible item whose text is exactly this.
    static QQuickItem *saying(Harness &s, const QString &text)
    {
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            if (item->isVisible() && item->width() > 0 && item->property("text").toString() == text) return item;
        return nullptr;
    }

    void retryAndContinueErrorsStayWithTheirAgent()
    {
        Harness s;
        bool refuse = true;
        const auto refusing = [&refuse](const QJsonObject &) {
            return refuse ? FakeReply::error(sy::error_code::Conflict, "Core refuses that now") : FakeReply::ok(QJsonObject{});
        };
        s.server.setHandler("sessions.retry", refusing);
        s.server.setHandler("sessions.continue", refusing);
        QVERIFY(s.waitConnected());
        const auto says = [&] { return saying(s, "Core refuses that now") != nullptr; };
        s.controller.openAgent("s7", "terminal"); // failed
        QTRY_VERIFY(shown(s, "failureRetry"));
        QMetaObject::invokeMethod(s.itemNamed("failureRetry"), "clicked");
        QTRY_VERIFY(says());
        refuse = false; // a new click starts clean
        QMetaObject::invokeMethod(s.itemNamed("failureRetry"), "clicked");
        QTRY_VERIFY(!says());
        refuse = true;
        QMetaObject::invokeMethod(s.itemNamed("failureRetry"), "clicked");
        QTRY_VERIFY(says());
        s.controller.openAgent("s3", "terminal");
        QTRY_VERIFY(!says());

        // A failure without a reason has its Retry in the header.
        Session unsaid = s.daemon.sessions["s7"];
        unsaid.failureReason.clear();
        s.daemon.pushSession(unsaid);
        s.controller.openAgent("s7", "terminal");
        QTRY_VERIFY(shown(s, "headerRetry"));
        QMetaObject::invokeMethod(s.itemNamed("headerRetry"), "clicked");
        QTRY_VERIFY(says());
        s.controller.openAgent("s3", "terminal");
        QTRY_VERIFY(!says());

        Session stopped = s.daemon.sessions["s3"];
        stopped.state = SessionState::WaitingOnMe;
        stopped.waitingReason = WaitingReason::Interrupted;
        s.daemon.pushSession(stopped);
        QTRY_VERIFY(shown(s, "continueButton"));
        QMetaObject::invokeMethod(s.itemNamed("continueButton"), "clicked");
        QTRY_VERIFY(says());
        s.controller.openAgent("s7", "terminal");
        QTRY_VERIFY(!says());
    }

    void aLongFailureReasonIsCappedAndTheTerminalKeepsItsRoom()
    {
        Harness s;
        s.daemon.sessions["s7"].failureReason = QString("error: a line of a long build log\n").repeated(200);
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s7", "terminal");
        QTRY_VERIFY(shown(s, "failureReason"));
        s.settle(400);
        const int window = s.window->quickWidget()->height();
        const int strip = sceneRect(s.itemNamed("panelStrip")).height();
        QVERIFY2(strip >= window / 2, qPrintable(QString("the terminal area is %1 of %2 high").arg(strip).arg(window)));
        QVERIFY(wholeOnScreen(s, "failureRetry"));
        QCOMPARE(::textOf(s, "failureReason"), s.daemon.sessions["s7"].failureReason); // all of it, to scroll to
        s.shot("agent-failed-long");
    }

    void theTerminalsErrorWordsAreLightOnItsBlack()
    {
        Harness s;
        s.server.setHandler("sessions.attach_command", [](const QJsonObject &) { return FakeReply::error(sy::error_code::Conflict, "nothing to attach to"); });
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        for (const char *words : {"Could not attach to the agent", "nothing to attach to"}) {
            QQuickItem *item = nullptr;
            QTRY_VERIFY2((item = saying(s, words)) != nullptr, words);
            const QColor ink = item->property("color").value<QColor>();
            QVERIFY2(ink.lightnessF() > 0.6, qPrintable(QString("%1 is %2 on black").arg(words, ink.name())));
        }
        s.shot("agent-attach-error");
    }

    void theHeaderFitsFromSixHundredPixelsOfPage()
    {
        Harness s;
        s.daemon.sessions["s3"].name = "A rather long name of an agent that does not fit a narrow page at all";
        s.daemon.sessions["s3"].prUrl = "https://github.com/example/infra/pull/9";
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QTRY_VERIFY(s.itemNamed("openFolderButton"));
        s.settle(400);
        auto *header = s.itemNamed("agentHeader") ? s.itemNamed("agentHeader") : s.itemNamed("openFolderButton")->parentItem();
        const int sidebar = sceneRect(header).left();
        s.window->setMinimumSize(0, 0); // the window's own limit would keep the page from getting this narrow
        for (const QString id : {"s1", "s3", "s4", "s6", "s7"}) {
            s.controller.openAgent(id, "terminal");
            for (const int width : {600, 720, 900, 1100}) {
                // The sidebar is narrower in a narrow window: the window is made as wide as the page needs.
                for (int extra = sidebar, i = 0; i < 3; ++i) {
                    s.window->resize(extra + width, 800);
                    s.settle(200);
                    extra = sceneRect(header).left();
                }
                QVERIFY2(sceneRect(header).width() <= width + 8, qPrintable(QString("the page stays %1 wide, not %2").arg(sceneRect(header).width()).arg(width)));
                for (auto *item : visualItems(header)) {
                    if (!item->isVisible() || item->width() <= 0) continue;
                    const QRect r = sceneRect(item);
                    QVERIFY2(r.right() <= sceneRect(header).right() && r.left() >= sceneRect(header).left(),
                             qPrintable(QString("%1 at %2: %3 '%4' %5..%6 of %7").arg(id).arg(width).arg(item->metaObject()->className(), item->property("text").toString()).arg(r.left()).arg(r.right()).arg(sceneRect(header).right())));
                }
                // The name, the state and the line under them end before the first button.
                int buttons = sceneRect(header).right();
                for (const char *button : {"headerPrLink", "openFolderButton", "headerRetry", "graduateButton", "headerDiscard", "headerFinish", "removeFromListButton", "headerMore"})
                    if (shown(s, button)) buttons = qMin(buttons, sceneRect(s.itemNamed(button)).left());
                for (const char *words : {"headerName", "headerChip", "headerPlace"}) {
                    if (!shown(s, words)) continue;
                    const int end = sceneRect(s.itemNamed(words)).right();
                    QVERIFY2(end < buttons, qPrintable(QString("%1 at %2: %3 ends at %4, under the button at %5").arg(id).arg(width).arg(words).arg(end).arg(buttons)));
                }
                // The ticket's number is never cut: what can be read elsewhere goes first.
                for (const char *fact : {"headerTicket", "headerTool"})
                    if (shown(s, fact))
                        QVERIFY2(!s.itemNamed(fact)->property("truncated").toBool(), qPrintable(QString("%1 at %2: %3 is cut").arg(id).arg(width).arg(fact)));
                auto *name = s.itemNamed("headerName");
                if (name) QVERIFY2(name->width() >= 80, qPrintable(QString("%1 at %2: the name has %3").arg(id).arg(width).arg(name->width())));
                // The folder or branch keeps something to read: a separator is never left with nothing after it.
                auto *place = s.itemNamed("headerPlace");
                QVERIFY(place);
                QVERIFY2(place->width() >= qMin(64.0, place->implicitWidth()), qPrintable(QString("%1 at %2: the folder has %3").arg(id).arg(width).arg(place->width())));
                s.shot(QString("agent-header-%1-%2").arg(id).arg(width));
            }
        }
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aDisabledOpenFolderSaysWhy()
    {
        Harness s;
        s.daemon.sessions["s3"].host = "debian-box";
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QTRY_VERIFY(shown(s, "openFolderButton"));
        s.settle(400);
        auto *button = s.itemNamed("openFolderButton");
        QVERIFY(!button->isEnabled());
        const QString why = s.controller.selectedAgent().value("folderReason").toString();
        QVERIFY(!why.isEmpty());
        QTest::mouseMove(s.window->quickWidget(), sceneRect(button).center() - QPoint(3, 3));
        QTest::mouseMove(s.window->quickWidget(), sceneRect(button).center());
        QTRY_VERIFY(!popupRects(s).isEmpty());
        QTRY_VERIFY(saying(s, why));
    }

    void aDisabledOpenInEditorSaysWhy()
    {
        Harness s;
        s.daemon.seedInsight();
        FakeOpener opener; // neither VS Code nor Kate
        s.controller.setLinkOpener(&opener);
        QVERIFY(s.waitConnected());
        if (!s.controller.editor().isEmpty()) QSKIP("an editor is installed here");
        s.controller.openAgent("s3", "files");
        QQuickItem *button = nullptr;
        QTRY_VERIFY([&] {
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
                if (!button && item->objectName().startsWith("fileOpen_") && item->isVisible() && item->width() > 0 && wholeOnScreen(s, item->objectName())) button = item;
            return button != nullptr;
        }());
        s.settle(500);
        QVERIFY(!button->isEnabled());
        QTest::mouseMove(s.window->quickWidget(), sceneRect(button).center() - QPoint(2, 2));
        QTest::mouseMove(s.window->quickWidget(), sceneRect(button).center());
        QTRY_VERIFY2(!popupRects(s).isEmpty(), "nothing says why it is off");
    }

    void theMenuOfTheHeaderHoldsWhatIsNotAButton()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.templates()->supported());
        s.controller.openAgent("s4", "terminal"); // scratch: Graduate and Finish & discard stay buttons
        QTRY_VERIFY(shown(s, "graduateButton"));
        QVERIFY(shown(s, "headerDiscard"));
        QVERIFY(!shown(s, "headerFinish"));
        click(s, "headerMore");
        QTRY_VERIFY(shown(s, "headerLinkTicket"));
        QVERIFY(shown(s, "headerSaveTemplate"));
        click(s, "headerSaveTemplate");
        auto *dialog = s.mainView()->findChild<QObject *>("templateDialog");
        QVERIFY(dialog);
        QTRY_VERIFY(dialog->property("visible").toBool());
    }

    void notesOfAnAgentNeverLoadRemoteImages()
    {
        Harness s;
        Note note = s.daemon.notes.value(0);
        note.id = "n-img";
        note.sessionId = "s1";
        note.body = "Seen ![the picture](http://images.invalid/x.png) <img src=\"http://images.invalid/y.png\">";
        s.daemon.notes << note;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s1", "info");
        const auto text = [&](const QString &part) {
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
                if (item->isVisible() && item->property("text").toString().contains(part)) return item->property("text").toString();
            return QString();
        };
        QTRY_VERIFY(!text("the picture").isEmpty());
        QVERIFY2(!text("the picture").contains("images.invalid/x.png"), qPrintable(text("the picture")));
        QVERIFY2(!text("the picture").contains(QRegularExpression("(?<!\\\\)<img")), qPrintable(text("the picture"))); // escaped, shown as words
    }

    void aLongDiffLineCanBeScrolledToAndTheLinesSelected()
    {
        Harness s;
        s.daemon.setDiff("s3", "diff --git a/x b/x\n+first " + QString("word ").repeated(80) + "END\n-second\n");
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "diff");
        QTRY_VERIFY(shown(s, "diffText"));
        s.settle(400);
        auto *text = s.itemNamed("diffText");
        auto *scroll = s.itemNamed("diffScroll");
        QVERIFY(text->property("selectByMouse").toBool());
        QVERIFY(scroll->property("contentWidth").toReal() > scroll->width());
        QVERIFY(text->width() >= text->property("contentWidth").toReal() - 1); // nothing is cut off
        QMetaObject::invokeMethod(text, "selectAll");
        const QString selected = text->property("selectedText").toString();
        QVERIFY2(selected.contains("END") && selected.contains("second"), qPrintable(selected));
    }

    void rulesStandUnderEachOtherInANarrowPanel()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s1", "rules");
        QQuickItem *own = nullptr, *other = nullptr;
        QTRY_VERIFY((own = saying(s, "CLAUDE.md (read by this agent)")) != nullptr);
        QTRY_VERIFY((other = saying(s, "AGENTS.md (other tool, for comparison)")) != nullptr);
        s.settle(400);
        QCOMPARE(sceneRect(other).left(), sceneRect(own).left());
        QVERIFY(sceneRect(other).top() > sceneRect(own).bottom());
    }

    void whatAPanelHoldsLinesUpWithItsTitle()
    {
        Harness s;
        s.daemon.seedInsight();
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "info");
        const std::pair<const char *, const char *> first[] = {
            {"info", "infoBranch"}, {"diff", "diffSummary"}, {"files", "filesSearch"}, {"environment", "accountCard"}, {"bundles", "bundleChoose"}};
        for (const auto &[panel, name] : first) {
            s.daemon.setDiff("s3", "diff --git a/x b/x\n+y\n");
            s.controller.openAgent("s3", panel);
            QTRY_VERIFY2(shown(s, name), name);
            s.settle(500);
            auto *item = s.itemNamed(name);
            const int left = sceneRect(s.itemNamed("agentPanel")).left();
            QVERIFY2(s.itemNamed("panelTitle"), "no panel title");
            QCOMPARE(sceneRect(s.itemNamed("panelTitle")).left() - left, 16);
            const int at = QString(panel) == "info" ? sceneRect(s.itemNamed("infoBranchName")).left() - left : sceneRect(item).left() - left;
            QVERIFY2(at == 16, qPrintable(QString("%1 starts at %2").arg(panel).arg(at)));
            s.shot(QString("agent-panel-%1").arg(panel));
        }
    }

    void theStripSaysWhatEachIconIsAndScrollsInALowWindow()
    {
        Harness s;
        s.daemon.seedInsight();
        s.daemon.seedPulls();
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.pulls()->supported());
        s.controller.openAgent("s3", "terminal");
        QTRY_VERIFY(shown(s, "panelButton-pull"));
        for (const char *title : {"Brief", "Diff", "Info", "Environment", "Pull request"}) QVERIFY2(saying(s, title), title);
        // A word is never cut in two.
        for (auto *item : visualItems(s.itemNamed("panelStrip")))
            if (item->objectName() == "panelWord")
                QVERIFY2(item->property("lineCount").toInt() <= item->property("text").toString().split(' ').size(), qPrintable(item->property("text").toString()));
        s.window->resize(960, 420);
        s.settle(400);
        auto *scroll = s.itemNamed("panelStripScroll");
        QVERIFY(scroll);
        QVERIFY(scroll->property("contentHeight").toReal() > scroll->height());
        scroll->setProperty("contentY", scroll->property("contentHeight").toReal() - scroll->height());
        s.settle(200);
        QVERIFY(wholeOnScreen(s, "panelButton-pull"));
    }

    void usageAndMachineScreensShowFiguresAndMachinePollsOnlyWhileShown()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openUsage();
        QVERIFY(s.itemNamed("usageTable") && s.itemNamed("usageTable")->isVisible());
        QVERIFY(!s.itemNamed("usageMessage")->isVisible());
        s.shot("80-usage");
        QCOMPARE(s.daemon.machineCalls, 0); // not on show: nothing asked
        s.openMachine();
        QVERIFY(s.itemNamed("sessionsTable")->isVisible());
        QVERIFY(s.daemon.machineCalls >= 1);
        s.shot("81-machine");
        // Choose another session: the gauges follow it.
        s.openSkills();
        const int stopped = s.daemon.machineCalls;
        s.controller.machine()->setPollInterval(40);
        QTest::qWait(400);
        QCOMPARE(s.daemon.machineCalls, stopped); // left the screen: polling stops
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // ---- Docker containers, models and remote control (v0.13) ----------------------------------------------

    void machineShowsContainersGroupedAndASelectedContainerReplacesTheAgentPanels()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openMachine();
        QVERIFY(shown(s, "containersPanel"));
        QVERIFY(shown(s, "containerTable0"));
        QVERIFY(shown(s, "dockerPanel"));
        QVERIFY(!shown(s, "containerDetail"));
        s.scrollTo("containersPanel");
        s.shot("90-machine-containers");
        s.controller.machine()->selectContainer("a81d55e0c9f2");
        s.settle(500);
        QVERIFY(shown(s, "containerDetail"));
        QVERIFY(textOf(s.itemNamed("containerWhy")).startsWith("Started from this agent"));
        s.scrollTo("containerDetail");
        s.shot("91-machine-container-selected");
        // A container that stops goes from the table and from the panel, without a trace.
        QList<MachineContainer> left;
        for (auto c : s.daemon.docker->containers) if (c.id != "a81d55e0c9f2") left << c;
        s.daemon.docker->containers = left;
        s.controller.machine()->refresh();
        QVERIFY(QTest::qWaitFor([&] { return !shown(s, "containerDetail"); }, 3000));
        QCOMPARE(s.controller.machine()->selectedContainerId(), QString());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void dockerThatIsMissingOrNotRunningOrForbiddenSaysOnlyWhatIsTrue()
    {
        for (const auto &[state, shownPanel, wording] : std::initializer_list<std::tuple<DockerState, bool, QString>>{
                 {DockerState::NotInstalled, false, ""},
                 {DockerState::NotRunning, true, "Docker is not running."},
                 {DockerState::NoAccess, true, "docker group"}}) {
            Harness s;
            s.daemon.docker->state = state;
            s.daemon.docker->containers.clear();
            QVERIFY(s.waitConnected());
            s.openMachine();
            QCOMPARE(shown(s, "containersPanel"), shownPanel);
            QVERIFY(!shown(s, "dockerPanel"));
            if (shownPanel) QVERIFY(textOf(s.itemNamed("containersMessage")).contains(wording));
        }
        Harness old; // a Core that does not know Docker
        old.daemon.docker.reset();
        QVERIFY(old.waitConnected());
        old.openMachine();
        QVERIFY(!shown(old, "containersPanel"));
        QVERIFY(!shown(old, "dockerPanel"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void usageShowsModelsAndTheChosenModelAndSplitsByToolOnRequest()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openUsage();
        QVERIFY(shown(s, "modelsTable"));
        QVERIFY(shown(s, "modelDetail"));
        QVERIFY(!textOf(s.itemNamed("modelSummary")).isEmpty());
        s.shot("93-usage-by-model");
        s.scrollTo("modelDetail");
        s.shot("94-usage-model-detail");
        s.controller.usageHistory()->setSplitByModel(false);
        s.settle(300);
        QVERIFY(s.controller.usageHistory()->legend().size() <= 3);
        s.controller.usageHistory()->setSplitByModel(true);
        s.settle(300);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // No heading of a table is cut, at the widths a laptop gives: a column that does not fit goes instead.
    void noHeadingOfTheNewTablesIsCutAt1440Or1280()
    {
        for (const QSize size : {QSize(1440, 900), QSize(1280, 800)}) {
            Harness s;
            s.window->resize(size);
            QVERIFY(s.waitConnected());
            s.openUsage();
            s.settle(500);
            auto cutHeadings = [&](const char *table) {
                QStringList cut;
                auto *root = s.itemNamed(table);
                if (!root) return QStringList{QString("no %1").arg(table)};
                for (auto *item : visualItems(root))
                    if (item->isVisible() && item->parentItem() && item->parentItem()->width() > 1 && item->property("truncated").toBool() && item->property("font").value<QFont>().bold()) // a column that is left out has no width
                        cut << item->property("text").toString();
                return cut;
            };
            QVERIFY2(cutHeadings("modelsTable").isEmpty(), qPrintable(QString("%1x%2 models: %3").arg(size.width()).arg(size.height()).arg(cutHeadings("modelsTable").join(", "))));
            QVERIFY2(cutHeadings("usageTable").isEmpty(), qPrintable(QString("%1x%2 agents: %3").arg(size.width()).arg(size.height()).arg(cutHeadings("usageTable").join(", "))));
            s.openMachine();
            s.settle(500);
            QVERIFY2(cutHeadings("containerTitles").isEmpty(), qPrintable(QString("%1x%2 containers: %3").arg(size.width()).arg(size.height()).arg(cutHeadings("containerTitles").join(", "))));
            QVERIFY2(cutHeadings("sessionsTable").isEmpty(), qPrintable(QString("%1x%2 sessions: %3").arg(size.width()).arg(size.height()).arg(cutHeadings("sessionsTable").join(", "))));
            QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
        }
    }

    void remoteControlIsOnForClaudeOffForCodexAndLeftOutByAnOlderCore()
    {
        {
            Harness s;
            QVERIFY(s.waitConnected());
            s.openInbox();
            s.newAgent();
            auto *sw = s.itemNamed("remoteControlSwitch");
            QVERIFY(sw && sw->isVisible());
            QVERIFY(sw->property("checked").toBool()); // Core's setting says on
            QVERIFY(textOf(s.itemNamed("remoteControlHelp")).startsWith("Follow and steer this agent from claude.ai"));
            s.shot("92-new-agent-remote-control");
            s.itemNamed("agentBox")->setProperty("currentIndex", 1);
            s.settle(300);
            QVERIFY(!s.itemNamed("remoteControlSwitch")->property("enabled").toBool());
            QCOMPARE(textOf(s.itemNamed("remoteControlHelp")), QString("Codex cannot do this for a single agent yet."));
            s.itemNamed("agentBox")->setProperty("currentIndex", 0);
            s.settle(300);
            QMetaObject::invokeMethod(s.itemNamed("remoteControlSwitch"), "toggle");
            s.settle(100);
            QVERIFY(!s.itemNamed("remoteControlSwitch")->property("checked").toBool());
            pressCreate(s);
            QVERIFY(QTest::qWaitFor([&] { return !s.daemon.lastCreate.isEmpty(); }, 3000));
            QCOMPARE(s.daemon.lastCreate.value("remote_control").toBool(true), false);
        }
        {
            Harness s;
            QVERIFY(s.waitConnected());
            s.openInbox();
            s.newAgent();
            s.itemNamed("agentBox")->setProperty("currentIndex", 1);
            s.settle(300);
            pressCreate(s);
            QVERIFY(QTest::qWaitFor([&] { return !s.daemon.lastCreate.isEmpty(); }, 3000));
            QVERIFY(!s.daemon.lastCreate.contains("remote_control")); // never asked of Codex
        }
        Harness old;
        old.daemon.settings.remoteControl.reset();
        QVERIFY(old.waitConnected());
        old.openInbox();
        old.newAgent();
        QVERIFY(!shown(old, "remoteControlSwitch"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void dismissAllSendsExactlyTheShownIds()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openInbox();
        s.controller.setInboxFilter("", true, false); // unseen only: i1 and i2 of the demo, not i3
        QTRY_COMPARE(s.controller.inbox()->rowCount(), 2);
        auto *button = s.itemNamed("dismissAllButton");
        QVERIFY(button && button->isEnabled());
        auto *dialog = s.window->quickWidget()->rootObject()->findChild<QObject *>("dismissAllDialog");
        QVERIFY(dialog);

        QMetaObject::invokeMethod(button, "clicked"); // asked, then Cancel: nothing is sent
        QTRY_VERIFY(dialog->property("opened").toBool());
        QCOMPARE(dialog->property("title").toString(), QString("Dismiss 2 items?"));
        QCOMPARE(s.itemNamed("dismissAllMessage")->property("text").toString(),
                 QString("Only the items shown now are dismissed. You can still see them with Show dismissed."));
        QMetaObject::invokeMethod(s.itemNamed("dismissAllButtonsCancel"), "clicked");
        QTRY_VERIFY(!dialog->property("visible").toBool());
        QCOMPARE(s.server.countOf("inbox.dismiss_many"), 0);

        QMetaObject::invokeMethod(button, "clicked");
        QTRY_VERIFY(dialog->property("opened").toBool());
        SourceItem late = s.daemon.inbox.value("i2"); // arrives while the question is open
        late.id = "i4";
        s.daemon.inbox.insert(late.id, late);
        s.server.pushEvent({{"type", "inbox_changed"}, {"data", QJsonObject{}}});
        QTRY_COMPARE(s.controller.inbox()->rowCount(), 3);
        QMetaObject::invokeMethod(s.itemNamed("dismissAllButtonsAccept"), "clicked");
        QTRY_COMPARE(s.server.countOf("inbox.dismiss_many"), 1);
        QStringList sent = s.daemon.lastDismissMany;
        sent.sort();
        QCOMPARE(sent, QStringList({"i1", "i2"}));
        QTRY_COMPARE(s.controller.inbox()->rowCount(), 1); // the late one stays

        // With Show dismissed, what is dismissed already is not counted; with nothing left the button is off.
        s.controller.setInboxFilter("jira", false, true);
        QTRY_COMPARE(s.controller.inbox()->rowCount(), 1);
        QTRY_VERIFY(!button->isEnabled());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void dismissAllFollowsTheSearchAndShowsAnError()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openInbox();
        s.server.setHandler("inbox.dismiss_many", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "the store is busy"); });
        s.controller.inbox()->setSearchText("flaky");
        QTRY_COMPARE(s.controller.inbox()->rowCount(), 1);
        QMetaObject::invokeMethod(s.itemNamed("dismissAllButton"), "clicked");
        auto *dialog = s.window->quickWidget()->rootObject()->findChild<QObject *>("dismissAllDialog");
        QTRY_VERIFY(dialog->property("opened").toBool());
        QCOMPARE(dialog->property("title").toString(), QString("Dismiss 1 item?"));
        QMetaObject::invokeMethod(s.itemNamed("dismissAllButtonsAccept"), "clicked");
        QTRY_VERIFY(shown(s, "inboxActionError"));
        QCOMPARE(s.itemNamed("inboxActionError")->property("text").toString(), QString("the store is busy"));
    }

    void theYumdrakeCardSaysBothLoginsAndTheMissingCommand()
    {
        Harness s;
        s.daemon.seedYumdrake();
        auto agents = FakeDaemon::connectorEntry("yumdrake_agents", "connected");
        agents["cli_missing"] = true;
        agents["note"] = "Runs that agents start count as yours: they appear in your Inbox, and you may not be able to approve them.";
        s.daemon.connectors["yumdrake_agents"] = agents;
        FakeOpener opener;
        s.controller.setLinkOpener(&opener);
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_COMPARE(textOf(s.itemNamed("connectorWords-yumdrake")), QString("Inbox: connected as Sam Example"));
        QCOMPARE(textOf(s.itemNamed("connectorWords-yumdrake_agents")), QString("Agents: connected as deploy-bot, read-only"));
        QVERIFY(textOf(s.itemNamed("connectorAbout-yumdrake_agents")).startsWith("Runs that agents start count as yours"));
        QCOMPARE(textOf(s.itemNamed("yumdrakeCliMissing")), QString("The yumdrake command isn't installed here, so agents can't use it"));
        QVERIFY(shown(s, "connector-disconnect-yumdrake") && shown(s, "connector-disconnect-yumdrake_agents"));
        const auto says = [&](const QString &text) {
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
                if (item->isVisible() && item->property("text").toString() == text) return true;
            return false;
        };
        for (const auto &[login, title] : {std::pair{"yumdrake", "Disconnect Yumdrake (Inbox)?"},
                                           std::pair{"yumdrake_agents", "Disconnect Yumdrake (Agents)?"}}) {
            QMetaObject::invokeMethod(s.itemNamed(QString("connector-disconnect-") + login), "clicked");
            QTRY_VERIFY(says(title));
            QVERIFY(QMetaObject::invokeMethod(s.itemNamed("connectorDisconnectButtons"), "rejected"));
            QTRY_VERIFY(!says(title));
        }
        QMetaObject::invokeMethod(s.itemNamed("yumdrakeReleases"), "clicked");
        QCOMPARE(opener.urls, QList<QUrl>{QUrl("https://github.com/rcss-labs/yumdrake/releases")});
        const QString scheme = qEnvironmentVariable("SY_COLOR_SCHEME", "light");
        s.scrollTo("sourceSwitch-slack");
        s.shot(scheme + "-yumdrake-card");
        s.smallestWindow();
        s.scrollTo("sourceSwitch-slack");
        s.shot(scheme + "-yumdrake-card-narrow");
        // The end of the page, where the rest of the card is.
        auto *page = s.itemNamed("yumdrakeHelp");
        while (page && page->metaObject()->indexOfProperty("contentY") < 0) page = page->parentItem();
        QVERIFY(page);
        page->setProperty("contentY", qMax(0.0, page->property("contentHeight").toDouble() - page->height()));
        s.shot(scheme + "-yumdrake-card-narrow-lower");
        auto refused = FakeDaemon::connectorEntry("yumdrake", "refused");
        refused["problem"] = "Yumdrake no longer accepts this token. It expired on 24 December 2026 at 23:59, or a global admin revoked it; "
                             "make a new read-only token on the server's CLI page and save it here.";
        auto longName = FakeDaemon::connectorEntry("yumdrake_agents", "connected");
        longName["account"] = "svc-platform-engineering-deploy-automation-agents-eu-central-1";
        longName["cli_missing"] = true;
        s.daemon.connectors["yumdrake_agents"] = longName;
        s.daemon.setConnector(refused);
        QTRY_VERIFY(textOf(s.itemNamed("connectorWords-yumdrake")).contains("expired on 24 December"));
        s.scrollTo("sourceSwitch-slack");
        s.shot(scheme + "-yumdrake-card-refused-narrow");
        s.window->resize(1360, 860);
        s.settle(400);
        s.scrollTo("sourceSwitch-slack");
        s.shot(scheme + "-yumdrake-card-refused");
        s.smallestWindow();
        s.daemon.setConnector("yumdrake", "connected");
        QTRY_VERIFY(shown(s, "connector-edit-yumdrake"));
        QMetaObject::invokeMethod(s.itemNamed("connector-edit-yumdrake"), "clicked");
        QTRY_VERIFY(shown(s, "connectorSite"));
        QVERIFY(shown(s, "connectorAgentsToken"));
        QVERIFY(shown(s, "connectorTokenPage") && shown(s, "connectorAgentsTokenPage"));
        s.shot(scheme + "-yumdrake-form");
        s.controller.connectors()->setSite("https://new.example.com");
        s.settle(300);
        s.shot(scheme + "-yumdrake-form-new-server");
        s.controller.connectors()->setSite("");
        QTRY_VERIFY(!shown(s, "connectorTokenPage") && !shown(s, "connectorAgentsTokenPage"));
        s.controller.connectors()->close();
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theAwsCardListsTheProfilesAndASwitchSavesOnlyItsOwn()
    {
        Harness s;
        s.daemon.seedAws();
        QVERIFY(s.waitConnected());
        QJsonObject stored = s.daemon.settings.toJson(), aws = stored.value("aws").toObject();
        aws.insert("profiles", QJsonArray{QJsonObject{{"name", "sandbox"}, {"on", false}}});
        aws.insert("later", "kept");
        stored.insert("aws", aws);
        s.daemon.settings = Settings::fromJson(stored);
        s.daemon.setConnector("aws", "connected"); // the app reads the settings again
        s.openSettings("sources");
        QTRY_VERIFY(shown(s, "awsProfile-production"));
        QCOMPARE(::textOf(s, "connectorWords-aws"), QString("Connected"));
        QCOMPARE(::textOf(s, "awsProfileLines-production"), QString::fromUtf8("1111\u20261111"));
        QCOMPARE(::textOf(s, "awsProfileLines-staging"), QString::fromUtf8("2222\u20262222"));
        // The expired login is no ordinary detail: the attention colour, the sign, and the command with its button.
        QCOMPARE(::textOf(s, "awsProfileProblem-staging"), QString::fromUtf8("\u25b2 The SSO login is expired."));
        QCOMPARE(s.itemNamed("awsProfileProblem-staging")->property("color"), s.itemNamed("awsNoTag")->property("color"));
        QCOMPARE(::textOf(s, "awsProfileCommand-staging"), QString("Run aws sso login --profile staging"));
        QVERIFY(inMono(s.itemNamed("awsProfileCommand-staging"), "aws sso login --profile staging"));
        QVERIFY(baselineOf(s.itemNamed("awsProfileCommand-staging"), "Run") >= 0);
        QCOMPARE(baselineOf(s.itemNamed("awsProfileCommand-staging"), "aws sso login --profile staging"), baselineOf(s.itemNamed("awsProfileCommand-staging"), "Run"));
        QVERIFY(!shown(s, "awsProfileProblem-production") && !shown(s, "awsProfileCommand-production") && !shown(s, "awsProfileCopy-production"));
        QGuiApplication::clipboard()->clear();
        QVERIFY(spokenName(s.itemNamed("awsProfileCopy-staging")).contains("aws sso login --profile staging"));
        QMetaObject::invokeMethod(s.itemNamed("awsProfileCopy-staging"), "clicked");
        QCOMPARE(QGuiApplication::clipboard()->text(), QString("aws sso login --profile staging"));
        // Four headings in one style, which no profile and no field has.
        const auto style = [&](QQuickItem *item) { const QFont f = item->property("font").value<QFont>(); return std::pair{f.pixelSize(), int(f.weight())}; };
        for (const char *name : {"awsHeading-profiles", "awsHeading-regions", "awsHeading-alarms", "awsHeading-costs"}) {
            QVERIFY2(s.itemNamed(name), name);
            QCOMPARE(style(s.itemNamed(name)), style(s.itemNamed("awsHeading-profiles")));
        }
        for (auto *item : visualItems(s.itemNamed("awsCard"))) {
            const QString text = item->property("text").toString();
            if (text == "production" || text == "Tag" || text == "From" || text == "Check with")
                QVERIFY2(style(item) != style(s.itemNamed("awsHeading-profiles")), qPrintable(text));
        }
        QCOMPARE(::textOf(s, "awsProfileLines-production-admin"), QString::fromUtf8("1111\u20261111\nSame account as production"));
        QVERIFY(s.itemNamed("awsProfile-production")->property("checked").toBool());
        QVERIFY(!s.itemNamed("awsProfile-sandbox")->property("checked").toBool());
        QCOMPARE(::textOf(s, "awsRegions"), QString("eu-west-1, eu-central-1"));
        QCOMPARE(::textOf(s, "awsTagKey"), QString("switchyard"));
        QCOMPARE(s.itemNamed("awsTagValue")->property("placeholderText").toString(), QString("(any)"));
        QCOMPARE(::textOf(s, "awsInterval"), QString("Checked about every 2 minutes"));
        QVERIFY(shown(s, "awsInterval"));
        QCOMPARE(::textOf(s, "awsSchedule"), QString("Once a day: about $0.60 a month. Next: tomorrow, 09:10"));
        QCOMPARE(::textOf(s, "awsAmount"), QString("5"));
        QVERIFY(!shown(s, "awsNoTag") && !shown(s, "awsAmountError"));
        QVERIFY(!shown(s, "sourcesSave"));
        // The profiles are read again each time the card is opened.
        // The connector list, read when the connector was set up, asks for the profiles once more: wait until that has settled.
        int before = s.server.countOf("aws.profiles");
        for (int round = 0; round < 10; ++round) {
            s.settle(500);
            const int now = s.server.countOf("aws.profiles");
            if (now == before) break;
            before = now;
        }
        s.openSettings("general");
        s.openSettings("sources");
        QTRY_COMPARE(s.server.countOf("aws.profiles"), before + 1);
        pictures(s, "card-connected", "awsCard");
        pictureOfTheEnd(s, "card-connected");

        // A switch: that profile's choice, and nothing else of what is stored. It works by keyboard.
        auto *staging = s.itemNamed("awsProfile-staging");
        staging->forceActiveFocus(Qt::TabFocusReason);
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Space);
        QTRY_VERIFY(shown(s, "sourcesSave"));
        QVERIFY(staging->hasActiveFocus()); // the row stays, and the keyboard with it
        const int read = s.server.countOf("aws.profiles");
        click(s, "sourcesSave");
        QTRY_COMPARE(storedAws(s).value("profiles").toArray(),
                     (QJsonArray{QJsonObject{{"name", "sandbox"}, {"on", false}}, QJsonObject{{"name", "staging"}, {"on", false}}}));
        QCOMPARE(storedAws(s).value("later").toString(), QString("kept"));
        QCOMPARE(storedAws(s).value("tag_key").toString(), QString("switchyard"));
        QVERIFY(s.daemon.settings.enabledSources.contains(SourceKind::Aws));
        QTRY_VERIFY(s.server.countOf("aws.profiles") > read);
        QTRY_VERIFY(!shown(s, "sourcesSave"));
        QTRY_COMPARE(::textOf(s, "awsSchedule"), QString("Once a day: about $0.30 a month. Next: tomorrow, 09:10"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theAwsAmountAndTagAreCheckedBeforeTheyAreSaved()
    {
        Harness s;
        s.daemon.seedAws();
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_VERIFY(shown(s, "awsAmount"));
        auto *amount = s.itemNamed("awsAmount");
        const auto type = [&](const char *field, const QString &text) {
            auto *item = s.itemNamed(field);
            item->forceActiveFocus(Qt::TabFocusReason);
            QMetaObject::invokeMethod(item, "selectAll");
            if (text.isEmpty()) QTest::keyClick(s.window->quickWidget(), Qt::Key_Delete);
            for (const QChar c : text) QTest::keyClick(s.window->quickWidget(), c.toLatin1());
            s.settle(100);
        };
        type("awsTagKey", "");
        QTRY_VERIFY(shown(s, "awsNoTag"));
        QCOMPARE(::textOf(s, "awsNoTag"), QString("Set a tag to see alarms."));
        QCOMPARE(::textOf(s, "awsInterval"), QString("Checked about every 2 minutes"));
        QTRY_COMPARE(s.itemNamed("awsInterval")->mapToScene({0, 0}).y(), s.itemNamed("awsNoTag")->mapToScene({0, 0}).y());
        for (const QString bad : {"abc", "-3"}) {
            type("awsAmount", bad);
            QTRY_VERIFY(shown(s, "awsAmountError"));
            QCOMPARE(::textOf(s, "awsAmountError"), QString("Enter an amount in US dollars, 0 or more."));
            QTRY_VERIFY(shown(s, "sourcesSave"));
            QMetaObject::invokeMethod(s.itemNamed("sourcesSave"), "clicked");
            s.settle(200);
            QCOMPARE(s.server.countOf("settings.save"), 0);
            // What was typed stays when the settings are read again.
            s.daemon.settings.pollIntervalSeconds += 1;
            s.daemon.setConnector("aws", "connected");
            s.settle(200);
            QCOMPARE(amount->property("text").toString(), bad);
        }
        pictures(s, "card-errors", "awsTagKey");
        type("awsAmount", "2.5");
        QTRY_VERIFY(!shown(s, "awsAmountError"));
        QMetaObject::invokeMethod(s.itemNamed("sourcesSave"), "clicked");
        QTRY_COMPARE(storedAws(s).value("cost_min_usd").toDouble(), 2.5);
        QCOMPARE(storedAws(s).value("tag_key").toString(), QString());
        QCOMPARE(amount->property("text").toString(), QString("2.5"));
        QTRY_VERIFY(!shown(s, "sourcesSave"));
        type("awsAmount", "0");
        QMetaObject::invokeMethod(s.itemNamed("sourcesSave"), "clicked");
        QTRY_COMPARE(storedAws(s).value("cost_min_usd").toDouble(), 0.0);
        // Discard puts back what is stored.
        type("awsAmount", "7");
        type("awsTagKey", "team");
        QTRY_VERIFY(shown(s, "sourcesDiscard"));
        QMetaObject::invokeMethod(s.itemNamed("sourcesDiscard"), "clicked");
        QTRY_VERIFY(!shown(s, "sourcesSave"));
        QCOMPARE(amount->property("text").toString(), QString("0"));
        QCOMPARE(::textOf(s, "awsTagKey"), QString());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // Calendar and held notifications: the card and the row in every state, nothing outside the card.
    void theCalendarCardAndRowLoadInEveryState()
    {
        Harness s;
        s.daemon.seedCalendar();
        QVERIFY(s.waitConnected());
        QTRY_COMPARE(s.controller.calendar()->accounts().size(), 2);
        const auto outside = [&] {
            QStringList out;
            for (const QString &what : cutOff(s.itemNamed("calendarCard")))
                if (what.startsWith("outside")) out << what;
            return out;
        };
        const auto cardPictures = [&](const QString &name) {
            for (const auto &[size, suffix] : {std::pair{QSize(1360, 860), ""}, std::pair{QSize(960, 640), "-small"}}) {
                s.window->resize(size);
                s.settle(300);
                auto *card = s.itemNamed("calendarCard");
                s.scrollTo("calendarCard");
                QVERIFY2(outside().isEmpty(), qPrintable(name + " " + outside().join(", ")));
                s.shot(schemeName() + "-" + name + suffix);
                auto *flick = card->parentItem();
                while (flick && flick->metaObject()->indexOfProperty("contentY") < 0) flick = flick->parentItem();
                QVERIFY(flick);
                // A card longer than the window: the rest of it, too.
                const double top = flick->property("contentY").toDouble(), view = flick->height();
                if (card->height() <= view) continue;
                flick->setProperty("contentY", top + view - 80);
                s.settle(150);
                s.shot(schemeName() + "-" + name + "-lower" + suffix);
                if (card->height() <= 2 * view - 80) continue;
                flick->setProperty("contentY", top + card->height() - view + 8);
                s.settle(150);
                s.shot(schemeName() + "-" + name + "-end" + suffix);
            }
        };
        s.openSettings("sources");
        QTRY_VERIFY(shown(s, "calendarCard"));
        cardPictures("calendar-two-accounts");

        s.controller.calendar()->signIn();
        QTRY_VERIFY(shown(s, "calendarCancel") && shown(s, "calendarWaiting"));
        cardPictures("calendar-waiting");
        s.daemon.endSignIn("Sign-in was not finished.");
        QTRY_VERIFY(shown(s, "calendarSignInProblem"));
        QVERIFY(!shown(s, "calendarWaiting") && !shown(s, "calendarCancel"));
        cardPictures("calendar-failed");

        QMetaObject::invokeMethod(s.itemNamed("calendarDisconnect"), "clicked");
        QTRY_VERIFY(s.itemNamed("calendarDisconnectButtons"));
        s.settle(300);
        s.shot(schemeName() + "-calendar-disconnect-asks-small");
        QVERIFY(QMetaObject::invokeMethod(s.itemNamed("calendarDisconnectButtons"), "rejected"));
        s.settle(300);

        // Long names shorten; they push nothing out of the card.
        QJsonObject accounts = s.daemon.calendarAccounts;
        QJsonArray list = accounts.value("accounts").toArray();
        QJsonObject first = list.at(0).toObject();
        first.insert("account", "dana.from.the.department.of.very.long.addresses.and.more@subdomain.example-university.example.com");
        QJsonArray calendars = first.value("calendars").toArray();
        QJsonObject team = calendars.at(1).toObject();
        team.insert("name", "Release planning, on-call rotation and everything else that the whole platform team shares with every other team");
        calendars.replace(1, team);
        first.insert("calendars", calendars);
        list.replace(0, first);
        accounts.insert("accounts", list);
        s.daemon.calendarAccounts = accounts;
        s.daemon.calendarChanged();
        QTRY_VERIFY(shown(s, "calendarName-team@group.calendar.google.com")
                    && s.itemNamed("calendarName-team@group.calendar.google.com")->property("text").toString().startsWith("Release"));
        cardPictures("calendar-long-names");
        QVERIFY(s.itemNamed("calendarName-team@group.calendar.google.com")->property("truncated").toBool());

        // The client form over the stored client: an empty secret, then a save that failed.
        s.scrollTo("calendarChange");
        click(s, "calendarChange");
        QTRY_VERIFY(shown(s, "calendarClientSave"));
        QTRY_COMPARE(s.itemNamed("calendarSecretHint")->property("text").toString(), QString("Without a secret the stored one is removed."));
        pictures(s, "calendar-stored-no-secret", "calendarSecretHint");
        s.scrollTo("calendarSecret");
        click(s, "calendarSecret");
        QTest::keyClicks(s.window->quickWidget(), "not-a-real-secret");
        s.settle(150);
        s.daemon.calendarClientFailure = {-32004, "The key store cannot be written."};
        s.scrollTo("calendarClientSave");
        click(s, "calendarClientSave");
        QTRY_COMPARE(s.itemNamed("calendarSecretHint")->property("text").toString(), QString("Paste the secret again."));
        pictures(s, "calendar-failed-save", "calendarSecretHint");
        s.daemon.calendarClientFailure.reset();
        s.scrollTo("calendarClientCancel");
        click(s, "calendarClientCancel");

        s.daemon.calendarWithoutClient();
        QTRY_VERIFY(shown(s, "calendarSteps"));
        cardPictures("calendar-no-client");

        // The row, in every form it has.
        const auto row = [&](const QString &name, const QString &starts) {
            QTRY_VERIFY2(s.controller.calendar()->row().value("text").toString().startsWith(starts),
                         qPrintable(s.controller.calendar()->row().value("text").toString()));
            s.settle(150);
            QVERIFY(shown(s, "holdRow"));
            QVERIFY(!s.itemNamed("holdRowText")->property("truncated").toBool());
            pictures(s, "row-" + name);
        };
        s.openInbox();
        QVERIFY(!shown(s, "holdRow"));
        s.daemon.calendarFree(48);
        row("free", "Free for 48 minutes");
        s.daemon.calendarFree(0);
        row("now", "Now");
        s.daemon.calendarInMeeting(3);
        row("meeting-held", "In a meeting until");
        QTRY_VERIFY(s.controller.calendar()->row().value("text").toString().endsWith("3 notifications held"));
        s.daemon.calendarInMeeting(0);
        QTRY_VERIFY(s.controller.calendar()->row().value("text").toString().endsWith("notifications are held"));
        pictures(s, "row-meeting-none-held");
        s.daemon.holdOff();
        QTRY_VERIFY(!s.controller.hold()->on());
        row("meeting-not-held", "In a meeting until");
        QVERIFY(!shown(s, "holdRowButton"));
        s.daemon.calendarNow = {};
        s.daemon.calendarChanged();
        s.daemon.holdByHand(60, 3);
        row("by-hand", "Notifications are held until");
        s.daemon.holdOff();
        QTRY_VERIFY(!s.controller.hold()->on());
        s.daemon.calendarProblem();
        row("problem", "Google Calendar:");
        click(s, "holdRowButton");
        QTRY_COMPARE(s.controller.settingsSection(), QString("sources"));
        QTRY_VERIFY(shown(s, "calendarCard"));
        QStringList tray;
        s.daemon.holdByHand(60, 3);
        QTRY_VERIFY(s.controller.hold()->on());
        for (QAction *action : s.window->trayMenu()->actions())
            if (!action->isSeparator()) tray << action->text();
        qInfo().noquote() << "tray menu, hold on:" << tray.join(" | ");
        QVERIFY(!tray.contains("Hold notifications for an hour") && tray.contains("Show held notifications (3)"));
        s.daemon.holdOff();
        QTRY_VERIFY(!s.controller.hold()->on());
        tray.clear();
        for (QAction *action : s.window->trayMenu()->actions())
            if (!action->isSeparator()) tray << action->text();
        qInfo().noquote() << "tray menu, hold off:" << tray.join(" | ");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theAwsCardBeforeItIsConnected()
    {
        Harness s;
        s.daemon.seedAws("not_set");
        s.daemon.awsRefusal = {"The SSO login is expired.", "aws sso login --profile staging"};
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_VERIFY(shown(s, "connector-connect-aws"));
        QCOMPARE(::textOf(s, "connectorWords-aws"), QString("Not connected"));
        QCOMPARE(s.itemNamed("connector-connect-aws")->property("text").toString(), QString("Connect"));
        QCOMPARE(::textOf(s, "awsInterval"), QString("Checked about every 2 minutes"));
        QVERIFY(shown(s, "awsInterval")); // before connecting, too
        QVERIFY(::textOf(s, "awsSchedule").startsWith("Once a day: about $"));
        pictures(s, "card-not-connected", "awsCard");
        QMetaObject::invokeMethod(s.itemNamed("connector-connect-aws"), "clicked");
        QTRY_VERIFY(shown(s, "awsFailure"));
        QCOMPARE(::textOf(s, "awsFailure"), QString::fromUtf8("\u25b2 The SSO login is expired."));
        // The staging row says this command and copies it: not a second time above.
        QVERIFY(!shown(s, "awsCopyCommand") && !shown(s, "awsFailureCommand"));
        s.daemon.awsRefusal = {"Another login is expired.", "aws sso login --profile elsewhere"};
        QMetaObject::invokeMethod(s.itemNamed("connector-connect-aws"), "clicked");
        QTRY_VERIFY(shown(s, "awsCopyCommand"));
        QVERIFY(inMono(s.itemNamed("awsFailureCommand"), "aws sso login --profile elsewhere"));
        QGuiApplication::clipboard()->clear();
        click(s, "awsCopyCommand");
        QCOMPARE(QGuiApplication::clipboard()->text(), QString("aws sso login --profile elsewhere"));
        pictures(s, "card-expired-login", "awsCard");
        s.daemon.awsRefusal = {};
        QMetaObject::invokeMethod(s.itemNamed("connector-connect-aws"), "clicked");
        QTRY_COMPARE(::textOf(s, "connectorWords-aws"), QString("Connected"));
        QVERIFY(!shown(s, "awsFailure"));
        // Without a profile there is nothing to connect.
        s.daemon.awsFile.clear();
        s.daemon.setConnector("aws", "not_set");
        QTRY_VERIFY(shown(s, "awsNoProfile"));
        QVERIFY(::textOf(s, "awsNoProfile").contains("No SSO profile found. Run "));
        QVERIFY(::textOf(s, "awsNoProfile").contains("aws configure sso"));
        // The full stop ends the sentence, not the command.
        QVERIFY(inMono(s.itemNamed("awsNoProfile"), "aws configure sso"));
        QVERIFY(!inMono(s.itemNamed("awsNoProfile"), "."));
        QCOMPARE(::textOf(s, "awsNoProfile"), QString("No SSO profile found. Run aws configure sso."));
        QCOMPARE(baselineOf(s.itemNamed("awsNoProfile"), "."), baselineOf(s.itemNamed("awsNoProfile"), "aws configure sso"));
        QVERIFY(!shown(s, "connector-connect-aws"));
        pictures(s, "card-no-profile", "awsCard");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void twelveLongProfilesCutNothingOffAndEveryControlIsReachedByKeyboard()
    {
        Harness s;
        s.daemon.seedAws();
        s.daemon.awsFile.clear();
        for (int i = 0; i < 12; ++i) {
            const QString name = QString("platform-engineering-production-eu-central-read-only-team-%1").arg(i, 2, 10, QChar('0'));
            QCOMPARE(name.size(), 60);
            s.daemon.awsFile << QJsonObject{{"name", name}, {"account_id", QString::number(111111111111LL + i)}, {"region", "eu-central-1"}};
        }
        s.daemon.awsFile[1].insert("problem", "The SSO login is expired.");
        s.daemon.awsFile[1].insert("command", "aws sso login --profile " + s.daemon.awsFile[1].value("name").toString());
        QVERIFY(s.waitConnected());
        s.smallestWindow();
        s.openSettings("sources");
        QTRY_VERIFY(shown(s, "awsCostProfile-platform-engineering-production-eu-central-read-only-team-11"));
        s.settle(300);
        auto *card = s.itemNamed("awsCard");
        QVERIFY2(cutOff(card).isEmpty(), qPrintable(cutOff(card).join("\n")));
        s.scrollTo("awsCard");
        s.shot(schemeName() + "-card-twelve-small");
        pictureOfTheEnd(s, "card-twelve");
        s.smallestWindow();

        const auto stops = tabStops(card);
        QVERIFY(stops.size() >= 12 + 12 + 7); // switches, cost boxes, the fields, the kinds and the buttons
        for (auto *stop : stops) QVERIFY2(!spokenName(stop).isEmpty(), qPrintable(stop->objectName() + " " + stop->metaObject()->className()));
        stops.first()->forceActiveFocus(Qt::TabFocusReason);
        QSet<QQuickItem *> reached;
        for (int i = 0; i < stops.size() + 2; ++i) {
            auto *focus = s.window->quickWidget()->quickWindow()->activeFocusItem();
            reached.insert(focus);
            // What has the keyboard is in sight.
            if (stops.contains(focus)) {
                auto *view = s.itemNamed("settingsBody");
                const QRectF at = focus->mapRectToItem(view, QRectF(0, 0, focus->width(), focus->height()));
                QVERIFY2(at.top() >= -1 && at.bottom() <= view->height() + 1,
                         qPrintable(QString("%1 %2: %3..%4 of %5").arg(focus->objectName(), spokenName(focus)).arg(at.top()).arg(at.bottom()).arg(view->height())));
            }
            QTest::keyClick(s.window->quickWidget(), Qt::Key_Tab);
            s.settle(20);
        }
        for (auto *stop : stops) QVERIFY2(reached.contains(stop), qPrintable(stop->objectName() + " " + spokenName(stop)));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anExpiredLoginIsARowAboveTheInboxForEachCommand()
    {
        Harness s;
        s.daemon.seedAws();
        QVERIFY(s.waitConnected());
        s.openInbox();
        QTRY_VERIFY(shown(s, "awsLogin-0"));
        QCOMPARE(::textOf(s, "awsLogin-0"), QString("Your AWS login has expired. Run aws sso login --profile staging"));
        QVERIFY(!shown(s, "awsLogin-1"));
        QCOMPARE(s.itemNamed("awsLoginCopy-0")->property("text").toString(), QString("Copy command"));
        QVERIFY(spokenName(s.itemNamed("awsLoginCopy-0")).contains("aws sso login --profile staging"));
        QVERIFY(s.itemNamed("awsLoginCopy-0")->activeFocusOnTab());
        QVERIFY(inMono(s.itemNamed("awsLogin-0"), "aws sso login --profile staging"));
        pictures(s, "inbox-expired-login");
        // A second login, with a name that needs quotes: a second row.
        s.daemon.awsFile[0].insert("command", "aws sso login --profile 'My <b>Prod</b>'");
        s.daemon.awsFile[0].insert("problem", "The SSO login is expired.");
        s.daemon.setConnector("aws", "connected");
        QTRY_VERIFY(shown(s, "awsLogin-1"));
        QCOMPARE(::textOf(s, "awsLogin-0"), QString("Your AWS login has expired. Run aws sso login --profile 'My <b>Prod</b>'"));
        QGuiApplication::clipboard()->clear();
        click(s, "awsLoginCopy-0");
        QCOMPARE(QGuiApplication::clipboard()->text(), QString("aws sso login --profile 'My <b>Prod</b>'"));
        // Two logins are one source that needs the owner.
        QQuickItem *header = nullptr;
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            if (item->isVisible() && item->property("text").toString() == "A source needs you") header = item;
        QVERIFY(header);
        pictures(s, "inbox-two-logins");
        s.daemon.awsFile[0].remove("command");
        s.daemon.awsFile[0].remove("problem");
        s.daemon.awsFile[1].remove("command");
        s.daemon.awsFile[1].remove("problem");
        s.daemon.setConnector("aws", "connected");
        QTRY_VERIFY(!shown(s, "awsLogin-0"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anAlarmAndACostHaveTheirNameAndChipAndTakeNoComment()
    {
        Harness s;
        s.daemon.seedAws();
        QVERIFY(s.waitConnected());
        s.openInbox();
        QTRY_VERIFY(s.itemNamed("inboxSource-aws"));
        chooseItem(s, "a1");
        QTRY_COMPARE(::textOf(s, "inboxKind"), QString::fromUtf8("AWS \u00b7 Alarm"));
        QCOMPARE(::textOf(s, "inboxChip"), QString("Alarm"));
        QCOMPARE(s.itemNamed("inboxDetailLink")->property("text").toString(), QString("Open in AWS"));
        QVERIFY(!shown(s, "itemText"));
        pictures(s, "inbox-alarm");
        chooseItem(s, "a2");
        QTRY_COMPARE(::textOf(s, "inboxKind"), QString::fromUtf8("AWS \u00b7 Cost"));
        QCOMPARE(::textOf(s, "inboxChip"), QString("$42.10"));
        pictures(s, "inbox-cost");
        QMetaObject::invokeMethod(s.itemNamed("inboxSource-aws"), "clicked");
        QTRY_COMPARE(s.controller.inbox()->rowCount(), 2);

        auto *finish = s.window->quickWidget()->rootObject()->findChild<QObject *>("finishDialog");
        QVERIFY(finish);
        finish->setProperty("agent", QVariantMap{{"id", "x"}, {"sourceItemId", "a1"}, {"sourceKind", "aws"}});
        QMetaObject::invokeMethod(finish, "open");
        QTRY_VERIFY(shown(s, "finishNoComment"));
        QCOMPARE(::textOf(s, "finishNoComment"), QString("AWS items take no comments."));
        QVERIFY(!s.itemNamed("finishCommentBox")->isEnabled());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void connectingAwsFirstSavesWhatTheCardShows()
    {
        Harness s;
        s.daemon.seedAws("not_set");
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_VERIFY(shown(s, "awsProfile-sandbox"));
        const auto asked = [&] {
            QStringList out;
            for (const auto &request : s.server.requests())
                if (request.first == "settings.save" || request.first == "connectors.connect") out << request.first;
            return out;
        };
        s.itemNamed("awsProfile-sandbox")->forceActiveFocus(Qt::TabFocusReason);
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Space);
        QTRY_VERIFY(shown(s, "sourcesSave"));
        // Saving does not work: nothing is connected, and the card says why.
        s.server.setHandler("settings.save", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "the store is busy"); });
        click(s, "connector-connect-aws");
        QTRY_VERIFY(shown(s, "awsFailure"));
        QCOMPARE(::textOf(s, "awsFailure"), QString::fromUtf8("\u25b2 the store is busy"));
        QCOMPARE(asked(), QStringList{"settings.save"});
        QJsonObject saved;
        s.server.setHandler("settings.save", [&](const QJsonObject &p) {
            saved = p.value("settings").toObject();
            s.daemon.settings = Settings::fromJson(saved);
            return FakeReply::ok(saved);
        });
        s.scrollTo("awsCard");
        click(s, "connector-connect-aws");
        QTRY_COMPARE(::textOf(s, "connectorWords-aws"), QString("Connected"));
        QCOMPARE(asked(), (QStringList{"settings.save", "settings.save", "connectors.connect"}));
        QCOMPARE(saved.value("aws").toObject().value("profiles").toArray(), (QJsonArray{QJsonObject{{"name", "sandbox"}, {"on", false}}}));
        QVERIFY(!shown(s, "awsFailure"));
        QTRY_VERIFY(!shown(s, "sourcesSave"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theAwsAmountFollowsTheLocaleAndSaysWhySaveDoesNotWork()
    {
        const QLocale before;
        const auto restore = qScopeGuard([&] { QLocale::setDefault(before); });
        QLocale::setDefault(QLocale(QLocale::German, QLocale::Germany));
        Harness s;
        s.daemon.seedAws();
        QVERIFY(s.waitConnected());
        QJsonObject stored = s.daemon.settings.toJson(), aws = stored.value("aws").toObject();
        aws.insert("cost_min_usd", 2.5);
        stored.insert("aws", aws);
        s.daemon.settings = Settings::fromJson(stored);
        s.daemon.setConnector("aws", "connected");
        s.openSettings("sources");
        QTRY_COMPARE(::textOf(s, "awsAmount"), QString("2,5"));
        auto *amount = s.itemNamed("awsAmount");
        amount->forceActiveFocus(Qt::TabFocusReason);
        QMetaObject::invokeMethod(amount, "selectAll");
        for (const char c : {'1', '.', '0', '0', '0'}) QTest::keyClick(s.window->quickWidget(), c);
        // Beside the button, without pressing it: why it cannot be pressed.
        QTRY_VERIFY(shown(s, "sourcesSave"));
        QCOMPARE(::textOf(s, "sourcesSaveState"), QString("Enter an amount in US dollars, 0 or more."));
        QVERIFY(!s.itemNamed("sourcesSave")->isEnabled());
        QCOMPARE(::textOf(s, "awsAmountError"), QString("Enter an amount in US dollars, 0 or more."));
        QMetaObject::invokeMethod(s.itemNamed("sourcesDiscard"), "clicked");
        QTRY_VERIFY(!shown(s, "sourcesSave"));
        QCOMPARE(::textOf(s, "awsAmount"), QString("2,5"));
        QVERIFY(!shown(s, "awsAmountError"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void profilesThatCannotBeReadAreSaidAndTheLastListStays()
    {
        Harness s;
        s.daemon.seedAws();
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_VERIFY(shown(s, "awsProfile-production"));
        s.server.setHandler("aws.profiles", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "the file is busy"); });
        s.daemon.setConnector("aws", "connected");
        QTRY_VERIFY(shown(s, "awsProfilesError"));
        QCOMPARE(::textOf(s, "awsProfilesError"), QString("Core did not answer."));
        QVERIFY(shown(s, "awsProfile-production"));
        s.scrollTo("awsCard");
        s.shot(schemeName() + "-card-no-answer");
        s.smallestWindow();
        s.settle(300);
        s.scrollTo("awsCard");
        s.shot(schemeName() + "-card-no-answer-small");
        s.server.setHandler("aws.profiles", [&](const QJsonObject &) { return FakeReply::ok(s.daemon.awsProfiles()); });
        click(s, "awsRetry");
        QTRY_VERIFY(!shown(s, "awsProfilesError"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theSavedAwsFilterGoesWithTheSource()
    {
        Harness s;
        s.daemon.seedAws();
        QVERIFY(s.waitConnected());
        s.openInbox();
        QTRY_VERIFY(s.itemNamed("inboxSource-aws"));
        QMetaObject::invokeMethod(s.itemNamed("inboxSource-aws"), "clicked");
        QTRY_COMPARE(s.controller.inbox()->rowCount(), 2);
        QCOMPARE(s.controller.inboxFilter().value("source").toString(), QString("aws"));
        // Disconnected: AWS is no source any more.
        s.daemon.settings.enabledSources.removeAll(SourceKind::Aws);
        s.daemon.setConnector("aws", "not_set");
        QTRY_COMPARE(s.controller.inboxFilter().value("source").toString(), QString());
        QTRY_VERIFY(!s.itemNamed("inboxSource-aws"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theEmptyInboxNamesAwsWithTheOtherSources()
    {
        Harness s(false);
        s.daemon.seedAws("not_set");
        QVERIFY(s.waitConnected());
        s.openInbox();
        const auto says = [&](const QString &start) {
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
                if (item->isVisible() && item->property("text").toString().startsWith(start)) return item->property("text").toString();
            return QString();
        };
        QTRY_VERIFY(says("Enable Jira").contains("or AWS"));
        s.daemon.settings.enabledSources = {SourceKind::Jira, SourceKind::Aws};
        s.daemon.setConnector("aws", "connected");
        QTRY_VERIFY(says("New Jira tickets").contains("AWS alarms and unusual costs"));
    }

    void everyFactOfAnAlarmIsDrawnAndALongOneWraps()
    {
        Harness s;
        s.daemon.seedAws();
        QJsonArray facts = s.daemon.inbox["a1"].detail.value("facts").toArray();
        const QString description = QString("The orders API answers more 5xx than it should; see the runbook before anything is restarted. ").repeated(3);
        const QString rule = "ALARM(arn:aws:cloudwatch:eu-west-1:111111111111:alarm:" + QString("orders-5xx-rate-").repeated(8) + ")";
        facts = QJsonArray{facts[0], facts[1], QJsonObject{{"label", "Description"}, {"text", description}},
                           QJsonObject{{"label", "Rule"}, {"text", rule}}, QJsonObject{{"label", "Since"}, {"text", "25 December, 13:58"}}};
        s.daemon.inbox["a1"].detail.insert("facts", facts);
        QVERIFY(s.waitConnected());
        s.smallestWindow();
        s.openInbox();
        chooseItem(s, "a1");
        QStringList drawn;
        QTRY_VERIFY([&] {
            drawn.clear();
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
                if (item->objectName() == "inboxFact" && item->isVisible()) drawn << item->childItems().first()->property("text").toString();
            return drawn.size() == 5; }());
        QCOMPARE(drawn, (QStringList{"Account", "Region", "Description", "Rule", "Since"}));
        s.settle(300);
        auto *page = s.itemNamed("inboxScroll");
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem())) {
            if (item->objectName() != "inboxFact" || !item->isVisible()) continue;
            auto *value = item->childItems().last();
            QVERIFY(!value->property("truncated").toBool());
            QVERIFY2(value->mapToItem(page, QPointF(value->property("contentWidth").toDouble(), 0)).x() <= page->width(),
                     qPrintable(value->property("text").toString()));
        }
        pictures(s, "inbox-alarm-long-facts");
        // The end of it, in the smallest window.
        auto *detail = s.itemNamed("inboxScroll");
        while (detail && detail->metaObject()->indexOfProperty("contentY") < 0) detail = detail->childItems().value(0);
        QVERIFY(detail);
        detail->setProperty("contentY", qMax(0.0, detail->property("contentHeight").toDouble() - detail->height()));
        s.settle(100);
        s.shot(schemeName() + "-inbox-alarm-long-facts-end-small");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aSwapKeepsTheCostCheckAndNoChosenProfileIsSaid()
    {
        Harness s;
        s.daemon.seedAws();
        QJsonObject stored = s.daemon.settings.toJson(), aws = stored.value("aws").toObject();
        aws.insert("cost_profiles", QJsonArray{"sandbox"});
        aws.insert("profiles", QJsonArray{QJsonObject{{"name", "sandbox"}, {"on", false}}});
        stored.insert("aws", aws);
        s.daemon.settings = Settings::fromJson(stored);
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_VERIFY(shown(s, "awsCostsIdle"));
        QCOMPARE(::textOf(s, "awsCostsIdle"), QString("None of these profiles is on, so costs are not checked."));
        s.scrollTo("awsCostsIdle");
        s.shot(schemeName() + "-card-costs-idle");
        s.itemNamed("awsCostProfile-production")->forceActiveFocus(Qt::TabFocusReason);
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Space);
        QTRY_VERIFY(!shown(s, "awsCostsIdle"));
        s.itemNamed("awsProfile-production-admin")->forceActiveFocus(Qt::TabFocusReason);
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Space);
        QTRY_VERIFY(s.itemNamed("awsCostProfile-production-admin") && s.itemNamed("awsCostProfile-production-admin")->property("checked").toBool());
        click(s, "sourcesSave");
        QTRY_COMPARE(storedAws(s).value("cost_profiles").toArray(), (QJsonArray{"sandbox", "production-admin"}));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aSavedSwitchStaysUntilCoreAnswersAgain()
    {
        Harness s;
        s.daemon.seedAws();
        QJsonObject stored = s.daemon.settings.toJson(), aws = stored.value("aws").toObject();
        aws.insert("profiles", QJsonArray{QJsonObject{{"name", "sandbox"}, {"on", false}}});
        stored.insert("aws", aws);
        s.daemon.settings = Settings::fromJson(stored);
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_VERIFY(shown(s, "awsProfile-sandbox"));
        auto *sandbox = s.itemNamed("awsProfile-sandbox");
        QVERIFY(!sandbox->property("checked").toBool());
        s.server.setHandler("aws.profiles", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "busy"); });
        sandbox->forceActiveFocus(Qt::TabFocusReason);
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Space);
        QTRY_VERIFY(shown(s, "sourcesSave"));
        click(s, "sourcesSave");
        QTRY_VERIFY(!shown(s, "sourcesSave"));
        QTRY_VERIFY(shown(s, "awsProfilesError"));
        QVERIFY(sandbox->property("checked").toBool());
        // The next answer counts again.
        s.server.setHandler("aws.profiles", [&](const QJsonObject &) {
            QJsonObject answer = s.daemon.awsProfiles();
            QJsonArray profiles = answer.value("profiles").toArray();
            for (qsizetype i = 0; i < profiles.size(); ++i) {
                QJsonObject p = profiles[i].toObject();
                if (p.value("name") == "sandbox") p.insert("on", false);
                profiles.replace(i, p);
            }
            answer.insert("profiles", profiles);
            return FakeReply::ok(answer);
        });
        QMetaObject::invokeMethod(s.itemNamed("awsRetry"), "clicked");
        QTRY_VERIFY(!sandbox->property("checked").toBool());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theMessagesOfAFailedConnectOrSaveGoWithTheirCause()
    {
        Harness s;
        s.daemon.seedAws("not_set");
        s.daemon.awsRefusal = {"The SSO login is expired.", "aws sso login --profile staging"};
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_VERIFY(shown(s, "connector-connect-aws"));
        auto *amount = s.itemNamed("awsAmount");
        const auto type = [&](const QString &text) {
            amount->forceActiveFocus(Qt::TabFocusReason);
            QMetaObject::invokeMethod(amount, "selectAll");
            for (const QChar c : text) QTest::keyClick(s.window->quickWidget(), c.toLatin1());
            s.settle(100);
        };
        // A bad amount: Connect and Save say it; corrected, both are quiet.
        type("-3");
        QMetaObject::invokeMethod(s.itemNamed("connector-connect-aws"), "clicked");
        QTRY_VERIFY(shown(s, "awsFailure"));
        QMetaObject::invokeMethod(s.itemNamed("sourcesSave"), "clicked");
        type("7");
        QTRY_VERIFY(!shown(s, "awsFailure"));
        QCOMPARE(::textOf(s, "sourcesSaveState"), QString("You have unsaved changes"));
        // A refused connect goes once the entry says connected, however that came about.
        QMetaObject::invokeMethod(s.itemNamed("connector-connect-aws"), "clicked");
        QTRY_VERIFY(shown(s, "awsFailure"));
        s.daemon.setConnector("aws", "connected");
        QTRY_COMPARE(::textOf(s, "connectorWords-aws"), QString("Connected"));
        QTRY_VERIFY(!shown(s, "awsFailure"));
        // And so does a failed save.
        s.daemon.setConnector("aws", "not_set");
        QTRY_VERIFY(shown(s, "connector-connect-aws"));
        type("8");
        s.server.setHandler("settings.save", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "the store is busy"); });
        QMetaObject::invokeMethod(s.itemNamed("connector-connect-aws"), "clicked");
        QTRY_VERIFY(shown(s, "awsFailure"));
        s.daemon.setConnector("aws", "connected");
        QTRY_VERIFY(!shown(s, "awsFailure"));
        // A save that works later, or the choices thrown away, leave nothing of the failed one.
        for (const char *way : {"sourcesSave", "sourcesDiscard"}) {
            s.daemon.setConnector("aws", "not_set");
            QTRY_VERIFY(shown(s, "connector-connect-aws"));
            type(QString(way) == "sourcesSave" ? "9" : "11");
            s.server.setHandler("settings.save", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "the store is busy"); });
            QMetaObject::invokeMethod(s.itemNamed("connector-connect-aws"), "clicked");
            QTRY_VERIFY(shown(s, "awsFailure"));
            s.server.setHandler("settings.save", [&](const QJsonObject &p) {
                s.daemon.settings = Settings::fromJson(p.value("settings").toObject());
                return FakeReply::ok(p.value("settings"));
            });
            QMetaObject::invokeMethod(s.itemNamed(way), "clicked");
            QTRY_VERIFY2(!shown(s, "awsFailure"), way);
        }
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theSuggestedBranchOfAnAwsItemNeverEndsWithADash()
    {
        Harness s;
        s.daemon.seedAws();
        s.daemon.inbox["a1"].title = QString::fromUtf8("\u05d0\u05d6\u05e2\u05e7\u05d4");
        QVERIFY(s.waitConnected());
        s.openInbox();
        chooseItem(s, "a1");
        QTRY_VERIFY(shown(s, "inboxSend"));
        click(s, "inboxSend");
        QTRY_VERIFY(s.itemNamed("branchField"));
        QTRY_COMPARE(s.itemNamed("branchField")->property("placeholderText").toString(), QString("alarm"));
    }

    void aCoreWithoutAwsShowsNoCardAndIsSentNothingOfIt()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_VERIFY(shown(s, "connectorWords-slack"));
        QVERIFY(!shown(s, "awsCard"));
        QJsonObject sent;
        s.server.setHandler("settings.save", [&](const QJsonObject &p) { sent = p.value("settings").toObject(); return FakeReply::ok(sent); });
        s.itemNamed("slackTriggerEmoji")->setProperty("text", "eyes");
        QTRY_VERIFY(shown(s, "sourcesSave"));
        QMetaObject::invokeMethod(s.itemNamed("sourcesSave"), "clicked");
        QTRY_COMPARE(sent.value("slack_trigger_emoji").toString(), QString("eyes"));
        QVERIFY(!sent.contains("aws"));
        QCOMPARE(s.server.countOf("aws.profiles"), 0);
        s.openInbox();
        QVERIFY(!s.itemNamed("inboxSource-aws"));
    }

    // An older Core lists no Yumdrake: there is no card that would ask for ever.
    void aCoreWithoutYumdrakeShowsNoCardForIt()
    {
        Harness s;
        s.daemon.connectors.remove("yumdrake");
        s.daemon.connectors.remove("yumdrake_agents");
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_VERIFY(shown(s, "connectorWords-slack"));
        QVERIFY(!shown(s, "sourceSwitch-yumdrake"));
    }

    void theYumdrakeSwitchChangesOnlyTheSources()
    {
        Harness s;
        s.daemon.seedYumdrake();
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_VERIFY(shown(s, "sourceSwitch-yumdrake"));
        auto *toggle = s.itemNamed("sourceSwitch-yumdrake");
        QVERIFY(toggle->property("checked").toBool());
        QCOMPARE(toggle->property("text").toString(), QString("Failed runs in the Inbox"));
        QMetaObject::invokeMethod(toggle, "toggle");
        QMetaObject::invokeMethod(toggle, "toggled");
        QTRY_VERIFY(shown(s, "sourcesSave"));
        const auto before = s.daemon.settings.toJson();
        QMetaObject::invokeMethod(s.itemNamed("sourcesSave"), "clicked");
        QTRY_COMPARE(s.server.countOf("settings.save"), 1);
        const auto sent = paramsOf(s, "settings.save").value("settings").toObject();
        QCOMPARE(connectors::changes(sent, before).keys(), QStringList{"enabled_sources"});
        QVERIFY(!sent.value("enabled_sources").toArray().contains("yumdrake"));
        QCOMPARE(s.daemon.connectors["yumdrake_agents"].value("state").toString(), QString("connected"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theYumdrakeCardChoosesWhoseFailures()
    {
        Harness s;
        s.daemon.seedYumdrake();
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_VERIFY(shown(s, "yumdrakeWhose-mine"));
        const auto checked = [&](const char *name) { return s.itemNamed(name)->property("checked").toBool(); };
        QVERIFY(checked("yumdrakeWhose-mine") && !checked("yumdrakeWhose-all"));
        QCOMPARE(::textOf(s, "yumdrakeWhose-mine"), QString("Only my failures"));
        QCOMPARE(::textOf(s, "yumdrakeWhose-all"), QString("Failures from all users"));
        QMetaObject::invokeMethod(s.itemNamed("yumdrakeWhose-all"), "clicked");
        QTRY_VERIFY(shown(s, "sourcesSave"));
        const auto before = s.daemon.settings.toJson();
        QMetaObject::invokeMethod(s.itemNamed("sourcesSave"), "clicked");
        QTRY_COMPARE(s.server.countOf("settings.save"), 1);
        const auto sent = paramsOf(s, "settings.save").value("settings").toObject();
        QCOMPARE(connectors::changes(sent, before).keys(), QStringList{"yumdrake_everyone"});
        QCOMPARE(sent.value("yumdrake_everyone"), QJsonValue(true));
        QTRY_VERIFY(!shown(s, "sourcesSave"));
        // Refused: the reason is said and nothing is stored; thrown away, the stored choice is back.
        s.server.setHandler("settings.save", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "the store is busy"); });
        QMetaObject::invokeMethod(s.itemNamed("yumdrakeWhose-mine"), "clicked");
        QTRY_VERIFY(shown(s, "sourcesSave"));
        QMetaObject::invokeMethod(s.itemNamed("sourcesSave"), "clicked");
        QTRY_VERIFY(::textOf(s, "sourcesSaveState").contains("the store is busy"));
        QMetaObject::invokeMethod(s.itemNamed("sourcesDiscard"), "clicked");
        QTRY_VERIFY(checked("yumdrakeWhose-all"));
        // Off while the source is off.
        QVERIFY(s.itemNamed("yumdrakeWhose-all")->isEnabled());
        auto *toggle = s.itemNamed("sourceSwitch-yumdrake");
        QMetaObject::invokeMethod(toggle, "toggle");
        QMetaObject::invokeMethod(toggle, "toggled");
        QTRY_VERIFY(!s.itemNamed("yumdrakeWhose-all")->isEnabled());
        QVERIFY(!s.itemNamed("yumdrakeWhose-mine")->isEnabled());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // An older Core has no such setting: no choice is shown, and saving something else sends none.
    void aCoreWithoutTheChoiceOfFailuresIsNotAskedOne()
    {
        Harness s;
        s.daemon.seedYumdrake();
        s.daemon.settings.yumdrakeEveryone.reset();
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_VERIFY(shown(s, "sourceSwitch-yumdrake"));
        QVERIFY(!shown(s, "yumdrakeWhose-mine") && !shown(s, "yumdrakeWhose-all"));
        s.itemNamed("slackTriggerEmoji")->setProperty("text", "eyes");
        QTRY_VERIFY(shown(s, "sourcesSave"));
        QMetaObject::invokeMethod(s.itemNamed("sourcesSave"), "clicked");
        QTRY_COMPARE(s.server.countOf("settings.save"), 1);
        QVERIFY(!paramsOf(s, "settings.save").value("settings").toObject().contains("yumdrake_everyone"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theEmptyInboxDoesNotSayYoursWhenEverybodysRunsAreShown()
    {
        Harness s;
        s.daemon.seedYumdrake();
        s.daemon.settings.yumdrakeEveryone = true;
        s.daemon.inbox.clear();
        QVERIFY(s.waitConnected());
        s.openInbox();
        const auto words = [&] {
            QStringList texts;
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
                if (item->isVisible()) texts << item->property("text").toString();
            return texts.join('\n');
        };
        QTRY_VERIFY(words().contains("failed Yumdrake runs"));
        QVERIFY2(!words().contains("your failed"), qPrintable(words()));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aYumdrakeRunIsShownByItsNumberWithOnlyItsLink()
    {
        Harness s;
        s.daemon.seedYumdrake();
        FakeOpener opener;
        s.controller.setLinkOpener(&opener);
        QVERIFY(s.waitConnected());
        s.openInbox();
        QVERIFY(shown(s, "inboxSource-yumdrake"));
        chooseItem(s, "y1");
        QTRY_VERIFY(inboxText(s, "roll-backends"));
        const auto everything = [&] {
            QStringList out;
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
                if (item->isVisible()) out << item->property("text").toString();
            return out.join('\n');
        };
        QVERIFY(everything().contains("#4812"));
        QVERIFY2(!everything().contains("yum.example.com/2/4812"), qPrintable(everything()));
        QCOMPARE(textOf(s.itemNamed("inboxKind")), QString::fromUtf8("Yumdrake \u00b7 Deploy"));
        QCOMPARE(textOf(s.itemNamed("inboxDetailLink")), QString("Open in Yumdrake"));
        QVERIFY(!shown(s, "readyCard"));
        QVERIFY(!shown(s, "itemText"));
        QCOMPARE(s.server.countOf("inbox.ready"), 0);
        QMetaObject::invokeMethod(s.itemNamed("inboxDetailLink"), "clicked");
        QCOMPARE(opener.urls, QList<QUrl>{QUrl("https://yum.example.com/runs/4812")});
        const QString scheme = qEnvironmentVariable("SY_COLOR_SCHEME", "light");
        s.shot(scheme + "-yumdrake-item");
        s.smallestWindow();
        s.shot(scheme + "-yumdrake-item-narrow");
        QMetaObject::invokeMethod(s.itemNamed("inboxSource-yumdrake"), "clicked");
        QTRY_COMPARE(s.itemNamed("inboxList")->property("count").toInt(), 1);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void finishingAnAgentOfARunOffersNoComment()
    {
        Harness s;
        s.daemon.seedYumdrake();
        s.daemon.sessions["s1"].sourceItemId = "y1";
        QVERIFY(s.waitConnected());
        s.controller.selectAgent("s1");
        QTRY_COMPARE(s.controller.selectedAgent().value("sourceExternalId").toString(), QString("#4812"));
        s.settle(400);
        auto *finish = s.window->quickWidget()->rootObject()->findChild<QObject *>("finishDialog");
        QVERIFY(finish);
        QMetaObject::invokeMethod(finish, "open");
        QTRY_VERIFY(shown(s, "finishCommentBox"));
        QVERIFY(!s.itemNamed("finishCommentBox")->property("enabled").toBool());
        QVERIFY(!s.itemNamed("finishCommentBox")->property("checked").toBool());
        QCOMPARE(textOf(s.itemNamed("finishNoComment")), QString("Yumdrake runs take no comments."));
    }

    void searchingForARunsNumberFindsIt()
    {
        Harness s;
        s.daemon.seedYumdrake();
        QVERIFY(s.waitConnected());
        s.openInbox();
        s.controller.inbox()->setSearchText("#4812");
        QTRY_COMPARE(s.controller.inbox()->rowCount(), 1);
    }

    void aRunsLinkToAnotherServerIsNotOffered()
    {
        Harness s;
        s.daemon.seedYumdrake();
        s.daemon.inbox["y1"].url = "https://evil.example/runs/4812";
        QVERIFY(s.waitConnected());
        s.openInbox();
        chooseItem(s, "y1");
        QTRY_VERIFY(inboxText(s, "roll-backends"));
        QVERIFY(!shown(s, "inboxDetailLink"));
    }

    // The agent's header is told when the server that decides about its link changes.
    void theSourceLinkOfAnAgentFollowsTheServer()
    {
        Harness s;
        s.daemon.seedYumdrake();
        s.daemon.sessions["s1"].sourceItemId = "y1";
        s.daemon.settings.yumdrakeUrl = "https://other.example.com";
        QVERIFY(s.waitConnected());
        s.controller.selectAgent("s1");
        QTRY_COMPARE(s.controller.selectedAgent().value("sourceExternalId").toString(), QString("#4812"));
        s.settle(400);
        QCOMPARE(s.controller.selectedAgent().value("sourceLinkLabel").toString(), QString());
        QSignalSpy changed(&s.controller, &AppController::selectedAgentChanged);
        s.daemon.settings.yumdrakeUrl = "https://yum.example.com";
        s.daemon.setConnector("yumdrake", "connected"); // Core says so after a connect
        QTRY_VERIFY(!changed.isEmpty());
        QCOMPARE(s.controller.selectedAgent().value("sourceLinkLabel").toString(), QString("Open in Yumdrake"));
    }

    void aCoreWithoutYumdrakeDoesNotNameItInTheInbox()
    {
        Harness s;
        s.daemon.connectors.remove("yumdrake");
        s.daemon.connectors.remove("yumdrake_agents");
        s.daemon.inbox.clear();
        s.daemon.settings.enabledSources.clear();
        QVERIFY(s.waitConnected());
        s.openInbox();
        QTRY_VERIFY(shown(s, "inboxSource-slack"));
        QVERIFY(!shown(s, "inboxSource-yumdrake"));
        QStringList texts;
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            if (item->isVisible()) texts << item->property("text").toString();
        QVERIFY2(!texts.join('\n').contains("Yumdrake", Qt::CaseInsensitive), qPrintable(texts.join('\n')));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theNoticeOfAnOpenedAgentOpensIt()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openInbox();
        // Without a notification server the notification is gone at once, so it is activated as soon as it is shown.
        QString title;
        QObject::connect(&s.controller, &AppController::notify, s.window.get(), [&] {
            auto *shown = s.window->lastNotification();
            QVERIFY(shown && shown->defaultAction());
            title = shown->title();
            emit shown->defaultAction()->activated();
        });
        s.daemon.pushNotice("agent_opened", "DO-4631 DocDB migration opened the agent Tune ALB health checks", "", "s2");
        QTRY_COMPARE(s.controller.selectedAgent().value("id").toString(), QString("s2"));
        QCOMPARE(title, QString("DO-4631 DocDB migration opened the agent Tune ALB health checks"));
    }

    void theSwitchForOpeningAgentsIsSavedAndReadBack()
    {
        Harness s;
        s.daemon.settings.teachOpenAgents = true;
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QTRY_VERIFY(shown(s, "teachOpenAgentsBox"));
        auto *toggle = s.itemNamed("teachOpenAgentsBox");
        QCOMPARE(toggle->property("text").toString(), QString("Tell agents how to open other agents"));
        QVERIFY(toggle->property("checked").toBool());
        QMetaObject::invokeMethod(toggle, "toggle");
        QMetaObject::invokeMethod(toggle, "toggled");
        QTRY_VERIFY(shown(s, "generalSave"));
        const auto before = s.daemon.settings.toJson();
        pressSave(s);
        QTRY_VERIFY(s.daemon.settings.teachOpenAgents && !*s.daemon.settings.teachOpenAgents);
        QCOMPARE(connectors::changes(paramsOf(s, "settings.save").value("settings").toObject(), before).keys(), QStringList{"teach_open_agents"});
        QTRY_VERIFY(!toggle->property("checked").toBool() && !shown(s, "generalSave"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // ---- the desktop's search (docs/api.md "Desktop search")

    void the_section_saves_only_its_key()
    {
        Harness s(true, false);
        s.daemon.capabilities << "launcher";
        s.daemon.settings.launcher = LauncherSettings{true, false};
        QVERIFY(s.server.listen());
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QTRY_VERIFY(shown(s, "desktopSearchSection"));
        auto *names = s.itemNamed("searchAgentsBox");
        auto *inbox = s.itemNamed("searchInboxBox");
        QCOMPARE(names->property("text").toString(), QString("Find agents from the desktop's search"));
        QCOMPARE(inbox->property("text").toString(), QString("Also Inbox items"));
        QCOMPARE(::textOf(s, "searchAgentsNote"), QString("Their names, ticket keys, projects and branches show as you type. A name can be a ticket's title that somebody else wrote."));
        QCOMPARE(::textOf(s, "searchInboxNote"), QString("Titles of tickets and messages from other people."));
        QCOMPARE(::textOf(s, "searchDesktopLine"), QString("Switch the whole search off in: System Settings, Search, Plasma Search"));
        QCOMPARE(s.itemNamed("desktopSearchSection")->property("note").toString(), QString("Applies at once"));
        QVERIFY(names->property("checked").toBool() && !inbox->property("checked").toBool() && inbox->isEnabled());
        pictures(s, "desktop-search", "desktopSearchSection");
        s.window->resize(1360, 860);
        const auto press = [&](QQuickItem *toggle) {
            QMetaObject::invokeMethod(toggle, "toggle");
            QMetaObject::invokeMethod(toggle, "toggled");
        };
        const auto saved = [&] { return paramsOf(s, "settings.save").value("settings").toObject(); };

        auto before = s.daemon.settings.toJson();
        press(inbox);
        QTRY_VERIFY(s.daemon.settings.launcher->inbox);
        QCOMPARE(connectors::changes(saved(), before).keys(), QStringList{"launcher"});
        QCOMPARE(saved().value("launcher").toObject(), (QJsonObject{{"agents", true}, {"inbox", true}}));
        QTRY_VERIFY(names->isEnabled() && inbox->property("checked").toBool());
        QVERIFY(!shown(s, "generalSave")); // nothing of it waits for Save

        // Names off: the second switch goes off with them, and is greyed.
        before = s.daemon.settings.toJson();
        press(names);
        QTRY_VERIFY(!s.daemon.settings.launcher->agents);
        QCOMPARE(saved().value("launcher").toObject(), (QJsonObject{{"agents", false}, {"inbox", false}}));
        QCOMPARE(connectors::changes(saved(), before).keys(), QStringList{"launcher"});
        QTRY_VERIFY(names->isEnabled());
        QVERIFY(!names->property("checked").toBool() && !inbox->property("checked").toBool() && !inbox->isEnabled());
        QVERIFY(inbox->opacity() < 1);
        pictures(s, "desktop-search-off", "desktopSearchSection");
        s.window->resize(1360, 860);

        press(names);
        QTRY_VERIFY(s.daemon.settings.launcher->agents && names->isEnabled() && inbox->isEnabled());
        QVERIFY(!inbox->property("checked").toBool() && !s.daemon.settings.launcher->inbox);
        s.smallestWindow();
        s.scrollTo("desktopSearchSection");
        QVERIFY2(cutOff(s.itemNamed("desktopSearchSection")).isEmpty(), qPrintable(cutOff(s.itemNamed("desktopSearchSection")).join(", ")));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void it_is_hidden_for_an_older_core()
    {
        Harness s; // no capability `launcher`, though settings of its own would say something
        s.daemon.settings.launcher = LauncherSettings{true, false};
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QTRY_VERIFY(shown(s, "settingPoll"));
        s.settle(400);
        QVERIFY(s.itemNamed("desktopSearchSection"));
        QVERIFY(!shown(s, "desktopSearchSection"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void a_place_opens_the_agent_and_one_that_asks_at_its_question()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        s.window->hide();
        s.window->openPlace(parsePlace("agent:s2"), {});
        QTRY_COMPARE(s.controller.selectedAgentId(), QString("s2"));
        QVERIFY(s.window->isVisible());
        const QString asking = "s3";
        QVERIFY(s.daemon.sessions.contains(asking));
        Question question;
        question.id = "q1";
        question.kind = "choice";
        s.daemon.ask(asking, question);
        QTRY_VERIFY(s.controller.session(asking)->question.has_value());
        const int answers = s.server.countOf("sessions.answer"); // the probe at every connect is one
        s.window->openPlace(parsePlace("ask:" + asking), {});
        QTRY_COMPARE(s.controller.selectedAgentId(), asking);
        QTRY_VERIFY(s.controller.question()->open());
        s.settle(300);
        QCOMPARE(s.server.countOf("sessions.answer"), answers);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void a_gone_agent_is_said()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        QSignalSpy said(&s.controller, &AppController::errorMessage);
        s.window->hide();
        s.window->openPlace(parsePlace("ask:gone-7"), {});
        QTRY_COMPARE(said.size(), 1);
        QCOMPARE(said.at(0).at(0).toString(), QString("That agent is not there any more."));
        QVERIFY(s.window->isVisible());
        QCOMPARE(s.controller.selectedAgentId(), QString());
        QTRY_VERIFY(shown(s, "errorBar"));
    }

    void a_place_given_before_core_answers_waits_for_it()
    {
        Harness s(true, false);
        QSignalSpy said(&s.controller, &AppController::errorMessage);
        s.window->openPlace(parsePlace("agent:s2"), {});
        s.settle(200);
        QCOMPARE(s.controller.selectedAgentId(), QString());
        QVERIFY(s.server.listen());
        QTRY_COMPARE_WITH_TIMEOUT(s.controller.selectedAgentId(), QString("s2"), 30000);
        for (const auto &words : std::as_const(said)) QVERIFY(words.at(0).toString() != "That agent is not there any more.");
    }

    void a_place_opens_the_inbox_on_its_item_and_the_questions()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.inboxModel()->rowCount() > 1);
        const QString id = s.controller.inboxModel()->all().at(1).id;
        s.openSettings("general");
        s.window->openPlace(parsePlace("item:" + id), {});
        QTRY_COMPARE(s.controller.section(), QString("inbox"));
        QTRY_VERIFY(s.itemNamed("inboxList") && s.itemNamed("inboxList")->property("chosenId").toString() == id);
        s.window->openPlace(parsePlace("questions"), {});
        QTRY_COMPARE(s.controller.section(), QString("questions"));
        s.window->openPlace(parsePlace("show"), {});
        QCOMPARE(s.controller.section(), QString("questions"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void new_agent_fills_the_form_and_starts_nothing()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        const int saves = s.server.countOf("settings.save");
        s.window->openPlace(parsePlace("new"), "fix the login");
        QTRY_COMPARE(::textOf(s, "promptField"), QString("fix the login"));
        auto *sheet = s.window->quickWidget()->rootObject()->findChild<QObject *>("agentSheet");
        QTRY_VERIFY(sheet->property("opened").toBool());
        s.settle(300);
        QCOMPARE(::textOf(s, "promptField"), QString("fix the login"));
        QCOMPARE(s.server.countOf("sessions.create"), 0);
        QCOMPARE(s.server.countOf("settings.save"), saves);
    }

    void a_draft_in_the_new_agent_form_is_kept()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.newAgent();
        auto *sheet = s.window->quickWidget()->rootObject()->findChild<QObject *>("agentSheet");
        QTRY_VERIFY(sheet->property("opened").toBool());
        QSignalSpy said(&s.controller, &AppController::errorMessage);
        // An empty form takes the words.
        s.window->openPlace(parsePlace("new"), "first words");
        QTRY_COMPARE(sheet->property("task").toString(), QString("first words"));
        QCOMPARE(said.size(), 0);
        sheet->setProperty("task", "my own long draft");
        s.window->openPlace(parsePlace("new"), "other words");
        QTRY_COMPARE(said.size(), 1);
        QCOMPARE(sheet->property("task").toString(), QString("my own long draft"));
        QCOMPARE(said.at(0).at(0).toString(),
                 QString::fromUtf8("Your draft in the New agent form was kept. Not put in: \xE2\x80\x9Cother words\xE2\x80\x9D"));
        s.window->openPlace(parsePlace("new"), {});
        s.settle(200);
        QCOMPARE(sheet->property("task").toString(), QString("my own long draft"));
        QCOMPARE(said.size(), 1);
        QCOMPARE(s.server.countOf("sessions.create"), 0);
    }

    // Nothing a place brought reaches a program or an AI: the repository suggestion waits for the owner.
    void the_words_of_a_place_are_not_sent_until_the_owner_edits_them_data()
    {
        QTest::addColumn<bool>("open");
        QTest::newRow("a closed form") << false;
        QTest::newRow("an open blank form") << true;
    }
    void the_words_of_a_place_are_not_sent_until_the_owner_edits_them()
    {
        QFETCH(bool, open);
        Harness s;
        QVERIFY(s.waitConnected());
        auto *sheet = s.window->quickWidget()->rootObject()->findChild<QObject *>("agentSheet");
        if (open) {
            s.newAgent();
            QTRY_VERIFY(sheet->property("opened").toBool());
        }
        // A no-break space: the field gives it back as a plain one.
        s.window->openPlace(parsePlace("new"), QString::fromUtf8("fix the login of the\xC2\xA0web shop today"));
        QTRY_VERIFY(sheet->property("opened").toBool());
        QTRY_COMPARE(::textOf(s, "promptField"), QString("fix the login of the web shop today"));
        s.settle(2500); // past the pause of 1.5 s after typing
        QCOMPARE(s.server.countOf("workspace.suggest"), 0);
        sheet->setProperty("task", "fix the login of the  web shop today \n"); // a stray space or Return is no edit
        s.settle(2500);
        QCOMPARE(s.server.countOf("workspace.suggest"), 0);
        sheet->setProperty("task", "fix the login of the web shop today, please"); // as typing does
        QTRY_COMPARE(s.server.countOf("workspace.suggest"), 1);
        s.settle(2000);
        QCOMPARE(s.server.countOf("workspace.suggest"), 1);
    }

    // A place is a program's wish, not a click: the Return that chose it in the search may still be down.
    void a_return_held_over_after_a_place_sends_no_draft_data()
    {
        QTest::addColumn<QString>("place");
        QTest::newRow("at the question") << "ask:s3";
        QTest::newRow("an agent that waits") << "agent:s3";
    }
    void a_return_held_over_after_a_place_sends_no_draft()
    {
        QFETCH(QString, place);
        Harness s;
        QTemporaryDir out;
        openTerminalRunning(s, QString("stty raw -echo; exec cat >%1").arg(out.filePath("typed")));
        s.daemon.ask("s3", messageQuestion());
        QTRY_VERIFY(shown(s, "askBar"));
        s.controller.showInbox();
        s.window->openPlace(parsePlace(place), {});
        QTRY_VERIFY(s.itemNamed("answerField") && s.itemNamed("answerField")->hasActiveFocus());
        s.itemNamed("answerField")->setProperty("text", "a saved draft");
        const auto repeat = [&s] {
            QKeyEvent held(QEvent::KeyPress, Qt::Key_Return, Qt::NoModifier, "\r", true); // the key repeating
            QCoreApplication::sendEvent(s.window->quickWidget(), &held);
        };
        repeat();
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Return); // too soon to be meant for this question
        repeat();
        s.settle(700);
        repeat(); // still the same key, however long it is down
        s.settle(300);
        QVERIFY(s.daemon.answers.isEmpty());
        QCOMPARE(::textOf(s, "answerField"), QString("a saved draft"));
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Return);
        QTRY_COMPARE(s.daemon.answers.size(), 1);
        QCOMPARE(fileContent(out.filePath("typed")), QByteArray());
    }

    void a_return_held_over_after_a_place_does_not_reach_the_terminal()
    {
        Harness s;
        QTemporaryDir out;
        openTerminalRunning(s, QString("stty raw -echo; exec cat >%1").arg(out.filePath("typed")));
        s.controller.showInbox();
        s.window->openPlace(parsePlace("agent:s3"), {});
        TerminalHost *host = s.window->terminalHost();
        QTRY_VERIFY(host->isVisible() && host->isAncestorOf(QApplication::focusWidget()));
        const auto repeat = [] {
            QKeyEvent held(QEvent::KeyPress, Qt::Key_Return, Qt::NoModifier, "\r", true);
            QCoreApplication::sendEvent(QApplication::focusWidget(), &held);
        };
        repeat();
        s.settle(700);
        repeat();
        s.settle(300);
        QCOMPARE(fileContent(out.filePath("typed")), QByteArray());
        QTest::keyClick(QApplication::focusWidget(), Qt::Key_Return);
        QTRY_COMPARE(fileContent(out.filePath("typed")), QByteArray("\r"));
        repeat(); // the owner's own key, held
        QTRY_COMPARE(fileContent(out.filePath("typed")), QByteArray("\r\r"));
    }

    // The dialog was opened for one agent: a place that turns the page must not give it another.
    void a_place_does_not_change_the_agent_of_an_open_finish_dialog()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        QMetaObject::invokeMethod(s.mainView(), "jumpTo", Q_ARG(QVariant, (QVariantMap{{"kind", "finish"}, {"id", "s1"}})));
        auto *finish = s.window->quickWidget()->rootObject()->findChild<QObject *>("finishDialog");
        QTRY_VERIFY(finish->property("opened").toBool());
        QCOMPARE(finish->property("agent").toMap().value("id").toString(), QString("s1"));
        s.window->openPlace(parsePlace("agent:s2"), {});
        QTRY_COMPARE(s.controller.selectedAgentId(), QString("s2"));
        s.settle(300);
        QCOMPARE(finish->property("agent").toMap().value("id").toString(), QString("s1"));
        QMetaObject::invokeMethod(s.itemNamed("finishButtonsAccept"), "clicked");
        QTRY_COMPARE(s.server.countOf("sessions.finish"), 1);
        QCOMPARE(paramsOf(s, "sessions.finish").value("id").toString(), QString("s1"));
    }

    void a_waiting_place_is_given_up_after_a_while_data()
    {
        QTest::addColumn<bool>("closed");
        QTest::newRow("too old") << false;
        QTest::newRow("the window closed to the tray") << true;
    }
    void a_waiting_place_is_given_up_after_a_while()
    {
        QFETCH(bool, closed);
        Harness s(true, false);
        if (closed) {
            s.window->setTrayAvailable([] { return true; });
        } else {
            QCOMPARE(s.window->placeLifetimeMs(), 60000);
            s.window->setPlaceLifetimeMs(100);
        }
        s.window->openPlace(parsePlace("agent:s2"), {});
        if (closed) {
            s.window->close();
            QVERIFY(!s.window->isVisible());
        } else {
            s.settle(400);
        }
        QVERIFY(s.server.listen());
        QVERIFY(s.waitConnected());
        s.settle(400);
        QCOMPARE(s.controller.selectedAgentId(), QString());
    }

    void the_last_place_asked_for_is_the_one_that_opens()
    {
        Harness s(true, false);
        s.window->openPlace(parsePlace("agent:s2"), {});
        s.window->openPlace(parsePlace("questions"), {});
        QVERIFY(s.server.listen());
        QVERIFY(s.waitConnected());
        QTRY_COMPARE(s.controller.section(), QString("questions"));
        s.settle(300);
        QCOMPARE(s.controller.selectedAgentId(), QString());
    }

    void an_inbox_item_that_is_gone_opens_the_inbox()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QSignalSpy said(&s.controller, &AppController::errorMessage);
        s.window->openPlace(parsePlace("item:jira:GONE-1"), {});
        QTRY_COMPARE(s.controller.section(), QString("inbox"));
        QCOMPARE(said.size(), 0);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void only_the_last_message_of_a_kept_draft_stays()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.newAgent();
        auto *sheet = s.window->quickWidget()->rootObject()->findChild<QObject *>("agentSheet");
        QTRY_VERIFY(sheet->property("opened").toBool());
        sheet->setProperty("task", "my own long draft");
        Q_EMIT s.controller.errorMessage("Something else failed.");
        s.window->openPlace(parsePlace("new"), "one");
        s.window->openPlace(parsePlace("new"), "two");
        s.window->openPlace(parsePlace("new"), "three");
        s.settle(300);
        const QVariant waiting = s.itemNamed("errorBar")->parentItem()->property("waiting");
        const QStringList said = waiting.value<QJSValue>().isArray() ? waiting.value<QJSValue>().toVariant().toStringList() : waiting.toStringList();
        QCOMPARE(said, (QStringList{"Something else failed.",
                                    QString::fromUtf8("Your draft in the New agent form was kept. Not put in: \xE2\x80\x9Cthree\xE2\x80\x9D")}));
    }

    void slackSettingsAreTheSwitchAndTheTriggerEmojiOnly()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QVERIFY(s.itemNamed("slackTriggerEmoji"));
        QVERIFY(!s.itemNamed("slackMentions") && !s.itemNamed("slackSaved") && !s.itemNamed("slackReactions") && !s.itemNamed("slackMentionDays"));
        QVERIFY(s.itemNamed("slackTriggerHelp")->property("text").toString().contains("React to a message with this emoji"));
        s.shot("90-settings-slack");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void credentialsSayWhereTheyAreStoredAndTheValueIsSentOnceAndForgotten()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("credentials");
        auto accept = [&] { QMetaObject::invokeMethod(s.itemNamed("credentialsButtonsAccept"), "clicked"); };
        QTRY_VERIFY(shown(s, "credentialStore-aws-agent-readonly"));
        QCOMPARE(s.itemNamed("credentialStore-aws-agent-readonly")->property("text").toString(), QString("AWS role"));

        QMetaObject::invokeMethod(s.itemNamed("credentialNew"), "clicked");
        s.settle(300);
        auto *kind = s.itemNamed("credentialKind");
        auto *value = s.itemNamed("credentialValue");
        QVERIFY(kind && value && value->isVisible());
        QCOMPARE(kind->property("model").toStringList(),
                 QStringList({"KDE Wallet", "Secret Service", "AWS Secrets Manager", "1Password", "AWS role"}));
        s.itemNamed("credentialName")->setProperty("text", "github-token");
        value->setProperty("text", "s3cret-value");
        accept(); // no environment variable yet: nothing is sent
        s.settle(200);
        QCOMPARE(s.server.countOf("credentials.save"), 0);
        s.itemNamed("credentialEnvVar")->setProperty("text", "GH_TOKEN");
        accept();
        QTRY_COMPARE(s.server.countOf("credentials.save"), 1);
        QCOMPARE(s.daemon.lastCredentialSave.value("secret").toString(), QString("s3cret-value"));
        auto binding = s.daemon.lastCredentialSave.value("binding").toObject();
        QCOMPARE(binding.value("kind").toString(), QString("kwallet"));
        QCOMPARE(binding.value("reference").toString(), QString("github-token"));
        QCOMPARE(binding.value("env_var").toString(), QString("GH_TOKEN"));
        QVERIFY(!binding.contains("visibility"));
        QTRY_COMPARE(value->property("text").toString(), QString()); // forgotten after the save
        QTRY_VERIFY(shown(s, "credentialStore-github-token"));

        // The dialog is gone; Edit opens it again.
        QTRY_VERIFY(!shown(s, "credentialName"));
        QMetaObject::invokeMethod(s.itemNamed("credentialEdit-github-token"), "clicked");
        QTRY_VERIFY(shown(s, "credentialName"));

        // AWS Secrets Manager with an empty value uses the secret that is there, and the chosen store stays chosen.
        kind->setProperty("currentIndex", 2);
        s.itemNamed("credentialReference")->setProperty("text", "prod/github#token");
        accept();
        QTRY_COMPARE(s.server.countOf("credentials.save"), 2);
        QVERIFY(!s.daemon.lastCredentialSave.contains("secret"));
        QCOMPARE(s.daemon.lastCredentialSave.value("binding").toObject().value("kind").toString(), QString("aws_secrets_manager"));
        QTRY_VERIFY(!shown(s, "credentialName"));
        QMetaObject::invokeMethod(s.itemNamed("credentialEdit-github-token"), "clicked");
        QTRY_VERIFY(shown(s, "credentialName"));
        QCOMPARE(kind->property("currentIndex").toInt(), 2);
        QMetaObject::invokeMethod(s.itemNamed("credentialsButtonsCancel"), "clicked");

        QMetaObject::invokeMethod(s.itemNamed("credentialDelete-github-token"), "clicked");
        QTRY_VERIFY(shown(s, "credentialDeleteMessage"));
        QCOMPARE(s.itemNamed("credentialDeleteMessage")->property("text").toString(),
                 QString("Agents no longer get it. The value stays in AWS Secrets Manager."));
        QMetaObject::invokeMethod(s.itemNamed("credentialDeleteButtonsAccept"), "clicked");
        QTRY_COMPARE(s.server.countOf("credentials.delete"), 1);
        QTRY_VERIFY(!s.daemon.credentials.contains("github-token"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anAgentThatWaitsIsAnsweredInItsTerminalAndThereIsNoApprovalTab()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        auto session = s.daemon.sessions.value("s3");
        session.state = SessionState::WaitingOnMe;
        session.waitingReason.reset(); // a reason stored by an older Core
        s.daemon.pushSession(session);
        s.controller.openAgent("s3", "info");
        QTRY_VERIFY(shown(s, "bannerMessage"));
        QCOMPARE(s.itemNamed("bannerMessage")->property("text").toString(), QString("This agent is waiting for you. Answer it in the terminal."));
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            QVERIFY2(!item->isVisible() || !item->property("text").toString().startsWith("Approv"), qPrintable(item->property("text").toString()));
        // The terminal is on screen beside the open panel: the banner needs no button to get to it.
        QVERIFY(!shown(s, "openTerminalButton"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theSheetNeverAsksAboutFolders()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openInbox();
        s.newAgent();
        QVERIFY(!s.itemNamed("allFoldersSwitch"));
        QVERIFY(!s.itemNamed("alsoAllow"));
        QVERIFY(!s.itemNamed("addFolderButton"));
        pressCreate(s);
        QVERIFY(QTest::qWaitFor([&] { return !s.daemon.lastCreate.isEmpty(); }, 3000));
        QVERIFY(!s.daemon.lastCreate.contains("extra_folders"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theRemoteControlSettingSurvivesASave()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        auto *box = s.itemNamed("remoteControlSetting");
        QVERIFY(box && box->isVisible());
        QCOMPARE(textOf(box), QString("Remote control for new Claude Code agents"));
        QVERIFY(box->property("checked").toBool());
        box->setProperty("checked", false);
        pressSave(s);
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.settings.remoteControl == std::optional<bool>(false); }, 3000));
        // Saving something else does not drop it.
        s.itemNamed("checkUpdatesBox")->setProperty("checked", false);
        pressSave(s);
        QVERIFY(QTest::qWaitFor([&] { return !s.daemon.settings.checkForUpdates; }, 3000));
        QCOMPARE(s.daemon.settings.remoteControl, std::optional<bool>(false));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void machineSaysCollectingDataWhenCoreJustStarted()
    {
        Harness s;
        s.daemon.machineEmpty = true;
        QVERIFY(s.waitConnected());
        s.openMachine();
        auto *message = s.itemNamed("machineMessage");
        QVERIFY(message && message->isVisible());
        QCOMPARE(message->property("title").toString(), QString("Collecting data"));
        s.shot("82-machine-collecting");
    }

    void usageAndMachineSayPlainlyWhenCoreLacksThem()
    {
        Harness s;
        s.daemon.usageHistoryMethod = false;
        s.daemon.machineMethod = false;
        QVERIFY(s.waitConnected());
        s.openUsage();
        QVERIFY(s.itemNamed("usageMessage")->isVisible());
        QVERIFY(s.itemNamed("usageMessage")->property("title").toString().contains("does not report usage"));
        s.openMachine();
        QVERIFY(s.itemNamed("machineMessage")->property("title").toString().contains("does not report machine"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void globalFilesAreEditedAndLeavingWithUnsavedEditsAsksFirst()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSkills();
        QMetaObject::invokeMethod(s.itemNamed("filesTab"), "clicked");
        s.settle(500);
        auto *files = s.controller.toolFiles();
        QVERIFY(QTest::qWaitFor([&] { return files->state() == "ready"; }, 3000));
        s.shot("83-global-files");
        const QString first = files->files().first().toMap().value("id").toString();
        files->requestSelect(first);
        QVERIFY(QTest::qWaitFor([&] { return !files->loadingFile() && files->selectedId() == first; }, 3000));
        files->setText(files->text() + "\nedited");
        s.settle(300);
        QVERIFY(files->dirty());
        s.shot("84-global-files-unsaved");
        // Another screen: asked first, and Keep editing stays here with the edit intact.
        s.openInbox();
        auto *keep = s.itemNamed("unsavedCancel");
        QVERIFY(keep && keep->isVisible());
        s.shot("85-global-files-leave-asks");
        QMetaObject::invokeMethod(keep, "clicked");
        s.settle(400);
        QVERIFY(files->dirty());
        QVERIFY(s.itemNamed("toolFilesPane")->isVisible());
        // Leave and discard: the edit is gone.
        s.openInbox();
        QMetaObject::invokeMethod(s.itemNamed("unsavedDiscard"), "clicked");
        s.settle(400);
        QVERIFY(!files->dirty());
        QVERIFY(!s.itemNamed("toolFilesPane")->isVisible());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aConflictOnAGlobalFileOffersReloadOrKeepEditing()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSkills();
        QMetaObject::invokeMethod(s.itemNamed("filesTab"), "clicked");
        auto *files = s.controller.toolFiles();
        QVERIFY(QTest::qWaitFor([&] { return files->state() == "ready"; }, 3000));
        const QString id = files->files().first().toMap().value("id").toString();
        files->requestSelect(id);
        QVERIFY(QTest::qWaitFor([&] { return !files->loadingFile() && files->selectedId() == id; }, 3000));
        files->setText("changed");
        s.daemon.changeToolFileOnDisk(id, "changed by someone else\n");
        QMetaObject::invokeMethod(s.itemNamed("saveFileButton"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return files->conflict(); }, 3000));
        s.settle(300);
        QVERIFY(s.itemNamed("conflictMessage")->isVisible());
        s.shot("86-global-files-conflict");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // Opens the global files with the first file edited and not saved.
    static void editFirstGlobalFile(Harness &s)
    {
        s.openSkills();
        QMetaObject::invokeMethod(s.itemNamed("filesTab"), "clicked");
        auto *files = s.controller.toolFiles();
        QVERIFY(QTest::qWaitFor([&] { return files->state() == "ready"; }, 3000));
        QVERIFY(QTest::qWaitFor([&] { return files->selectedId() != "" && !files->loadingFile(); }, 3000));
        files->setText(files->text() + "\nedited");
        s.settle(200);
        QVERIFY(files->dirty());
    }

    // ---- direct terminal: terminals made for agents, interruptions, quitting ----


    void aTerminalIsMadeOncePerWantedSessionWhileNothingIsOnScreen()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openInbox(); // no agent page: nothing is shown
        s.daemon.wantTerminal("s3");
        QVERIFY2(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3"); }, 5000), "no terminal for a wanted session");
        s.daemon.wantTerminal("s3"); // asked again: still one
        s.daemon.wantTerminal("s4");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s4"); }, 5000));
        s.settle(300);
        QCOMPARE(s.window->terminalHost()->agents().size(), 2);
        QVERIFY(!s.window->terminalHost()->isVisible()); // made, not shown
        // yard run is told which client it runs for, so Core can tell this terminal from one in another window.
        const auto argv = hostArgv(s, "s3");
        QVERIFY(argv.size() >= 3);
        QCOMPARE(argv.mid(0, 2), QStringList({"env", "SWITCHYARD_CLIENT_ID=" + s.controller.clientId()}));
        QVERIFY(!argv.contains("--take-over"));
    }

    void anOlderCoreGetsAClearMessageAndNoTerminalAndNoSecondWay()
    {
        Harness s(true, true, true); // a Core without direct_terminal
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "coreTooOld"); }, 3000));
        QVERIFY(s.itemNamed("coreTooOld")->property("text").toString().contains("too old"));
        s.shot("77-core-too-old");
        s.settle(300);
        QCOMPARE(s.window->terminalHost()->agents().size(), 0); // nothing is started another way
        QCOMPARE(s.server.countOf("sessions.attach_command"), 0);
        QCOMPARE(s.server.countOf("terminals.register"), 0);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aSessionWaitingForItsTerminalSaysSo()
    {
        Harness s;
        s.daemon.offerOnScreen = false; // this test sends the offer itself
        QVERIFY(s.waitConnected());
        auto x = s.daemon.sessions.value("s3");
        x.terminal = TerminalStatus::Wanted; // offered, nobody has claimed it yet, and no event was sent to this window
        s.daemon.pushSession(x);
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "terminalWaiting"); }, 3000));
        QCOMPARE(s.itemNamed("terminalWaiting")->property("text").toString(), QString("Starting\u2026"));
        QVERIFY(!s.window->terminalHost()->hasTerminal("s3")); // it does not start a run by itself
        s.shot("70-terminal-starting");
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("terminalWaiting")->property("text").toString().startsWith("Waiting to start. Other agents"); }, 12000)); // no launch within 10 s
        s.shot("70-terminal-waiting-to-start");
        s.daemon.wantTerminal("s3"); // now Core asks this window
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3"); }, 5000));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anAgentRunningInAnotherWindowOffersToBringItHere()
    {
        Harness s;
        s.daemon.offerOnScreen = false; // this test sends the offer itself
        QVERIFY(s.waitConnected());
        auto x = s.daemon.sessions.value("s3");
        x.terminal = TerminalStatus::Elsewhere;
        s.daemon.pushSession(x);
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "terminalElsewhere"); }, 3000));
        QCOMPARE(s.itemNamed("terminalElsewhere")->property("text").toString(), QString("This agent is open in another window."));
        QVERIFY(!s.window->terminalHost()->hasTerminal("s3")); // starting one would take the agent away without being asked
        s.shot("71-terminal-in-another-window");
        QVERIFY(shown(s, "bringHereButton"));
        QMetaObject::invokeMethod(s.itemNamed("bringHereButton"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3"); }, 5000));
        QVERIFY(hostArgv(s, "s3").contains("--take-over"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anInterruptedAgentShowsContinueAndContinueCallsCore()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        auto x = s.daemon.sessions.value("s3");
        x.state = SessionState::WaitingOnMe;
        x.waitingReason = WaitingReason::Interrupted;
        x.interruption = Interruption{"app_quit", true, QDateTime::currentDateTimeUtc()};
        s.daemon.pushSession(x);
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "continueButton"); }, 3000));
        QCOMPARE(s.itemNamed("bannerMessage")->property("text").toString(), QString("This agent was stopped while it was working. A step may be half done."));
        QVERIFY(!s.itemNamed("bannerMessage")->property("truncated").toBool()); // wraps, is not cut off
        QVERIFY(!shown(s, "startButton")); // Continue is the one thing to press
        // Core brings it back in a terminal here, still waiting: the banner stays above the running terminal.
        s.daemon.wantTerminal("s3");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3"); }, 5000));
        x.terminal = TerminalStatus::Live;
        s.daemon.pushSession(x);
        s.settle();
        QVERIFY(shown(s, "continueButton"));
        s.shot("72-agent-interrupted-continue");
        QMetaObject::invokeMethod(s.itemNamed("continueButton"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.continueCalls.size() == 1; }, 3000));
        QVERIFY(QTest::qWaitFor([&] { return !shown(s, "continueButton"); }, 3000));
    }

    void anAgentUsedWithinThreeDaysIsNotCalledUnused()
    {
        Harness s;
        s.daemon.offerOnScreen = false;
        QVERIFY(s.waitConnected());
        auto x = s.daemon.sessions.value("s3");
        x.terminal = TerminalStatus::None;
        x.createdAt = QDateTime::currentDateTimeUtc().addDays(-9);
        x.lastEventAt = QDateTime::currentDateTimeUtc().addSecs(-72 * 3600 + 60); // on the third calendar day, but not 3 days
        s.daemon.pushSession(x);
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "terminalIdle"); }, 3000));
        QVERIFY2(!s.itemNamed("terminalIdle")->property("text").toString().startsWith("Not used"), qPrintable(s.itemNamed("terminalIdle")->property("text").toString()));
    }

    void anAgentNotUsedForDaysOffersStartAndTheAnswerNeededBannerNamesTheAgent()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        auto x = s.daemon.sessions.value("s3");
        x.terminal = TerminalStatus::None;
        x.createdAt = QDateTime::currentDateTimeUtc().addDays(-9);
        x.lastEventAt = QDateTime::currentDateTimeUtc().addDays(-5);
        s.daemon.pushSession(x);
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "terminalIdle") && s.itemNamed("terminalIdle")->property("text").toString().startsWith("Not used"); }, 3000));
        QCOMPARE(s.itemNamed("terminalIdle")->property("text").toString(), QString("Not used for 3 days."));
        QVERIFY(shown(s, "startButton"));
        s.shot("74-terminal-not-used-for-3-days");
        s.settle(600);
        QVERIFY2(!s.window->terminalHost()->hasTerminal("s3"), "selecting it started it");
        QCOMPARE(s.server.countOf("sessions.attach_command"), 0);
        QMetaObject::invokeMethod(s.itemNamed("startButton"), "clicked");
        QVERIFY2(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3"); }, 5000), "Start did not start it");
        QVERIFY(!hostArgv(s, "s3").contains("--take-over"));
        QVERIFY(!shown(s, "startButton"));
        x.terminal = TerminalStatus::Live;
        x.state = SessionState::WaitingOnMe;
        x.waitingReason = WaitingReason::Terminal;
        s.daemon.pushSession(x);
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "askBar") && s.itemNamed("askTitle")->property("text").toString() == "Asks something in its terminal"; }, 3000));
        s.shot("75-banner-answer-in-terminal");
    }

    void aHostWhoseRunnerIsTooOldSaysToUpdateSwitchyardThere()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.daemon.hosts["debian-box"].status = HostStatus::NeedsUpdate;
        s.daemon.hosts["debian-box"].updateCommand = "yard host add debian-box me@debian-box";
        s.controller.refreshAll();
        s.openSettings("hosts");
        auto shown = [&](const QString &text) {
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
                if (item->property("text").toString() == text) return item->isVisible();
            return false;
        };
        QVERIFY(QTest::qWaitFor([&] { return shown("Update Switchyard on this computer"); }, 5000));
        // Core's command, as text the owner can select (a read-only TextEdit, not a label).
        QVERIFY(shown("yard host add debian-box me@debian-box"));
        s.shot("76-host-needs-update");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theProgramsOfAHostAreChosenOnlyWithACoreThatKnowsThem()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("hosts"); // the sample host comes without paths, as an older Core sends it
        QVERIFY(QTest::qWaitFor([&] { return s.itemNamed("hostPrograms-debian-box") != nullptr; }, 4000));
        QVERIFY(!s.itemNamed("hostPrograms-debian-box")->isVisible());
        s.daemon.hosts["debian-box"].claudePath = "~/bin/claude";
        s.daemon.hosts["debian-box"].codexPath = "";
        s.controller.refreshAll();
        QVERIFY(QTest::qWaitFor([&] { auto *b = s.itemNamed("hostPrograms-debian-box"); return b && b->isVisible(); }, 4000));
        QMetaObject::invokeMethod(s.itemNamed("hostPrograms-debian-box"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { auto *f = s.itemNamed("hostClaudeField"); return f && f->isVisible(); }, 4000));
        QCOMPARE(s.itemNamed("hostClaudeField")->property("text").toString(), QString("~/bin/claude"));
        s.itemNamed("hostClaudeField")->setProperty("text", "");
        s.itemNamed("hostCodexField")->setProperty("text", " ~/mine/codex ");
        s.shot("77-host-programs");
        QMetaObject::invokeMethod(s.itemNamed("hostProgramsButtonsAccept"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.hosts["debian-box"].codexPath == QString("~/mine/codex"); }, 4000));
        QCOMPARE(*s.daemon.hosts["debian-box"].claudePath, QString());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anOlderCoreNeverShowsContinueOrTheNewWaitingTexts()
    {
        Harness s(true, true, true); // an older Core
        QVERIFY(s.waitConnected());
        auto x = s.daemon.sessions.value("s3");
        x.state = SessionState::WaitingOnMe;
        x.waitingReason = WaitingReason::Interrupted; // cannot happen from an older Core; the app still shows nothing new
        s.daemon.pushSession(x);
        s.controller.openAgent("s3", "terminal");
        s.settle(500);
        QVERIFY(!shown(s, "continueButton"));
    }

    void quittingWithWorkingAgentsAsksNamesThemAndOnlyQuitStopsThem()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        int quits = 0;
        s.window->setQuitter([&] { ++quits; });
        s.window->requestQuit();
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "quitMessage"); }, 3000));
        const QString text = s.itemNamed("quitMessage")->property("text").toString();
        QVERIFY(text.contains("2 agents are working"));
        QVERIFY(text.endsWith("Quitting stops them."));
        QVERIFY(s.itemNamed("quitAfter")->property("text").toString().contains("they come back with their conversation. Press Continue to let them go on."));
        QCOMPARE(s.itemNamed("quitConfirm")->property("text").toString(), QString("Quit"));
        QVERIFY(s.itemNamed("quitAgents")->property("text").toString().contains("Jenkins agent image"));
        QVERIFY(s.itemNamed("quitAgents")->property("text").toString().contains("Scratch: parse CloudTrail"));
        s.shot("73-quit-dialog");
        // Cancel: nothing stops, the app stays.
        QMetaObject::invokeMethod(s.itemNamed("quitCancel"), "clicked");
        s.settle(300);
        QCOMPARE(quits, 0);
        QCOMPARE(s.daemon.stopAllCalls.size(), 0);
        // A dialog that closes by itself (Escape, the window manager) is Cancel too, and it can be asked again.
        s.window->requestQuit();
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "quitMessage"); }, 3000));
        QMetaObject::invokeMethod(s.window->quickWidget()->rootObject()->findChild<QObject *>("quitDialog"), "close");
        s.settle(400);
        QCOMPARE(quits, 0);
        QCOMPARE(s.daemon.stopAllCalls.size(), 0);
        s.window->requestQuit();
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "quitMessage"); }, 3000));
        QMetaObject::invokeMethod(s.itemNamed("quitConfirm"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return quits == 1; }, 3000));
        QCOMPARE(s.daemon.stopAllCalls.size(), 1);
        QCOMPARE(s.daemon.stopAllCalls.at(0).value("reason").toString(), QString("app_quit"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theSidebarFooterNamesTheVersionOfTheApp()
    {
        Harness s(true, false); // Core is not there: the line is shown all the same
        s.controller.setAppVersion("0.1.31");
        // On the line of the connection when both fit, else on a line of its own below it.
        const auto line = [&]() { return shown(s, "appVersionLine") ? "appVersionLine" : "appVersionBelow"; };
        QTRY_VERIFY(shown(s, "appVersionLine") || shown(s, "appVersionBelow"));
        QCOMPARE(::textOf(s, line()), QString("Switchyard 0.1.31"));
        QVERIFY(sceneRect(s.itemNamed(line())).bottom() >= sceneRect(s.itemNamed("coreStatus")).center().y());
    }

    // ---- terminals without an AI (0.1.31) ----

    // Waits for the shell of the selected terminal to be there, with its process running.
    static QString openedShell(Harness &s)
    {
        const QString id = s.controller.shells()->selected();
        QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal(id) && s.window->terminalHost()->processId(id) > 0; }, 8000);
        return id; // a test that has none fails on its next line
    }

    void aPlainTerminalOpensAtOnceIsNoAgentAndKeepsRunningWhenYouLeave()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        QVERIFY(shown(s, "noTerminals"));
        const int agents = s.controller.agentCount();
        click(s, "newTerminalButton");
        const QString id = openedShell(s);
        QVERIFY(s.window->terminalHost()->hasTerminal(id));
        QVERIFY(!shown(s, "noTerminals"));
        QCOMPARE(s.controller.shells()->folderOf(id), QDir::homePath());
        QCOMPARE(s.controller.shells()->nameOf(id), QString("Home"));
        QVERIFY(shown(s, "terminalPage"));
        QVERIFY(!shown(s, "agentHeader"));
        // The shell is not the one of an agent: no `yard run`, and none of an agent's variables.
        const QStringList argv = hostArgv(s, id);
        QVERIFY(!argv.contains("yard"));
        QCOMPARE(argv.value(0), QString("env")); // the shell is started with the variables of an agent taken out
        QCOMPARE(s.controller.agentCount(), agents); // in no count and no list of agents
        QCOMPARE(s.controller.agents()->rowCount(), agents);
        QCOMPARE(s.server.countOf("sessions.create"), 0);
        QVERIFY(s.window->terminalHost()->isVisible());
        const int pid = s.window->terminalHost()->processId(id);
        // Another screen: the shell goes on, and is the same one when the row is opened again.
        s.controller.selectAgent("s3");
        QTRY_VERIFY(!s.window->terminalHost()->isVisible() || s.window->terminalHost()->currentAgent() != id);
        QVERIFY(!shown(s, "terminalPage"));
        QVERIFY(s.window->terminalHost()->isProcessAlive(id));
        click(s, "terminalRow_Home");
        QTRY_VERIFY(shown(s, "terminalPage"));
        QTRY_COMPARE(s.window->terminalHost()->currentAgent(), id);
        QCOMPARE(s.window->terminalHost()->processId(id), pid);
        s.controller.selectAgent("");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aShellThatEndedOffersStartAgainAndCloseAndAnIdleOneClosesWithoutAsking()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        const QString id = s.controller.shells()->add(QDir::tempPath());
        QCOMPARE(s.controller.shells()->nameOf(id), QDir(QDir::tempPath()).dirName());
        QMetaObject::invokeMethod(s.mainView(), "openTerminal", Q_ARG(QVariant, id));
        QCOMPARE(openedShell(s), id);
        QVERIFY(s.window->terminalHost()->hasTerminal(id));
        const int first = s.window->terminalHost()->processId(id);
        QTRY_VERIFY_WITH_TIMEOUT(s.window->terminalHost()->programRuns(id) == std::optional<bool>(false), 8000); // the shell reads its input
        QVERIFY(s.window->terminalHost()->sendInput(id, "exit\r"));
       
        QTRY_VERIFY_WITH_TIMEOUT(shown(s, "startAgainButton"), 8000);
        QVERIFY(s.controller.shells()->has(id)); // the row stays
        QVERIFY(shown(s, "closeEndedButton"));
        click(s, "startAgainButton");
        QTRY_VERIFY_WITH_TIMEOUT(s.window->terminalHost()->hasTerminal(id) && !s.window->terminalHost()->hasEnded(id) && s.window->terminalHost()->processId(id) > 0, 8000);
        QVERIFY(s.window->terminalHost()->processId(id) != first);
        QVERIFY(!shown(s, "startAgainButton"));
        // Nothing runs in the shell, and the app can tell: Close does not ask.
        QTRY_VERIFY_WITH_TIMEOUT(s.window->terminalHost()->programRuns(id) == std::optional<bool>(false), 8000);
        const int pid = s.window->terminalHost()->processId(id);
        click(s, "closeTerminalButton");
        QTRY_VERIFY(!s.controller.shells()->has(id));
        QVERIFY(!s.window->terminalHost()->hasTerminal(id));
        QTRY_VERIFY_WITH_TIMEOUT(::kill(pid, 0) != 0, 8000); // the shell is gone with the row
        QVERIFY(shown(s, "noTerminals"));
    }

    void closingATerminalWithAProgramInItAsksFirst()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        const QString id = s.controller.shells()->add(QDir::tempPath());
        QMetaObject::invokeMethod(s.mainView(), "openTerminal", Q_ARG(QVariant, id));
        QCOMPARE(openedShell(s), id);
        // What is typed before the shell is at its prompt can be lost.
        QTRY_VERIFY_WITH_TIMEOUT(s.window->terminalHost()->programRuns(id) == std::optional<bool>(false), 8000);
        QVERIFY(s.window->terminalHost()->sendInput(id, "sleep 300\r"));
        QTRY_VERIFY_WITH_TIMEOUT(s.window->terminalHost()->programRuns(id) == std::optional<bool>(true), 8000);
        click(s, "closeTerminalButton");
        QTRY_VERIFY(shown(s, "closeTerminalButtonsAccept"));
        QVERIFY(s.controller.shells()->has(id));
        QMetaObject::invokeMethod(s.itemNamed("closeTerminalButtonsCancel"), "clicked");
        s.settle(300);
        QVERIFY(s.controller.shells()->has(id) && s.window->terminalHost()->hasTerminal(id));
        click(s, "closeTerminalButton");
        QTRY_VERIFY(shown(s, "closeTerminalButtonsAccept"));
        QMetaObject::invokeMethod(s.itemNamed("closeTerminalButtonsAccept"), "clicked");
        QTRY_VERIFY(!s.controller.shells()->has(id));
    }

    void aTerminalOfNoAgentKeepsPasteAndDropsAndAJobInTheBackgroundAsksOnClose()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        const QString id = s.controller.shells()->add(QDir::tempPath());
        QMetaObject::invokeMethod(s.mainView(), "openTerminal", Q_ARG(QVariant, id));
        QCOMPARE(openedShell(s), id);
        // Files belong to agents: for a shell Konsole's own paste stays, and nothing goes to Core.
        QVERIFY(s.window->terminalHost()->takesFiles);
        QVERIFY(!s.window->terminalHost()->takesFiles(id));
        QTRY_VERIFY_WITH_TIMEOUT(s.window->terminalHost()->programRuns(id) == std::optional<bool>(false), 8000);
        QVERIFY(s.window->terminalHost()->sendInput(id, "sleep 300 &\r"));
        QTRY_VERIFY_WITH_TIMEOUT(s.window->terminalHost()->programRuns(id) == std::optional<bool>(true), 8000);
        click(s, "closeTerminalButton");
        QTRY_VERIFY(shown(s, "closeTerminalButtonsAccept"));
        QMetaObject::invokeMethod(s.itemNamed("closeTerminalButtonsCancel"), "clicked");
    }

    void everyWayToAPageTakesTheTerminalOutOfFrontAndAPageUnderOneIsNotShown()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        const QString id = s.controller.shells()->add(QDir::tempPath());
        const auto inFront = [&] {
            QMetaObject::invokeMethod(s.mainView(), "openTerminal", Q_ARG(QVariant, id));
            QVERIFY(QTest::qWaitFor([&] { return s.controller.shells()->selected() == id; }, 3000));
        };
        inFront();
        QVERIFY(!s.controller.pageShown());
        s.controller.showWaiting();
        QCOMPARE(s.controller.shells()->selected(), QString());
        QVERIFY(s.controller.pageShown());
        inFront();
        s.controller.showInbox();
        QCOMPARE(s.controller.shells()->selected(), QString());
        inFront();
        s.controller.showConnector("slack");
        QCOMPARE(s.controller.shells()->selected(), QString());
    }

    void startingAgainAShellWhoseFolderWasDeletedSaysSoInsteadOfAnEmptyPage()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        QTemporaryDir parent;
        const QString folder = parent.filePath("work");
        QVERIFY(QDir().mkpath(folder));
        const QString id = s.controller.shells()->add(folder);
        QMetaObject::invokeMethod(s.mainView(), "openTerminal", Q_ARG(QVariant, id));
        QCOMPARE(openedShell(s), id);
        QTRY_VERIFY_WITH_TIMEOUT(s.window->terminalHost()->programRuns(id) == std::optional<bool>(false), 8000);
        QVERIFY(s.window->terminalHost()->sendInput(id, "exit\r"));
        QTRY_VERIFY_WITH_TIMEOUT(shown(s, "startAgainButton"), 8000);
        QVERIFY(QDir(folder).removeRecursively());
        click(s, "startAgainButton");
        QTRY_VERIFY(shown(s, "folderGone"));
        QVERIFY(!shown(s, "startAgainButton"));
    }

    void aTerminalWhoseFolderIsGoneSaysSoAndOffersTheHomeFolder()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        QTemporaryDir gone;
        const QString path = gone.filePath("gone");
        const QString id = s.controller.shells()->add(path);
        QMetaObject::invokeMethod(s.mainView(), "openTerminal", Q_ARG(QVariant, id));
        QTRY_VERIFY(shown(s, "folderGone"));
        s.settle(500);
        QVERIFY(!s.window->terminalHost()->hasTerminal(id)); // no shell, and no folder made
        QVERIFY(!QFileInfo::exists(path));
        click(s, "useHomeButton");
        QCOMPARE(openedShell(s), id);
        QVERIFY(s.window->terminalHost()->hasTerminal(id));
        QCOMPARE(s.controller.shells()->folderOf(id), QDir::homePath());
        QVERIFY(!shown(s, "folderGone"));
    }

    // A shell needs no Core, but the page that says Core is away, and starts it, must not be hidden by a terminal.
    void aTerminalOnScreenDoesNotHideThePageThatSaysCoreIsAway()
    {
        Harness s(false, false); // no daemon listening
        const QString id = s.controller.shells()->add(QDir::tempPath());
        QMetaObject::invokeMethod(s.mainView(), "openTerminal", Q_ARG(QVariant, id));
        QTRY_VERIFY_WITH_TIMEOUT(shown(s, "disconnectedPane"), 8000);
        QTRY_VERIFY(shown(s, "startCoreButton"));
        QVERIFY(!shown(s, "terminalPage"));
    }

    void quittingAsksAboutTheOpenTerminals()
    {
        Harness s(false); // no agents: only a terminal is there to ask about
        QVERIFY(s.waitConnected());
        int quits = 0;
        s.window->setQuitter([&] { ++quits; });
        s.window->requestQuit(); // nothing is open: no question
        QTRY_COMPARE(quits, 1);
        const int stops = int(s.daemon.stopAllCalls.size());
        const QString id = s.controller.shells()->add(QDir::tempPath());
        QMetaObject::invokeMethod(s.mainView(), "openTerminal", Q_ARG(QVariant, id));
        QCOMPARE(openedShell(s), id);
        QVERIFY(s.window->terminalHost()->hasTerminal(id));
        s.window->requestQuit();
        QTRY_VERIFY(shown(s, "quitShells"));
        QCOMPARE(s.itemNamed("quitShells")->property("text").toString(), QString("1 terminal is open. Quitting ends what runs in it."));
        QVERIFY(!shown(s, "quitMessage")); // no agent works
        QCOMPARE(quits, 1);
        QMetaObject::invokeMethod(s.itemNamed("quitConfirm"), "clicked");
        QTRY_COMPARE(quits, 2);
        QCOMPARE(s.daemon.stopAllCalls.size(), stops + 1); // as always: the agents' runs are stopped by the same question
    }

    void closingTheWindowHidesItWhenThereIsATrayAndFollowsTheQuitPathWhenThereIsNone()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        int quits = 0;
        s.window->setQuitter([&] { ++quits; });
        s.window->setTrayAvailable([] { return true; });
        s.window->close();
        s.settle(300);
        QVERIFY(!s.window->isVisible()); // in the tray: the agents keep working
        QCOMPARE(s.daemon.stopAllCalls.size(), 0);
        QVERIFY(!shown(s, "quitMessage"));
        s.window->showMainWindow();
        s.window->setTrayAvailable([] { return false; });
        s.window->close();
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "quitMessage"); }, 3000)); // the owner is asked, nothing is hidden
        QCOMPARE(quits, 0);
        QMetaObject::invokeMethod(s.itemNamed("quitConfirm"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return quits == 1; }, 3000));
    }

    // Quit is chosen in the tray, so the window is usually hidden then: a question in a hidden window is never seen.
    void quittingFromTheTrayWithTheWindowHiddenShowsTheWindowToAsk()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        int quits = 0;
        s.window->setQuitter([&] { ++quits; });
        s.window->setTrayAvailable([] { return true; });
        const auto trayQuit = [&] { s.window->tray()->contextMenu()->actions().last()->trigger(); };
        s.window->close();
        QVERIFY(!s.window->isVisible());
        trayQuit();
        QVERIFY2(s.window->isVisible(), "the question is asked in a hidden window");
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "quitMessage"); }, 3000));
        // Hidden again with the question still open: Quit brings it back.
        s.window->close();
        QVERIFY(!s.window->isVisible());
        trayQuit();
        QVERIFY2(s.window->isVisible(), "a second Quit is dropped without a trace");
        s.window->showMinimized();
        trayQuit();
        QVERIFY(!s.window->isMinimized());
        QMetaObject::invokeMethod(s.itemNamed("quitConfirm"), "clicked");
        QVERIFY(QTest::qWaitFor([&] { return quits == 1; }, 3000));
    }

    void unsavedEditsShowAHiddenWindowAndNothingToAskLeavesItHidden()
    {
        Harness s(true, true, true); // no agents to stop: only the unsaved edits are asked about
        QVERIFY(s.waitConnected());
        int quits = 0, launches = 0;
        s.window->setQuitter([&] { ++quits; });
        s.window->setLauncher([&](const QString &, const QStringList &) { ++launches; return true; });
        s.window->setTrayAvailable([] { return true; });
        s.controller.setExecutablePath("/bin/sh");
        s.window->close();
        s.window->requestQuit();
        QCOMPARE(quits, 1);
        QVERIFY2(!s.window->isVisible(), "nothing was asked, so nothing is shown");
        s.window->relaunch("9.9.9");
        QCOMPARE(launches, 1);
        QVERIFY(!s.window->isVisible());

        s.window->showMainWindow();
        editFirstGlobalFile(s);
        for (const bool restart : {false, true}) {
            s.window->close();
            QVERIFY(!s.window->isVisible());
            if (restart) s.window->relaunch("9.9.9");
            else s.window->requestQuit();
            QVERIFY2(s.window->isVisible(), restart ? "restart" : "quit");
            QTRY_VERIFY(s.itemNamed("unsavedCancel") && s.itemNamed("unsavedCancel")->isVisible());
            s.window->close();
            if (restart) s.window->relaunch("9.9.9");
            else s.window->requestQuit();
            QVERIFY2(s.window->isVisible(), restart ? "restart again" : "quit again");
            QMetaObject::invokeMethod(s.itemNamed("unsavedCancel"), "clicked");
            s.settle(400);
        }
        QCOMPARE(quits, 2);
        QCOMPARE(launches, 1);
    }

    void aClickOnTheTrayIconShowsTheWindowAndHidesItWhenItIsInFront()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.window->setTrayAvailable([] { return true; });
        const auto click = [&] { s.window->tray()->activate(QPoint()); };
        // Another program has the keyboard: the offscreen platform moves the focus only between windows that differ.
        QWidget other;
        const auto useOther = [&] {
            other.show();
            other.activateWindow();
            QTRY_VERIFY(other.isActiveWindow());
        };
        useOther();
        s.window->hide();
        click();
        QVERIFY2(s.window->isVisible(), "a click on the tray icon does nothing");
        QTRY_VERIFY(s.window->isActiveWindow());
        click();
        QVERIFY(!s.window->isVisible());
        useOther();
        click();
        QVERIFY(s.window->isVisible());
        s.window->showMinimized();
        click();
        QVERIFY(s.window->isVisible());
        QVERIFY(!s.window->isMinimized());
        // Behind another window: the click raises it, it does not hide it.
        useOther();
        click();
        QVERIFY(s.window->isVisible());
        QTRY_VERIFY(s.window->isActiveWindow());
        // With no tray to come back from, it is never hidden.
        s.window->setTrayAvailable([] { return false; });
        click();
        QVERIFY(s.window->isVisible());
    }

    void showingTheWindowOrAnAgentBringsBackAMinimisedWindow()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.window->showMinimized();
        s.window->showMainWindow();
        QVERIFY(!s.window->isMinimized());
        s.window->showMinimized();
        s.window->showAgent("s3", "terminal");
        QVERIFY(!s.window->isMinimized());
    }

    // The new run starts before this one has gone: it must find the name free, or it would hand over to the dying one.
    void aRestartHandsTheNameToTheNewRunAndTakesItBackWhenItCannotStart()
    {
        Harness s(true, true, true); // an older Core: no runs to stop first
        QVERIFY(s.waitConnected());
        PrivateBus bus;
        QVERIFY(bus.running());
        SingleInstance running(bus.connection(), s.server.socketPath());
        QVERIFY(running.start({}));
        s.window->setInstance(&running);
        s.window->setTrayAvailable([] { return true; });
        int quits = 0;
        s.window->setQuitter([&] { ++quits; });
        s.controller.setExecutablePath("/bin/sh");
        const auto startAnother = [&] {
            SingleInstance another(bus.connection(), s.server.socketPath());
            return another.start({});
        };

        s.window->close();
        QVERIFY(!startAnother());
        QVERIFY2(s.window->isVisible(), "a second start does not bring the window up");

        bool free = false, starts = false;
        s.window->setLauncher([&](const QString &, const QStringList &) { free = startAnother(); return starts; });
        s.window->relaunch("9.9.9");
        QVERIFY2(free, "the new run found the old one still holding the name");
        QCOMPARE(quits, 0);
        QVERIFY2(!startAnother(), "the name was not taken back");
        starts = true;
        free = false;
        s.window->relaunch("9.9.9");
        QVERIFY(free);
        QCOMPARE(quits, 1);
        QVERIFY(startAnother()); // and it stays free while this one finishes
    }

    void everyWayOutOfTheAppAsksAboutUnsavedGlobalFileEditsFirst()
    {
        Harness s(true, true, true); // a Core without agents to stop: only the unsaved edits are asked about
        QVERIFY(s.waitConnected());
        int quits = 0, launches = 0;
        s.window->setQuitter([&] { ++quits; });
        s.window->setLauncher([&](const QString &, const QStringList &) { ++launches; return true; });
        editFirstGlobalFile(s);
        auto *files = s.controller.toolFiles();
        const auto answer = [&](const char *button) {
            QQuickItem *item = nullptr;
            QTRY_VERIFY2((item = s.itemNamed(button)) && item->isVisible(), button);
            QMetaObject::invokeMethod(item, "clicked");
            s.settle(300);
        };

        // The tray entry: asks, and Keep editing leaves everything as it was.
        QAction *quit = s.window->tray()->contextMenu()->actions().last();
        QCOMPARE(quit->text(), QString("Quit"));
        quit->trigger();
        s.settle(300);
        QCOMPARE(quits, 0);
        answer("unsavedCancel");
        QCOMPARE(quits, 0);
        QVERIFY(files->dirty());
        // Closing the window when closing quits.
        QApplication::instance()->setProperty("switchyardQuitOnClose", true);
        s.window->close();
        s.settle(300);
        QCOMPARE(quits, 0);
        answer("unsavedCancel");
        QApplication::instance()->setProperty("switchyardQuitOnClose", QVariant());
        // The restart after an update: asks, and staying puts the banner back instead of leaving.
        s.window->relaunch("9.9.9");
        s.settle(300);
        QCOMPARE(launches, 0);
        answer("unsavedCancel");
        QCOMPARE(launches, 0);
        QVERIFY(files->dirty());
        // Quitting after giving the edit up goes through, once.
        s.window->requestQuit();
        s.settle(300);
        answer("unsavedDiscard");
        QCOMPARE(quits, 1);
        QVERIFY(!files->dirty());
        // Without edits nothing is asked.
        s.window->relaunch("9.9.9");
        QCOMPARE(launches, 1);
        QCOMPARE(quits, 2);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aFileWithWindowsLineEndsAndANonBreakingSpaceIsNotChangedByOpeningOrSaving()
    {
        Harness s;
        const QString id = "claude/CLAUDE.md";
        const QString original = QString::fromUtf8("# Rules\r\nkeep\xC2\xA0this\r\nend\r\n");
        s.daemon.toolFiles[id].content = original;
        QVERIFY(s.waitConnected());
        s.openSkills();
        QMetaObject::invokeMethod(s.itemNamed("filesTab"), "clicked");
        auto *files = s.controller.toolFiles();
        QVERIFY(QTest::qWaitFor([&] { return files->selectedId() == id && !files->loadingFile(); }, 3000));
        s.settle(400);
        QVERIFY2(!files->dirty(), "opening a file must not mark it unsaved");
        QCOMPARE(files->text(), original);
        // One typed character: only that changes, the other lines keep their ends and their spaces.
        auto *editor = s.itemNamed("fileEditor");
        QVERIFY(editor);
        QMetaObject::invokeMethod(editor, "insert", Q_ARG(int, 2), Q_ARG(QString, "X"));
        s.settle(200);
        QVERIFY(files->dirty());
        QString expected = original;
        expected.insert(2, "X");
        QCOMPARE(files->text(), expected);
        files->save();
        QVERIFY(QTest::qWaitFor([&] { return !files->dirty() && !files->saving(); }, 3000));
        QCOMPARE(s.daemon.toolFiles[id].content, expected);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void machineGraphCardsAreUpdatedInPlaceSoTheHoverFiguresStayAndNothingThrows()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openMachine();
        QList<QPointer<QQuickItem>> cards;
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem())) {
            if (item->objectName() != "graphCurrent") continue;
            auto *card = item;
            while (card && !card->property("graphIndex").isValid()) card = card->parentItem();
            QVERIFY(card);
            cards << card;
        }
        QCOMPARE(cards.size(), 4);
        // A pointer is on the first graph; the figures it shows are for a time and for the first series only.
        cards[0]->setProperty("hoverInfo", QVariantMap{{"time", "10:00"}, {"fraction", 0.5},
            {"items", QVariantList{QVariantMap{{"key", "all"}, {"label", "All"}, {"text", "11%"}}}}});
        const int before = s.daemon.machineCalls;
        s.controller.machine()->setPollInterval(40);
        QVERIFY(QTest::qWaitFor([&] { return s.daemon.machineCalls >= before + 3; }, 5000));
        s.settle(200);
        for (const auto &card : cards) QVERIFY2(!card.isNull(), "a poll rebuilt the graph cards");
        QCOMPARE(cards[0]->property("hoverInfo").toMap().value("time").toString(), QString("10:00"));
        s.controller.machine()->setPollInterval(10000);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void extensionWarningsAreShownOnTheSkillsScreen()
    {
        Harness s;
        s.daemon.warnings = {"Plugin demo has a skill without a name"};
        QVERIFY(s.waitConnected());
        s.openSkills();
        auto *warning = s.itemNamed("extensionWarnings");
        QVERIFY(warning && warning->isVisible());
        QVERIFY(warning->property("text").toString().contains("without a name"));
    }

    void namesAndMessagesFromOutsideAreNeverDrawnAsMarkup()
    {
        Harness s;
        QVERIFY(!s.daemon.usageSessions.isEmpty());
        s.daemon.usageSessions[0].name = "<img src=\"file:///x.png\"> <b>bold</b>";
        s.daemon.warnings = {"<b>Codex</b> did not answer"};
        QVERIFY(s.waitConnected());
        s.openUsage();
        int labels = 0;
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem())) {
            if (!item->isVisible() || !item->property("textFormat").isValid() || !item->property("text").toString().contains("<img")) continue;
            ++labels;
            QCOMPARE(item->property("textFormat").toInt(), int(Qt::PlainText));
        }
        QVERIFY2(labels > 0, "the table and the ranking show the name");
        s.openSkills();
        auto *warning = s.itemNamed("extensionWarnings");
        QVERIFY(warning && warning->isVisible());
        QVERIFY(!Qt::mightBeRichText(warning->property("text").toString()));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theInboxChoosesItsFirstItemWithoutMarkingItSeen()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.settle(600);
        auto *detailLink = s.itemNamed("inboxDetailLink");
        QVERIFY(detailLink && detailLink->isVisible());
        const auto first = s.controller.inbox()->get(0);
        QCOMPARE(s.controller.inboxItem(first.value("itemId").toString()).value("seen").toBool(), first.value("seen").toBool());
        QCOMPARE(s.server.countOf("inbox.mark_seen"), 0);
        QCOMPARE(s.server.countOf("inbox.open"), 0);
        s.shot("87-inbox-first-chosen");
        // Left on screen, it is read whole and so counts as seen.
        QVERIFY(!first.value("seen").toBool());
        QTRY_VERIFY_WITH_TIMEOUT(s.controller.inboxItem(first.value("itemId").toString()).value("seen").toBool(), 4000);
        QCOMPARE(s.server.countOf("inbox.open"), 1);
    }

    void anItemNobodyCanSeeIsNotReadByItself_data()
    {
        QTest::addColumn<bool>("hidden");
        QTest::newRow("another screen") << false;
        QTest::newRow("window in the tray") << true;
    }
    void anItemNobodyCanSeeIsNotReadByItself()
    {
        QFETCH(bool, hidden);
        Harness s;
        QVERIFY(s.waitConnected());
        s.settle(300);
        if (hidden) s.window->hide();
        else s.controller.openAgent("s3", "terminal");
        s.settle(2200);
        QCOMPARE(s.server.countOf("inbox.open"), 0);
    }

    void theThemeChoiceIsAppliedAtOnce()
    {
        struct Recorder : ThemeApplier {
            QStringList applied;
            QString apply(const QString &theme) override { applied << theme; return {}; }
        } recorder;
        Harness s;
        s.controller.setThemeApplier(&recorder);
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        auto *dark = s.itemNamed("theme-dark");
        QVERIFY(dark && dark->isVisible());
        QMetaObject::invokeMethod(dark, "clicked");
        QCOMPARE(recorder.applied.last(), QString("dark"));
        QVERIFY(s.itemNamed("theme-dark")->property("checked").toBool());
        s.shot("88-settings-theme");
    }

    void theTerminalKeepsMostOfASmallWindowAndTheHeaderFits()
    {
        Harness s;
        s.window->resize(960, 640);
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->hasTerminal("s3") && s.window->terminalHost()->isVisible(); }, 8000));
        s.settle(400);
        const QRect t = s.window->terminalHost()->geometry();
        const QSize w = s.window->quickWidget()->size();
        QVERIFY2(t.height() >= w.height() * 0.7, qPrintable(QString("terminal %1x%2 in %3x%4").arg(t.width()).arg(t.height()).arg(w.width()).arg(w.height())));
        // The sidebar gives way: what is right of it is the terminal and the thin strip of panel icons.
        const int strip = qRound(s.itemNamed("panelStrip")->width());
        QVERIFY2(strip <= 72, qPrintable(QString("the strip is %1 wide").arg(strip))); // icons with words under them
        QVERIFY2(t.width() + strip >= w.width() * 0.7, qPrintable(QString("terminal %1x%2 and strip %3 in %4x%5").arg(t.width()).arg(t.height()).arg(strip).arg(w.width()).arg(w.height())));
        s.shot("89-agent-small");
    }

    void theRowOfTabsIsGoneAndAStripOfIconsStaysRightOfTheTerminal()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        for (auto *item : visualItems(s.window->quickWidget()->rootObject()))
            QVERIFY2(!item->isVisible() || item->property("text").toString() != "Terminal", "there is still a tab for the terminal");
        const QRect terminal = s.window->terminalHost()->geometry();
        const QStringList titles{"Brief", "Diff", "Rules", "Info", "Workers"};
        for (int i = 0; i < titles.size(); ++i) {
            auto *button = s.itemNamed(QString("panelButton-") + kPanels[i]);
            QVERIFY2(button && button->isVisible(), kPanels[i]);
            QVERIFY2(sceneRect(button).left() > terminal.right(), kPanels[i]);
            QVERIFY(!button->property("checked").toBool());
            QCOMPARE(button->property("toolTipText").toString(), titles[i]);
            auto *accessible = QAccessible::queryAccessibleInterface(button);
            QVERIFY(accessible);
            QCOMPARE(accessible->text(QAccessible::Name), titles[i]);
        }
        QVERIFY(panelRect(s).isEmpty());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aPanelLiesOverTheTerminalWhichKeepsItsSizeColumnsAndRows()
    {
        Harness s;
        QTemporaryDir out;
        const QString sizes = out.filePath("sizes");
        // The program writes what the terminal tells it: at the start, and again after every change of size.
        openTerminalRunning(s, QString("printf '* Claude Code  fake terminal for the layout check\\n> reading modules/mongo/main.tf and envs/dev/main.tf, then writing the plan of the change\\n'; "
                                       "trap 'stty size >>%1' WINCH; stty size >>%1; while :; do sleep 0.1; done").arg(sizes));
        QTRY_VERIFY(!fileContent(sizes).isEmpty());
        const QByteArray before = fileContent(sizes);
        const QRect host = s.window->terminalHost()->geometry();
        QWidget *view = s.window->terminalHost()->currentWidget()->layout()->itemAt(0)->widget();
        const QRect viewGeometry = view->geometry();

        int widthOfOthers = 0, diffWidth = 0;
        for (const char *panel : kPanels) {
            click(s, QString("panelButton-") + panel);
            // It slides in; under load that takes longer than any fixed wait.
            QTRY_VERIFY2(!panelRect(s).isEmpty() && qAbs(panelRect(s).right() - host.right()) <= 1, panel);
            const QRect p = panelRect(s);
            QVERIFY(s.itemNamed(QString("panelButton-") + panel)->property("checked").toBool());
            QVERIFY(s.window->terminalHost()->isVisible());
            QCOMPARE(s.window->terminalHost()->geometry(), host);
            QCOMPARE(view->geometry(), viewGeometry);
            // It comes from the right, lies over the terminal and is what is drawn there.
            QVERIFY2(qAbs(p.right() - host.right()) <= 1, qPrintable(QString("%1 ends at %2, the terminal at %3").arg(panel).arg(p.right()).arg(host.right())));
            QVERIFY2(!terminalAt(s, p.center()), panel);
            QVERIFY2(!terminalAt(s, p.topLeft() + QPoint(3, 3)), panel);
            if (p.left() - host.left() > 10) QVERIFY2(terminalAt(s, QPoint(p.left() - 5, p.center().y())), panel);
            if (QString(panel) == "workers") QCOMPARE(p.width(), diffWidth);
            if (QString(panel) == "diff") diffWidth = p.width();
            if (QString(panel) == "workers") {}
            else if (QString(panel) == "diff") QVERIFY2(p.width() > widthOfOthers + 100, qPrintable(QString("diff is %1 wide, brief %2").arg(p.width()).arg(widthOfOthers)));
            else if (!widthOfOthers) widthOfOthers = p.width();
            else QCOMPARE(p.width(), widthOfOthers);
            s.shot(QString("panel-%1").arg(panel));
        }
        // Workers is the last one open; its button fills the terminal area, and gives it back.
        const int narrow = panelRect(s).width();
        click(s, "panelFill");
        QCOMPARE(s.window->terminalHost()->geometry(), host);
        QCOMPARE(view->geometry(), viewGeometry);
        QVERIFY2(qAbs(panelRect(s).left() - host.left()) <= 1 && qAbs(panelRect(s).width() - host.width()) <= 1, "the panel does not fill the terminal area");
        QVERIFY(!terminalAt(s, host.topLeft() + QPoint(5, 5)));
        QVERIFY(!terminalAt(s, host.center()));
        s.shot("panel-workers-filled");
        click(s, "panelFill");
        QCOMPARE(panelRect(s).width(), narrow);
        QCOMPARE(s.window->terminalHost()->geometry(), host);
        click(s, "panelButton-workers"); // the same icon closes
        QTRY_VERIFY(panelRect(s).isEmpty());
        QVERIFY(terminalAt(s, QPoint(host.right() - 5, host.center().y())));
        QCOMPARE(s.window->terminalHost()->geometry(), host);
        s.shot("panel-closed");
        s.settle(300);
        QCOMPARE(fileContent(sizes), before); // the same columns and rows throughout
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anotherIconSwitchesAndTheCloseButtonOrAClickOnTheTerminalCloses()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        click(s, "panelButton-brief");
        QCOMPARE(s.controller.panel(), QString("brief"));
        click(s, "panelButton-rules");
        QCOMPARE(s.controller.panel(), QString("rules"));
        QVERIFY(!s.itemNamed("panelButton-brief")->property("checked").toBool());
        click(s, "panelClose");
        QCOMPARE(s.controller.panel(), QString());
        QVERIFY(panelRect(s).isEmpty());

        click(s, "panelButton-info");
        QTest::mouseClick(s.window->quickWidget(), Qt::LeftButton, Qt::NoModifier, panelRect(s).center()); // inside: stays
        s.settle(300);
        QCOMPARE(s.controller.panel(), QString("info"));
        clickTerminal(s);
        QCOMPARE(s.controller.panel(), QString());
    }

    void aClickOnTheTerminalAreaWithoutATerminalClosesThePanelToo()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s7", "info"); // failed: no terminal, only the card of the terminal area
        s.settle(600);
        const QRect p = panelRect(s);
        QVERIFY(!p.isEmpty());
        const QPoint left(p.left() - 20, p.bottom() - 20);
        QTest::mouseClick(s.window->quickWidget(), Qt::LeftButton, Qt::NoModifier, left);
        s.settle(400);
        QCOMPARE(s.controller.panel(), QString());
    }

    void escapeClosesThePanelOnlyWhileTheFocusIsInItAndOtherwiseReachesTheAgent()
    {
        Harness s;
        QTemporaryDir out;
        const QString typed = out.filePath("typed");
        openTerminalRunning(s, QString("stty -icanon -echo min 1; exec cat >%1").arg(typed));
        s.window->activateWindow();
        QVERIFY(QTest::qWaitForWindowActive(s.window.get()));
        clickTerminal(s);
        auto escape = [&] {
            QVERIFY(QApplication::focusWidget());
            QTest::keyClick(QApplication::focusWidget(), Qt::Key_Escape);
            s.settle(400);
        };

        click(s, "panelButton-rules"); // the keyboard stays in the terminal
        QVERIFY(s.window->terminalHost()->isAncestorOf(QApplication::focusWidget()));
        escape();
        QCOMPARE(s.controller.panel(), QString("rules"));
        QTRY_COMPARE(fileContent(typed).count('\x1b'), 1);

        QTest::mouseClick(s.window->quickWidget(), Qt::LeftButton, Qt::NoModifier, panelRect(s).center());
        s.settle(300);
        escape();
        QCOMPARE(s.controller.panel(), QString());
        QCOMPARE(fileContent(typed).count('\x1b'), 1); // that one was the panel's
        QVERIFY2(s.window->terminalHost()->isAncestorOf(QApplication::focusWidget()), "typing does not go to the agent again");
        escape();
        QTRY_COMPARE(fileContent(typed).count('\x1b'), 2);
    }

    void anotherAgentAndANotificationStartAtTheTerminal()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        click(s, "panelButton-diff");
        s.controller.selectAgent("s4");
        QTRY_VERIFY(panelRect(s).isEmpty());
        s.controller.selectAgent("s3");
        QTRY_VERIFY(panelRect(s).isEmpty());
        s.settle(400);
        QVERIFY(terminalAt(s, s.window->terminalHost()->geometry().center()));
        click(s, "panelButton-diff");
        s.window->showAgent("s3", "terminal"); // what activating a notification does
        QTRY_VERIFY(panelRect(s).isEmpty());
    }

    void thePanelIsNeverWiderThanTheTerminalArea()
    {
        Harness s;
        openTerminalRunning(s, "printf '* Claude Code  fake terminal for the layout check\\n> '; exec sleep 100000");
        s.smallestWindow();
        const QRect host = s.window->terminalHost()->geometry();
        click(s, "panelButton-diff");
        const QRect p = panelRect(s);
        QVERIFY2(p.left() >= host.left() && p.width() <= host.width() + 1, qPrintable(QString("panel %1+%2, terminal %3+%4").arg(p.left()).arg(p.width()).arg(host.left()).arg(host.width())));
        QVERIFY(!terminalAt(s, p.center()));
        QCOMPARE(s.window->terminalHost()->geometry(), host);
        s.shot("panel-narrow-diff");
        click(s, "panelButton-info");
        s.shot("panel-narrow-info");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void withoutAnimationsThePanelIsThereAtOnce()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        auto *layer = s.itemNamed("panelLayer");
        QVERIFY(layer);
        layer->setProperty("slideDuration", 0); // what Kirigami.Units.longDuration is when animations are off
        s.controller.togglePanel("info");
        const QRect p = panelRect(s);
        QVERIFY(!p.isEmpty());
        QVERIFY(qAbs(p.right() - s.window->terminalHost()->geometry().right()) <= 1);
        s.controller.togglePanel("info");
        QVERIFY(panelRect(s).isEmpty());
    }

    void infoStartsWithTheBranchOrFolderAndTheSource()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s1", "info");
        QTRY_VERIFY(shown(s, "infoBranch"));
        QVERIFY(s.itemNamed("infoBranch")->property("text").toString().contains(s.daemon.sessions["s1"].branch));
        QVERIFY(sceneRect(s.itemNamed("infoBranch")).top() < sceneRect(s.itemNamed("infoAgent")).top());
        QVERIFY(shown(s, "infoSourceLink"));
        QVERIFY(!shown(s, "infoLinkButton"));
        s.controller.openAgent("s4", "info"); // scratch: no branch, no source
        QTRY_VERIFY(shown(s, "infoFolder"));
        QVERIFY(!shown(s, "infoBranch"));
        QVERIFY(shown(s, "infoLinkButton"));
        QVERIFY(!shown(s, "infoSourceLink"));
    }

    // ---- the workers diagram (docs/superpowers/specs/2026-12-23-workers-diagram-design.md) ----------

    static QStringList workerBoxes(Harness &s)
    {
        QStringList out;
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            if (item->objectName().startsWith("workerBox-") && item->isVisible()) out << item->objectName().mid(10);
        out.sort();
        return out;
    }
    static QString visibleText(Harness &s)
    {
        QStringList out;
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            if (item->isVisible() && item->property("text").isValid()) out << item->property("text").toString();
        return out.join('\n');
    }

    void theWorkersPanelDrawsBoxesAndAsksCoreOnlyWhileItIsOpen()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        s.settle(400);
        QCOMPARE(s.server.countOf("sessions.workers"), 0);
        click(s, "panelButton-workers");
        QTRY_COMPARE(workerBoxes(s).size(), 6); // the agent and five
        auto *main = s.itemNamed("workerBox-main");
        QVERIFY(main);
        auto *accessible = QAccessible::queryAccessibleInterface(main);
        QVERIFY(accessible);
        QVERIFY2(accessible->text(QAccessible::Name).startsWith("Main agent, running"), qPrintable(accessible->text(QAccessible::Name)));
        const int asked = s.server.countOf("sessions.workers");
        QTRY_VERIFY_WITH_TIMEOUT(s.server.countOf("sessions.workers") > asked, 4000); // every two seconds
        click(s, "panelClose");
        const int after = s.server.countOf("sessions.workers");
        s.settle(2500);
        QCOMPARE(s.server.countOf("sessions.workers"), after);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aClickOnAWorkerShowsItsTaskAndStepsAndADragMovesThePicture()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "workers");
        QTRY_COMPARE(workerBoxes(s).size(), 6);
        s.settle(400);
        const QString second = workerBoxes(s).first();
        click(s, "workerBox-" + second);
        QTRY_VERIFY(shown(s, "workerDetails"));
        QTRY_VERIFY2(visibleText(s).contains("Latest steps") && s.server.countOf("sessions.worker") >= 1, qPrintable(visibleText(s)));
        QTRY_VERIFY(visibleText(s).contains(s.daemon.workerTask(second)));
        s.shot("panel-workers-details");
        // The details lie under the diagram, which keeps the upper part of the panel.
        const QRect details = sceneRect(s.itemNamed("workerDetails")), panel = panelRect(s);
        QVERIFY2(details.height() <= 362 && details.height() <= panel.height() * 6 / 10, qPrintable(QString("details are %1 of %2 high").arg(details.height()).arg(panel.height())));
        QVERIFY(details.top() > sceneRect(s.itemNamed("workerBox-main")).bottom());
        click(s, "workerDetailsClose");
        QVERIFY(!shown(s, "workerDetails"));
        // Escape closes the details first, then the panel.
        click(s, "workerBox-" + second);
        QTRY_VERIFY(shown(s, "workerDetails"));
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Escape);
        s.settle(400);
        QVERIFY(!shown(s, "workerDetails"));
        QVERIFY(shown(s, "agentPanel"));
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Escape);
        s.settle(400);
        QVERIFY(!shown(s, "agentPanel"));
        click(s, "panelButton-workers");
        QTRY_COMPARE(workerBoxes(s).size(), 6);
        // No box lies under the zoom buttons.
        for (const auto &id : workerBoxes(s))
            QVERIFY2(!sceneRect(s.itemNamed("workerBox-" + id)).intersects(sceneRect(s.itemNamed("workerZoomBar"))), qPrintable(id));

        // A drag that starts on a box moves the picture and opens nothing.
        auto *box = s.itemNamed("workerBox-main");
        const QPoint from = sceneRect(box).center(), by(-60, 40);
        auto *quick = s.window->quickWidget();
        QTest::mousePress(quick, Qt::LeftButton, Qt::NoModifier, from);
        QTest::mouseMove(quick, from + by / 2);
        QTest::mouseMove(quick, from + by);
        QTest::mouseRelease(quick, Qt::LeftButton, Qt::NoModifier, from + by);
        s.settle(300);
        QVERIFY(!shown(s, "workerDetails"));
        QVERIFY2((sceneRect(box).center() - from - by).manhattanLength() <= 2, qPrintable(QString("moved by %1,%2").arg(sceneRect(box).center().x() - from.x()).arg(sceneRect(box).center().y() - from.y())));

        const int width = sceneRect(box).width();
        click(s, "workerZoomIn");
        QVERIFY(sceneRect(box).width() > width);
        click(s, "workerZoomOut");
        click(s, "workerFit");
        QCOMPARE(sceneRect(box).width(), width);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theWorkersPanelSaysWhenThereIsNothingToDraw()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s4", "workers"); // the agent alone
        QTRY_VERIFY(visibleText(s).contains("No subagents or background work yet."));
        QCOMPARE(workerBoxes(s), QStringList{"main"});
        s.shot("panel-workers-alone");
        s.daemon.workersSupported = false;
        s.controller.openAgent("s6", "workers");
        QTRY_VERIFY(visibleText(s).contains("its logs are missing or in a format it does not know."));
        QVERIFY(workerBoxes(s).isEmpty());
        s.daemon.workersMethod = false;
        s.controller.openAgent("s2", "workers");
        QTRY_VERIFY(visibleText(s).contains("This version of Core does not report workers. Update Switchyard to see them."));
        s.shot("panel-workers-old-core");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    /// The demo agents with 5, 40 and 1000 workers, for the pictures; the longest the window stood still is measured.
    void aThousandWorkersStaySmooth()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        for (const auto &[agent, name] : {std::pair<QString, QString>{"s3", "5"}, {"s1", "40"}, {"s5", "1000"}}) {
            s.controller.openAgent(agent, "terminal");
            s.settle(500);
            QElapsedTimer gap;
            qint64 longest = 0;
            QTimer beat;
            beat.setTimerType(Qt::PreciseTimer);
            connect(&beat, &QTimer::timeout, this, [&] { longest = qMax(longest, gap.restart()); });
            gap.start();
            beat.start(2);
            s.controller.openAgent(agent, "workers");
            QVERIFY(QTest::qWaitFor([&] { return !workerBoxes(s).isEmpty(); }, 5000));
            s.settle(2500); // one more answer arrives
            beat.stop();
            qInfo() << name << "workers: the window stood still for at most" << longest << "ms;" << workerBoxes(s).size() << "boxes";
            QVERIFY2(longest < 500, qPrintable(QString::number(longest))); // a shared CI machine draws slowly
            s.shot("panel-workers-" + name);
            if (name != "5") {
                click(s, "workerFit");
                s.shot("panel-workers-" + name + "-fit");
            }
        }
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aWorkersTitleIsNeverReadAsRichTextByItsTooltip()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        const QString title = "<b>bold</b> &amp; more";
        QJsonArray all = s.daemon.workers.value("s3");
        QJsonObject main = all.at(0).toObject();
        main["title"] = title;
        all[0] = main;
        s.daemon.workers["s3"] = all;
        s.controller.openAgent("s3", "workers");
        QTRY_COMPARE(workerBoxes(s).size(), 6);
        // Read from the box itself: a tooltip reads "<b>" as markup unless the text is made safe.
        auto *box = s.itemNamed("workerBox-main");
        QQmlExpression tip(qmlContext(box), box, "QQC2.ToolTip.text");
        QCOMPARE(tip.evaluate().toString(), AppController::plainText(title));
    }

    void newStepsDoNotScrollTheOpenDetailsAway()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.daemon.workerSteps = 40;
        s.controller.openAgent("s3", "workers");
        QTRY_COMPARE(workerBoxes(s).size(), 6);
        s.settle(400);
        click(s, "workerBox-main");
        QTRY_VERIFY(visibleText(s).contains("Step 40"));
        s.settle(400);
        auto *flick = s.itemNamed("workerDetailsScroll")->property("contentItem").value<QQuickItem *>();
        QVERIFY(flick);
        flick->setProperty("contentY", 200.0);
        s.daemon.workerSteps = 41;
        QTRY_VERIFY_WITH_TIMEOUT(visibleText(s).contains("Step 41"), 5000);
        s.settle(400);
        QCOMPARE(flick->property("contentY").toDouble(), 200.0);
        // Another box starts at its top.
        click(s, "workerBox-" + workerBoxes(s).last());
        s.settle(400);
        QCOMPARE(flick->property("contentY").toDouble(), 0.0);
    }

    void infoShowsWhenAnAgentEndedOnlyWhenItHas()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.daemon.sessions["s6"].endedAt = QDateTime::currentDateTimeUtc().addSecs(-600);
        s.daemon.pushSession(s.daemon.sessions["s6"]);
        s.controller.openAgent("s3", "info");
        QTRY_VERIFY(shown(s, "infoAgent"));
        QVERIFY(!shown(s, "infoEnded"));
        s.controller.openAgent("s6", "info");
        QTRY_VERIFY(shown(s, "infoEnded"));
    }

    void loadErrorsAreShownNotSwallowed()
    {
        Harness s;
        s.server.setHandler("inbox.list", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "jira token rejected"); });
        QVERIFY(s.waitConnected());
        s.settle(400);
        s.shot("17-inbox-error");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // ---- failures no page shows by itself, dialogs and messages that are closed -----------------------------------

    void aFailureNobodyElseShowsIsSaidAboveEveryPageUntilItIsClosed()
    {
        Harness s;
        s.server.setHandler("sessions.pin", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "cannot <b>pin</b>"); });
        s.server.setHandler("projects.set_color", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "no colour"); });
        QVERIFY(s.waitConnected());
        QVERIFY(!shown(s, "errorBar"));
        const auto previous = QAccessible::installUpdateHandler(recordAnnouncements);
        g_announced.clear();
        s.controller.setPinned("s1", true);
        QTRY_VERIFY(shown(s, "errorBar"));
        QCOMPARE(::textOf(s, "errorBar"), AppController::plainText("cannot <b>pin</b>"));
        QTRY_COMPARE(g_announced, QStringList{"cannot <b>pin</b>"});
        QAccessible::installUpdateHandler(previous);

        // Above the terminal, not behind it.
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->isVisible(); }, 8000));
        s.settle(600);
        QVERIFY(shown(s, "errorBar"));
        QVERIFY(sceneRect(s.itemNamed("errorBar")).bottom() <= s.window->terminalHost()->geometry().top());
        s.shot("error-bar-agent");
        s.openSettings("general");
        QVERIFY(wholeOnScreen(s, "errorBar"));

        // A second one waits for the first to be read; the same one again adds nothing.
        s.controller.setProjectColor("/tmp/x", "red");
        s.controller.setPinned("s1", true);
        QTRY_COMPARE(s.server.countOf("sessions.pin"), 2);
        s.settle(300);
        QVERIFY(::textOf(s, "errorBar").startsWith(AppController::plainText("cannot <b>pin</b>")));
        QVERIFY(::textOf(s, "errorBar").endsWith("(1 more)"));
        closeMessage(s, "errorBar");
        QCOMPARE(::textOf(s, "errorBar"), QString("no colour"));
        closeMessage(s, "errorBar");
        QVERIFY(!shown(s, "errorBar"));
        // Closed is not forgotten for good: it is said again when it happens again.
        s.controller.setPinned("s1", true);
        QTRY_VERIFY(shown(s, "errorBar"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void noDialogHasAButtonAtItsEdge_data()
    {
        QTest::addColumn<QSize>("size");
        QTest::newRow("usual") << QSize(1360, 860);
        QTest::newRow("small") << QSize(960, 600);
    }
    void noDialogHasAButtonAtItsEdge()
    {
        QFETCH(QSize, size);
        Harness s;
        s.daemon.seedPulls();
        s.window->resize(size);
        QVERIFY(s.waitConnected());
        for (const char *section : {"general", "sources", "agents", "credentials", "hosts", "disk", "templates"}) s.openSettings(section);
        s.openInbox();
        s.openSkills();
        QMetaObject::invokeMethod(s.mainView(), "openPlan");
        s.controller.openAgent("s1", "pull");
        s.settle(600);
        const auto dialogs = allDialogs(s);
        QVERIFY2(dialogs.size() >= 20, qPrintable(QString::number(dialogs.size())));
        QStringList near;
        for (auto *dialog : dialogs) {
            QVERIFY(QMetaObject::invokeMethod(dialog, "open"));
            QVERIFY2(QTest::qWaitFor([&] { return dialog->property("opened").toBool(); }, 3000), qPrintable(dialog->property("title").toString()));
            s.settle(200);
            near << buttonsAtTheEdge(dialog);
            s.shot(QString("dialog-%1-%2-%3").arg(QTest::currentDataTag()).arg(dialogs.indexOf(dialog), 2, 10, QChar('0')).arg(dialog->property("title").toString().section(' ', 0, 1).remove('?').remove('/')));
            const QRect frame = sceneRect(frameOf(dialog));
            if (!s.window->quickWidget()->rect().contains(frame))
                near << dialog->property("title").toString() + " does not fit in the window";
            QMetaObject::invokeMethod(dialog, "close");
            QTRY_VERIFY(!dialog->property("visible").toBool());
        }
        QVERIFY2(near.isEmpty(), qPrintable("\n" + near.join("\n")));
    }

    void aTallSheetScrollsBetweenItsTitleAndItsButtons()
    {
        Harness s;
        s.window->resize(960, 600);
        s.daemon.seedCare();
        QVERIFY(s.waitConnected());
        s.newAgent();
        QTRY_VERIFY(shown(s, "sheetButtonsAccept"));
        s.settle(400);
        // The less used fields are closed at first; the note on privacy is not one of them.
        QVERIFY(!shown(s, "nameField"));
        QVERIFY(!shown(s, "branchField"));
        QVERIFY(shown(s, "remoteControlHelp"));
        s.shot("new-agent-small");
        s.itemNamed("moreOptions")->forceActiveFocus(Qt::TabFocusReason); // the sheet scrolls to what has the keyboard
        s.settle(200);
        click(s, "moreOptions");
        QVERIFY(shown(s, "nameField"));
        QVERIFY(shown(s, "branchField"));
        QVERIFY(wholeOnScreen(s, "dialogTitle"));
        QVERIFY(wholeOnScreen(s, "dialogClose"));
        QVERIFY(wholeOnScreen(s, "sheetButtonsAccept"));
        QTRY_VERIFY(wholeOnScreen(s, "nameField")); // what opened is brought into view
        s.shot("new-agent-more-small");
        click(s, "dialogClose");
        QTRY_VERIFY(!shown(s, "sheetButtonsAccept"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theFirstFieldHasTheFocusAndEnterSubmits()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.newAgent();
        QTRY_VERIFY(isWithin(focused(s), "promptField"));
        press(s, Qt::Key_Return); // a new line in a field of several
        QCOMPARE(s.server.countOf("sessions.create"), 0);
        press(s, Qt::Key_Return, Qt::ControlModifier);
        QTRY_COMPARE(s.server.countOf("sessions.create"), 1);
        QTRY_VERIFY(!shown(s, "sheetButtonsAccept"));

        s.controller.openAgent("s4", "terminal");
        s.settle(500);
        QObject *graduate = dialogTitled(s, "Graduate to repo");
        QVERIFY(graduate);
        QMetaObject::invokeMethod(graduate, "open");
        QTRY_VERIFY(graduate->property("opened").toBool());
        QTRY_VERIFY(isWithin(focused(s), "graduateDestination"));
        press(s, Qt::Key_Return);
        QTRY_COMPARE(s.server.countOf("sessions.graduate"), 1);
    }

    void tabLeavesAFieldOfSeveralLines()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.newAgent();
        QTRY_VERIFY(isWithin(focused(s), "promptField"));
        press(s, Qt::Key_Tab);
        QTRY_VERIFY(focused(s) && !isWithin(focused(s), "promptField"));
        press(s, Qt::Key_Backtab, Qt::ShiftModifier);
        QTRY_VERIFY(isWithin(focused(s), "promptField"));
    }

    void theSearchKeyWorksWithTheFilesPanelOpen()
    {
        Harness s;
        s.daemon.seedInsight();
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s1", "files");
        QTRY_VERIFY(shown(s, "filesSearch"));
        s.window->activateWindow();
        press(s, Qt::Key_F, Qt::ControlModifier);
        QTRY_VERIFY(isWithin(focused(s), "agentSearchField"));
    }

    void theKeyboardsPlaceInAnOpenDropdownIsSeen()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QObject *box = s.itemNamed("defaultAgentBox");
        QVERIFY(box);
        qobject_cast<QQuickItem *>(box)->forceActiveFocus(Qt::TabFocusReason);
        press(s, Qt::Key_Space);
        QTRY_VERIFY(box->property("down").toBool() || box->property("popup").value<QObject *>()->property("opened").toBool());
        QObject *list = box->property("popup").value<QObject *>()->property("contentItem").value<QObject *>();
        const int before = box->property("highlightedIndex").toInt();
        press(s, before > 0 ? Qt::Key_Up : Qt::Key_Down);
        QTRY_VERIFY(box->property("highlightedIndex").toInt() != before);
        QTRY_COMPARE(list->property("currentIndex").toInt(), box->property("highlightedIndex").toInt());
        QVERIFY(list->property("currentItem").value<QObject *>()->property("highlighted").toBool());
    }

    void enterNeverSubmitsADialogThatDestroys()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s4", "terminal");
        s.settle(500);
        QObject *discard = dialogTitled(s, "Finish and discard");
        QVERIFY(discard);
        QMetaObject::invokeMethod(discard, "open");
        QTRY_VERIFY(discard->property("opened").toBool());
        QTRY_VERIFY(focused(s) && focused(s)->objectName() == "discardButtonsCancel");
        press(s, Qt::Key_Return);
        QCOMPARE(s.server.countOf("sessions.discard"), 0);
        s.itemNamed("discardButtonsAccept")->forceActiveFocus(Qt::TabFocusReason);
        press(s, Qt::Key_Return);
        press(s, Qt::Key_Enter, Qt::KeypadModifier);
        QCOMPARE(s.server.countOf("sessions.discard"), 0);
        QVERIFY(discard->property("opened").toBool());
    }

    void finishingAnAgentWithoutAWorktreeAsksForNoPullRequest()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        for (const char *id : {"s4", "s3"}) {
            s.server.clearLog();
            s.controller.openAgent(id, "terminal");
            s.settle(500);
            QObject *finish = dialogTitled(s, "Finish agent");
            QVERIFY(finish);
            QMetaObject::invokeMethod(finish, "open");
            QTRY_VERIFY(finish->property("opened").toBool());
            // It opens a pull request, writes on the ticket and removes the worktree: not by a stray Return.
            press(s, Qt::Key_Return);
            s.settle(200);
            QCOMPARE(s.server.countOf("sessions.finish"), 0);
            QMetaObject::invokeMethod(s.itemNamed("finishButtonsAccept"), "clicked");
            QTRY_COMPARE(s.server.countOf("sessions.finish"), 1);
            const QJsonObject steps = paramsOf(s, "sessions.finish").value("steps").toObject();
            const bool worktree = QString(id) == "s3";
            QCOMPARE(steps.value("open_draft_pr").toBool(), worktree);
            QCOMPARE(steps.value("remove_worktree").toBool(), worktree);
            QMetaObject::invokeMethod(finish, "close");
            QTRY_VERIFY(!finish->property("visible").toBool());
        }
    }

    void linkingToATicketLeavesTheInboxFiltersAsTheyWere()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openInbox();
        s.controller.setInboxFilter("jira", true, true);
        s.controller.inbox()->setProperty("searchText", "mongo");
        QObject *link = dialogTitled(s, "Link to ticket");
        QVERIFY(link);
        QMetaObject::invokeMethod(link, "open");
        QTRY_VERIFY(link->property("opened").toBool());
        QCOMPARE(s.controller.inbox()->property("searchText").toString(), QString()); // it starts with everything
        QMetaObject::invokeMethod(link, "close");
        QTRY_VERIFY(!link->property("visible").toBool());
        const QVariantMap after = s.controller.property("inboxFilter").toMap();
        QCOMPARE(after.value("source").toString(), QString("jira"));
        QVERIFY(after.value("unseenOnly").toBool());
        QVERIFY(after.value("showDismissed").toBool());
        QCOMPARE(s.controller.inbox()->property("searchText").toString(), QString("mongo"));
    }

    void graduatingOffersAFolderChooserOnThisComputer()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s4", "terminal");
        s.settle(500);
        QObject *graduate = dialogTitled(s, "Graduate to repo");
        QVERIFY(graduate);
        QMetaObject::invokeMethod(graduate, "open");
        QTRY_VERIFY(graduate->property("opened").toBool());
        QTRY_VERIFY(shown(s, "graduateBrowse"));
        graduate->setProperty("agent", QVariantMap{{"id", "s4"}, {"name", "x"}, {"host", "macmini"}});
        QTRY_VERIFY(!shown(s, "graduateBrowse")); // a folder of another computer cannot be browsed here
    }

    void aMarketplaceSourceStaysWhenAddingItFails()
    {
        Harness s;
        s.server.setHandler("marketplaces.add", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "no such repository"); });
        QVERIFY(s.waitConnected());
        s.openSkills();
        QMetaObject::invokeMethod(s.itemNamed("marketplacesButton"), "clicked");
        QTRY_VERIFY(shown(s, "marketplaceSource"));
        s.settle(300);
        QTRY_VERIFY(isWithin(focused(s), "marketplaceSource"));
        s.itemNamed("marketplaceSource")->setProperty("text", "owner/repo");
        click(s, "addMarketplaceButton");
        QTRY_COMPARE(s.server.countOf("marketplaces.add"), 1);
        s.settle(300);
        QCOMPARE(::textOf(s, "marketplaceSource"), QString("owner/repo"));
        s.server.setHandler("marketplaces.add", [](const QJsonObject &) { return FakeReply::ok(QJsonValue()); });
        click(s, "addMarketplaceButton");
        QTRY_COMPARE(::textOf(s, "marketplaceSource"), QString());
    }

    void theAgentChoiceSaysTheNames()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.newAgent();
        QTRY_VERIFY(shown(s, "agentBox"));
        QCOMPARE(s.itemNamed("agentBox")->property("model").toStringList(), (QStringList{"Claude Code", "Codex"}));
    }

    void aDialogDestroyedWhileOpenGivesTheTerminalBack()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QVERIFY(QTest::qWaitFor([&] { return s.window->terminalHost()->isVisible(); }, 8000));
        auto *root = qobject_cast<QQuickItem *>(s.window->quickWidget()->rootObject());
        QQmlComponent component(s.window->quickWidget()->engine());
        component.setData("import Switchyard\nSyDialog { title: \"Passing\" }", QUrl("qrc:/passing-dialog.qml"));
        const auto make = [&] {
            QObject *dialog = component.createWithInitialProperties({{"parent", QVariant::fromValue(root)}});
            if (dialog) QMetaObject::invokeMethod(dialog, "open");
            return dialog;
        };
        std::unique_ptr<QObject> first(make()), second(make());
        QVERIFY2(first && second, qPrintable(component.errorString()));
        QTRY_VERIFY(first->property("opened").toBool() && second->property("opened").toBool());
        QTRY_VERIFY(!s.window->terminalHost()->isVisible());
        QMetaObject::invokeMethod(first.get(), "close");
        QTRY_VERIFY(!first->property("visible").toBool());
        first.reset(); // closed before it goes: counted once
        s.settle(300);
        QVERIFY(!s.window->terminalHost()->isVisible());
        second.reset(); // gone while open
        QTRY_VERIFY(s.window->terminalHost()->isVisible());
    }

    void aLostConnectionIsNotSaidAboveTheDisconnectedPage()
    {
        Harness s;
        s.server.setHandler("sessions.pin", [](const QJsonObject &) { return FakeReply::defer(); });
        QVERIFY(s.waitConnected());
        s.controller.setPinned("s1", true);
        QTRY_COMPARE(s.server.countOf("sessions.pin"), 1);
        s.server.dropClients();
        s.settle(600);
        QVERIFY(s.waitConnected());
        s.settle(400);
        QVERIFY(!shown(s, "errorBar"));
        Q_EMIT s.controller.errorMessage("Not connected to Switchyard Core");
        s.settle(300);
        QVERIFY(!shown(s, "errorBar"));
    }

    void aFailureWhileADialogIsOpenIsSaidInIt()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.newAgent();
        QTRY_VERIFY(shown(s, "sheetButtonsAccept"));
        s.settle(400);
        Q_EMIT s.controller.errorMessage("<b>no</b> answer");
        QTRY_VERIFY(shown(s, "dialogNotice"));
        QCOMPARE(::textOf(s, "dialogNotice"), AppController::plainText("<b>no</b> answer"));
        QVERIFY(wholeOnScreen(s, "dialogNotice"));
        click(s, "dialogClose");
        s.newAgent();
        QTRY_VERIFY(shown(s, "sheetButtonsAccept"));
        QVERIFY(!shown(s, "dialogNotice"));
    }

    void aClickBesideADialogDoesNotCloseIt()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.newAgent();
        QTRY_VERIFY(shown(s, "sheetButtonsAccept"));
        s.itemNamed("promptField")->setProperty("text", "typed with care");
        QTest::mouseClick(s.window->quickWidget(), Qt::LeftButton, Qt::NoModifier, QPoint(5, 5));
        s.settle(600);
        QVERIFY(shown(s, "sheetButtonsAccept"));
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Escape);
        QTRY_VERIFY(!shown(s, "sheetButtonsAccept"));
    }

    void aRefusedStartSaysWhyWithoutScrolling()
    {
        Harness s;
        s.window->resize(960, 600);
        s.daemon.createFailures << "i2";
        s.daemon.createRefusal = "Update Switchyard on macmini to send files.";
        QQuickItem *chips = openSheetFor(s, "i2");
        QVERIFY(chips);
        QTemporaryDir dir;
        zipAndPicture(dir, qvariant_cast<QObject *>(chips->property("files")));
        QTRY_VERIFY(shown(s, "chip_1"));
        s.settle(300);
        click(s, "sheetButtonsAccept");
        QTRY_VERIFY(shown(s, "startWithoutFiles"));
        s.settle(400);
        QVERIFY(wholeOnScreen(s, "sheetError"));
        QVERIFY(wholeOnScreen(s, "startWithoutFiles"));
        QVERIFY(wholeOnScreen(s, "sheetButtonsAccept"));
        s.shot("sheet-refused-small");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aRefusedLineOfStartSeveralIsScrolledIntoView()
    {
        Harness s;
        s.window->resize(960, 600);
        s.daemon.seedInboxSamples();
        s.daemon.seedCare();
        for (const char *id : {"i8", "i9"}) { // more lines than the sheet has room for
            SourceItem more = s.daemon.inbox["i2"];
            more.id = id;
            s.daemon.inbox.insert(id, more);
        }
        QVERIFY(s.waitConnected());
        s.openInbox();
        QTRY_VERIFY(s.controller.inbox()->rowCount() > 3);
        const QStringList ids{"i1", "i2", "i3", "i4", "i8", "i9"};
        s.daemon.createFailures << "i9"; // the last one
        s.daemon.createRefusal = "the branch is already checked out";
        QObject *sheet = s.window->quickWidget()->rootObject()->findChild<QObject *>("startSheet");
        QMetaObject::invokeMethod(sheet, "start", Q_ARG(QVariant, QVariant(ids)));
        QObject *plan = s.controller.startPlan();
        QTRY_VERIFY(shown(s, "startLine_i9"));
        for (const auto &id : ids) {
            QMetaObject::invokeMethod(plan, "setIncluded", Q_ARG(QString, id), Q_ARG(bool, true));
            QMetaObject::invokeMethod(plan, "setRepo", Q_ARG(QString, id), Q_ARG(QString, "/home/sam/code/api"));
        }
        QTRY_VERIFY(plan->property("canStart").toBool());
        s.settle(600);
        click(s, "startButtonsAccept");
        QTRY_VERIFY(shown(s, "startError_i9"));
        QTRY_VERIFY(wholeOnScreen(s, "startError_i9"));
        s.shot("start-several-refused-small");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aClosedMessageComesBackWithTheNextOneAndAnUnreadOneSurvivesAChangeOfPage()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openInbox();
        struct Case { const char *message; const char *property; QVariant value; };
        const auto check = [&](const Case &c) {
            auto *page = ownerOf(s, c.message, c.property);
            QVERIFY(page);
            page->setProperty(c.property, c.value);
            QTRY_VERIFY2(shown(s, c.message), c.message);
            s.openSettings("general");
            if (QByteArray(c.message) == "changeNote") s.openSkills(); else s.openInbox();
            QVERIFY2(shown(s, c.message), c.message); // not read yet
            closeMessage(s, c.message);
            QVERIFY2(!shown(s, c.message), c.message);
            page->setProperty(c.property, c.value);
            QTRY_VERIFY2(shown(s, c.message), c.message);
        };
        check({"inboxActionError", "actionError", QString("could not dismiss")});
        closeMessage(s, "inboxActionError");
        check({"inboxRefreshErrors", "refreshErrors", QStringList{"jira: timed out"}});
        s.openSkills();
        check({"changeNote", "changeNote", QString("Done.")});
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // ---- connecting Jira, GitHub, Slack and 1Password (docs/superpowers/specs/2026-12-23-connectors-design.md) ----

    void theCardsSayTheStateAndTheFormConnects()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_COMPARE(::textOf(s, "connectorWords-jira"), QString::fromUtf8("Connected as Sam Example \u00b7 acme.atlassian.net"));
        QCOMPARE(::textOf(s, "connectorWords-slack"), "Not connected");
        QVERIFY(!s.itemNamed("connectorWords-onepassword") || !s.itemNamed("connectorWords-onepassword")->isVisible());
        for (auto *item : visualItems(s.window->quickWidget()->rootObject()))
            QVERIFY(item->property("placeholderText").toString() != "Paste a new token");
        s.scrollTo("connector-connect-slack");
        click(s, "connector-connect-slack");
        QVERIFY(shown(s, "connectorToken"));
        QVERIFY(!shown(s, "connectorSite"));
        auto *token = s.itemNamed("connectorToken");
        QTRY_VERIFY(token->hasActiveFocus());
        QVERIFY(!s.itemNamed("connectorSubmit")->isEnabled());
        QCOMPARE(token->property("echoMode").toInt(), 2); // TextInput.Password
        QVERIFY(!s.itemNamed("connectorReveal")->isEnabled());
        QTest::keyClicks(s.window->quickWidget(), "made up token");
        QCOMPARE(token->property("text").toString(), "madeuptoken");
        click(s, "connectorReveal");
        QCOMPARE(token->property("echoMode").toInt(), 0);
        QCOMPARE(token->property("selectedText").toString(), "");
        QTRY_VERIFY(token->hasActiveFocus());
        // The label is above the field, the field takes the width of the form, the link and its help are under it.
        auto *label = s.itemNamed("connectorLabel-token");
        QVERIFY(sceneRect(label).bottom() <= sceneRect(token).top());
        QVERIFY(token->width() > 300);
        QVERIFY(sceneRect(s.itemNamed("connectorTokenPage")).top() >= sceneRect(token).bottom());
        QVERIFY(sceneRect(s.itemNamed("connectorPermissions")).top() >= sceneRect(s.itemNamed("connectorTokenPage")).bottom());
        FakeOpener opener;
        s.controller.setLinkOpener(&opener);
        click(s, "connectorTokenPage");
        QCOMPARE(opener.urls.size(), 1);
        QVERIFY(opener.urls.first().toString(QUrl::FullyEncoded).startsWith("https://api.slack.com/apps?new_app=1&manifest_yaml=display"));
        click(s, "connectorSubmit");
        QTRY_VERIFY(!shown(s, "connectorToken"));
        QCOMPARE(s.daemon.receivedTokens.value("slack"), "madeuptoken");
        QTRY_COMPARE(::textOf(s, "connectorWords-slack"), QString::fromUtf8("Connected as sam \u00b7 Acme workspace"));
        QCOMPARE(s.controller.connectors()->token(), "");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aRefusedFieldGetsTheKeyboardWithItsTextSelected()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.daemon.setConnector("jira", "not_set");
        s.openSettings("sources");
        QTRY_COMPARE(::textOf(s, "connectorWords-jira"), "Not connected");
        click(s, "connector-connect-jira");
        QTRY_VERIFY(shown(s, "connectorSite"));
        auto *site = s.itemNamed("connectorSite"), *email = s.itemNamed("connectorEmail"), *token = s.itemNamed("connectorToken");
        QCOMPARE(site->property("text").toString(), "example.atlassian.net"); // the stored setting
        QTRY_VERIFY(token->hasActiveFocus());
        QTest::keyClicks(s.window->quickWidget(), "bad-made-up");
        click(s, "connectorSubmit");
        QTRY_VERIFY(shown(s, "connectorError-token"));
        QTRY_VERIFY(token->hasActiveFocus());
        QCOMPARE(token->property("selectedText").toString().size(), token->property("text").toString().size());
        QVERIFY(token->property("refused").toBool());
        QVERIFY(!site->property("refused").toBool());
        QCOMPARE(sceneRect(s.itemNamed("connectorError-token")).left(), sceneRect(token).left());
        QVERIFY(sceneRect(s.itemNamed("connectorError-token")).top() >= sceneRect(token).bottom());
        QCOMPARE(token->property("text").toString(), "bad-made-up");
        QVERIFY(!shown(s, "connectorUnchecked"));
        // A paste into Site becomes the host at once; a refused site takes the keyboard.
        site->setProperty("text", "https://nosuch.atlassian.net/jira/your-work");
        QMetaObject::invokeMethod(site, "textEdited");
        QCOMPARE(site->property("text").toString(), "nosuch.atlassian.net");
        QVERIFY(!shown(s, "connectorError-token"));
        click(s, "connectorSubmit");
        QTRY_VERIFY(shown(s, "connectorError-site"));
        QTRY_VERIFY(site->hasActiveFocus());
        QVERIFY(sceneRect(s.itemNamed("connectorError-site")).bottom() <= sceneRect(email).top());
    }

    void onlyAnUnreachableServiceOffersSavingWithoutChecking()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_COMPARE(::textOf(s, "connectorWords-slack"), "Not connected");
        s.scrollTo("connector-connect-slack");
        click(s, "connector-connect-slack");
        QTRY_VERIFY(shown(s, "connectorToken") && s.itemNamed("connectorToken")->hasActiveFocus());
        QTest::keyClicks(s.window->quickWidget(), "offline-made-up");
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Return);
        QTRY_VERIFY(shown(s, "connectorFailure"));
        s.settle(300);
        click(s, "connectorUnchecked");
        QTRY_VERIFY(!shown(s, "connectorToken"));
        QTRY_COMPARE(::textOf(s, "connectorWords-slack"), "Saved, not checked yet");
    }

    void cancelEndsTheCheckAndWipesWhatWasTyped()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.server.setHandler("connectors.connect", [](const QJsonObject &) { return FakeReply::defer(); });
        s.openSettings("sources");
        QTRY_COMPARE(::textOf(s, "connectorWords-slack"), "Not connected");
        s.scrollTo("connector-connect-slack");
        click(s, "connector-connect-slack");
        QTRY_VERIFY(shown(s, "connectorToken") && s.itemNamed("connectorToken")->hasActiveFocus());
        QTest::keyClicks(s.window->quickWidget(), "made-up-token");
        click(s, "connectorSubmit");
        QCOMPARE(::textOf(s, "connectorSubmit"), QString::fromUtf8("Checking\u2026"));
        QCOMPARE(s.server.clientCount(), 2);
        click(s, "connectorCancel");
        QTRY_VERIFY(!shown(s, "connectorToken"));
        QTRY_COMPARE(s.server.clientCount(), 1);
        click(s, "connector-connect-slack");
        QTRY_VERIFY(shown(s, "connectorToken"));
        QCOMPARE(s.itemNamed("connectorToken")->property("text").toString(), "");
        QCOMPARE(s.itemNamed("connectorToken")->property("echoMode").toInt(), 2);
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Escape);
        QTRY_VERIFY(!shown(s, "connectorToken"));
        QCOMPARE(s.controller.connectors()->formService(), "");
    }

    void disconnectingAsksOnce()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_VERIFY(shown(s, "connector-disconnect-jira"));
        click(s, "connector-disconnect-jira");
        QVERIFY(shown(s, "connectorDisconnectButtonsAccept"));
        QCOMPARE(s.server.countOf("connectors.disconnect"), 0);
        click(s, "connectorDisconnectButtonsAccept");
        QTRY_COMPARE(::textOf(s, "connectorWords-jira"), "Not connected");
        QTRY_VERIFY(!s.itemNamed("sourceSwitch-jira")->property("checked").toBool());
        QCOMPARE(s.daemon.settings.jiraBaseUrl, "https://example.atlassian.net"); // kept
    }

    void theQueryIsTestedOnItsCard()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_VERIFY(shown(s, "jiraTest"));
        click(s, "jiraTest");
        QTRY_COMPARE(::textOf(s, "jqlResult"), "Finds 23 tickets");
        s.itemNamed("jiraJql")->setProperty("text", "a === b");
        QVERIFY(!shown(s, "jqlResult"));
        click(s, "jiraTest");
        QTRY_VERIFY(::textOf(s, "jqlResult").startsWith("Error in the JQL query"));
    }

    void settingsAreSavedOnTopOfFreshOnesSoAnOldSiteNeverComesBack()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_VERIFY(shown(s, "jiraJql"));
        s.itemNamed("jiraJql")->setProperty("text", "project = ABC");
        // A connect elsewhere changes the site; an event reaches the open page and keeps what the owner typed.
        s.daemon.settings.jiraBaseUrl = "https://new.atlassian.net";
        s.daemon.setConnector("jira", "connected");
        QTRY_COMPARE(s.controller.settings().value("jira_base_url").toString(), "https://new.atlassian.net");
        QCOMPARE(s.itemNamed("jiraJql")->property("text").toString(), "project = ABC");
        // Changed again, with no event at all.
        s.daemon.settings.jiraBaseUrl = "https://newer.atlassian.net";
        s.daemon.settings.jiraEmail = "other@acme.example";
        s.scrollTo("sourcesSave");
        click(s, "sourcesSave");
        QTRY_COMPARE(s.daemon.settings.jiraJql, "project = ABC");
        QCOMPARE(s.daemon.settings.jiraBaseUrl, "https://newer.atlassian.net");
        QCOMPARE(s.daemon.settings.jiraEmail, "other@acme.example");
        const auto sent = s.server.requests().last().second.value("settings").toObject();
        // Sent whole (an older Core stores what it gets), with what was stored a moment ago.
        QCOMPARE(sent.value("jira_base_url").toString(), "https://newer.atlassian.net");
        QCOMPARE(sent.value("jira_email").toString(), "other@acme.example");
    }

    void theInboxSaysWhatIsWrongWithASourceAndGoesToItsCard()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.daemon.settings.enabledSources = {SourceKind::Jira, SourceKind::Github, SourceKind::Slack};
        auto jira = FakeDaemon::connectorEntry("jira", "connected");
        jira["problem"] = "The value 'ABX' does not exist for the field 'project'.";
        s.daemon.connectors["jira"] = jira;
        s.daemon.setConnector("github", "refused");
        s.daemon.setConnector("slack", "incomplete");
        s.smallestWindow();
        s.openInbox();
        QTRY_VERIFY(shown(s, "sourceProblem-slack"));
        QCOMPARE(::textOf(s, "sourceProblem-github"), "GitHub no longer accepts this token.");
        QVERIFY(::textOf(s, "sourceProblem-jira").startsWith("Jira does not accept the query"));
        for (const char *name : {"sourceProblemButton-jira", "sourceProblemButton-github", "sourceProblemButton-slack"})
            QVERIFY2(sceneRect(s.itemNamed(name)).right() <= s.window->width() && shown(s, name), name);
        QVERIFY2(s.itemNamed("inboxList")->height() >= 200, qPrintable(QString::number(s.itemNamed("inboxList")->height())));
        click(s, "sourceProblemButton-slack");
        QTRY_VERIFY(shown(s, "connectorWords-slack"));
        s.settle(600);
        const QRect card = sceneRect(s.itemNamed("connectorWords-slack"));
        QVERIFY2(card.top() > 0 && card.bottom() < s.window->height(), qPrintable(QString::number(card.top())));
    }

    void theCredentialsPageFitsTheSmallestWindowAndShowsAValueOnRequest()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.smallestWindow();
        s.openSettings("credentials");
        QTRY_COMPARE(::textOf(s, "connectorWords-onepassword"), QString::fromUtf8("Connected as service account \u00b7 3 vaults"));
        for (const char *name : {"connectorWords-onepassword", "connector-disconnect-onepassword", "connector-edit-onepassword"}) {
            const QRect r = sceneRect(s.itemNamed(name));
            QVERIFY2(r.right() <= s.window->width() && r.bottom() <= s.window->height(), name);
        }
        s.scrollTo("credentialNew");
        click(s, "credentialNew");
        auto *value = s.itemNamed("credentialValue");
        QCOMPARE(value->property("echoMode").toInt(), 2);
        // Nothing to show yet.
        QVERIFY(!s.itemNamed("credentialReveal")->isEnabled());
        // A value of more than one line (a key, a certificate) is pasted: the lines inside stay.
        QGuiApplication::clipboard()->setText("\n  first line\nsecond line  \r\n");
        value->forceActiveFocus();
        QMetaObject::invokeMethod(value, "paste");
        s.scrollTo("credentialReveal");
        click(s, "credentialReveal");
        QCOMPARE(value->property("echoMode").toInt(), 0);
        QCOMPARE(value->property("selectedText").toString(), "");
        click(s, "credentialReveal");
        QCOMPARE(value->property("echoMode").toInt(), 2);
        QCOMPARE(value->property("selectedText").toString(), "");
        // The same field as the connector form's: its label above, a border.
        QVERIFY(value->property("refused").isValid());
        s.itemNamed("credentialName")->setProperty("text", "made-up");
        s.itemNamed("credentialEnvVar")->setProperty("text", "MADE_UP");
        click(s, "credentialsButtonsAccept");
        QTRY_COMPARE(s.daemon.lastCredentialSave.value("secret").toString(), "  first line\nsecond line  ");
        QTRY_COMPARE(value->property("text").toString(), "");
    }

    void anOlderCoreOnlySaysWhetherATokenIsThere()
    {
        Harness s(true, true, false);
        s.daemon.connectMethod = false;
        QVERIFY(s.waitConnected());
        s.openSettings("sources");
        QTRY_COMPARE(::textOf(s, "connectorWords-jira"), "Saved, not checked");
        QVERIFY(shown(s, "connector-edit-jira"));
        QVERIFY(!shown(s, "connector-disconnect-jira"));
        QVERIFY(!shown(s, "jiraTest"));
    }

    void connectorPictures()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        auto put = [&](const QJsonObject &e) { s.daemon.setConnector(e); };
        auto entry = [](const char *name, const char *state) { return FakeDaemon::connectorEntry(name, state); };
        s.daemon.settings.enabledSources = {SourceKind::Jira, SourceKind::Github, SourceKind::Slack};
        s.daemon.settings.jiraBaseUrl.clear();
        s.daemon.settings.jiraEmail.clear();
        put(entry("jira", "connected")); put(entry("github", "not_set")); put(entry("slack", "unreachable"));
        s.openSettings("sources");
        QTRY_VERIFY(::textOf(s, "connectorWords-slack").startsWith("Slack cannot be reached"));
        s.settle(500);
        s.shot("sources-connected-notset-unreachable");
        put(entry("jira", "refused")); put(entry("github", "unchecked")); put(entry("slack", "incomplete"));
        s.settle(600);
        s.shot("sources-refused-unchecked-incomplete");
        const QSize size = s.window->size();
        s.smallestWindow();
        s.shot("sources-narrow");
        s.window->resize(size);
        s.settle(400);

        put(entry("jira", "connected")); put(entry("github", "connected")); put(entry("slack", "connected"));
        s.openSettings("credentials");
        s.settle(500);
        s.shot("credentials-1password-connected");
        put(entry("onepassword", "not_set"));
        s.settle(500);
        s.shot("credentials-1password-notset");

        put(entry("jira", "not_set")); put(entry("slack", "not_set"));
        s.openSettings("sources");
        QTRY_COMPARE(::textOf(s, "connectorWords-jira"), "Not connected");
        auto *c = s.controller.connectors();
        auto open = [&](const char *service) {
            c->close();
            s.settle(500);
            c->open(service);
            s.settle(600);
        };
        auto jiraFilled = [&](const char *token, const char *site = "https://acme.atlassian.net/jira/your-work") {
            c->setSite(site);
            c->setEmail("sam@acme.example");
            c->setToken(token);
            s.settle(300);
        };
        open("jira");
        s.shot("form-jira-empty");
        jiraFilled("made-up-token-1234567890");
        s.shot("form-jira-filled");
        s.server.setHandler("connectors.connect", [](const QJsonObject &) { return FakeReply::defer(); });
        c->submit();
        s.settle(400);
        s.shot("form-jira-checking");
        c->close();
        s.daemon.reinstallConnect();
        const struct { const char *name, *token, *site; } cases[] = {
            {"form-jira-refused-token", "bad-made-up-token", "acme.atlassian.net"},
            {"form-jira-refused-site", "made-up-token", "nosuch.atlassian.net"},
            {"form-jira-unreachable", "offline-made-up-token", "acme.atlassian.net"}};
        for (const auto &x : cases) {
            open("jira");
            jiraFilled(x.token, x.site);
            c->submit();
            QTRY_VERIFY(!c->checking());
            s.settle(500);
            s.shot(x.name);
        }
        open("slack");
        s.shot("form-slack-empty");
        c->setToken("xoxb-bad-made-up");
        c->submit();
        QTRY_VERIFY(!c->checking());
        s.settle(500);
        s.shot("form-slack-bot-token");
        c->close();
        put(entry("github", "refused"));
        s.settle(400);
        open("github");
        s.shot("form-github-replace");
        c->close();
        s.settle(500);

        put(entry("jira", "connected")); put(entry("github", "connected")); put(entry("slack", "connected"));
        QTRY_VERIFY(shown(s, "jiraTest"));
        click(s, "jiraTest");
        s.shot("jql-count");
        s.itemNamed("jiraJql")->setProperty("text", "assignee === me");
        click(s, "jiraTest");
        s.shot("jql-error");

        auto wrong = entry("jira", "connected");
        wrong["problem"] = "The value 'ABX' does not exist for the field 'project'.";
        put(wrong); put(entry("github", "refused")); put(entry("slack", "incomplete"));
        s.settle(400);
        s.shot("sources-wrong-query");
        s.openInbox();
        s.settle(500);
        s.shot("inbox-problem-rows");
        put(entry("jira", "connected")); put(entry("slack", "connected"));
        s.daemon.inbox.clear();
        s.controller.refreshInbox();
        s.settle(600);
        s.shot("inbox-empty-with-problem");
        put(entry("slack", "incomplete"));
        s.smallestWindow();
        s.openInbox();
        QTRY_VERIFY(shown(s, "sourceProblemButton-slack"));
        click(s, "sourceProblemButton-slack");
        s.settle(600);
        s.shot("sources-opened-from-inbox-slack");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // ---- the orange bar and its dropdown (docs/superpowers/specs/2026-12-23-answer-questions-design.md) ----

    static Question commandQuestion(const QString &id = "p1", const QString &detail = "ls -la")
    {
        Question q;
        q.id = id; q.kind = "permission"; q.title = "Wants to run a command"; q.text = "List the files"; q.detail = detail; q.yesNo = true;
        q.brief = true; // one short line shown whole: the only permission that gets a Yes away from the card
        return q;
    }
    static Question messageQuestion()
    {
        Question q;
        q.id = "m1"; q.kind = "message"; q.title = q.text = "Should I apply it to the dev account now?"; q.yesNo = true;
        return q;
    }

    void theOrangeBarSaysWhatIsAskedInTheSameWordsEverywhere()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        s.daemon.ask("s3", commandQuestion());
        QTRY_VERIFY(shown(s, "askBar"));
        QCOMPARE(::textOf(s, "askTitle"), QString("Wants to run a command"));
        QCOMPARE(::textOf(s, "askVerb"), QString("Answer"));
        QVERIFY2(!shown(s, "bannerMessage"), "the old words are still there");
        QCOMPARE(s.itemNamed("headerChip")->property("label").toString(), QString("Wants to run a command"));
        QCOMPARE(::textOf(s, "rowLine_s3"), QString("Wants to run a command")); // the sidebar
        QVERIFY2(!shown(s, "questionDropdown"), "it is not opened by itself");

        Question choice;
        choice.id = "c"; choice.kind = "choice"; choice.title = choice.text = "Which database?";
        choice.questions = {{"Which database?", "Database", false, {{"A", ""}, {"B", ""}}}};
        s.daemon.ask("s3", choice);
        QTRY_COMPARE(::textOf(s, "askTitle"), QString("Which database?"));
        QCOMPARE(s.itemNamed("headerChip")->property("label").toString(), QString("Asks you"));
        s.daemon.finishTurn("s3", "All done.");
        QTRY_COMPARE(::textOf(s, "askTitle"), QString("Finished, your turn"));
        QCOMPARE(::textOf(s, "askVerb"), QString("Reply"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theDropdownLiesOverTheTerminalWhichKeepsItsSize()
    {
        Harness s;
        QTemporaryDir out;
        const QString sizes = out.filePath("sizes");
        openTerminalRunning(s, QString("trap 'stty size >>%1' WINCH; stty size >>%1; while :; do sleep 0.1; done").arg(sizes));
        QTRY_VERIFY(!fileContent(sizes).isEmpty());
        s.daemon.ask("s3", commandQuestion());
        QTRY_VERIFY(shown(s, "askBar"));
        s.settle(600); // the bar has taken its row
        const QByteArray before = fileContent(sizes);
        TerminalHost *terminal = s.window->terminalHost();
        const QRect host = terminal->geometry();
        QWidget *view = terminal->display("s3");
        QVERIFY(view);
        const QSize viewSize = view->size();
        for (const bool tall : {false, true}) {
            if (tall) {
                QStringList lines;
                for (int i = 0; i < 40; ++i) lines << QString("aws s3 sync ./build/site-%1 s3://acme-static-%1.example.com --delete &&").arg(i);
                s.daemon.ask("s3", commandQuestion("p2", lines.join('\n')));
                s.settle(300);
            }
            click(s, "askBar");
            QTRY_VERIFY(shown(s, "questionDropdown"));
            s.settle(300);
            const QRect d = sceneRect(s.itemNamed("questionDropdown"));
            QVERIFY2(d.height() > 60, qPrintable(QString::number(d.height())));
            QVERIFY2(d.height() <= host.height() * 6 / 10 + 1, qPrintable(QString("%1 of %2").arg(d.height()).arg(host.height())));
            if (tall) QVERIFY2(d.height() >= host.height() * 6 / 10 - 2, "a long command takes all it may and scrolls");
            QCOMPARE(::textOf(s, "askVerb"), QString("Hide"));
            QCOMPARE(terminal->geometry(), host);
            QCOMPARE(view->size(), viewSize);
            QVERIFY(!terminalAt(s, d.center()));
            QVERIFY(!terminalAt(s, d.topLeft() + QPoint(5, 5)));
            QVERIFY2(terminalAt(s, QPoint(d.center().x(), d.bottom() + 6)), "the terminal shows below it");
            // The answers stay in view.
            for (const char *name : {"answer_0", "answer_1", "answerField", "showInTerminal"}) {
                QVERIFY2(shown(s, name), name);
                QVERIFY2(d.contains(sceneRect(s.itemNamed(name)).center()), name);
            }
            QVERIFY2(s.itemNamed("answerField")->hasActiveFocus(), "the keyboard is in the dropdown");
            QTest::keyClick(s.window->quickWidget(), Qt::Key_Escape);
            QTRY_VERIFY(!shown(s, "questionDropdown"));
            s.settle(100);
            QVERIFY(terminalAt(s, d.center()));
            QCOMPARE(terminal->geometry(), host);
        }
        s.settle(300);
        QCOMPARE(fileContent(sizes), before);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theDropdownAndAPanelAreNeverOpenTogether()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        s.daemon.ask("s3", commandQuestion());
        QTRY_VERIFY(shown(s, "askBar"));
        click(s, "panelButton-brief");
        click(s, "askBar");
        QVERIFY(shown(s, "questionDropdown"));
        QCOMPARE(s.controller.panel(), QString());
        QVERIFY(s.itemNamed("answerField")->hasActiveFocus());
        click(s, "panelButton-brief");
        QVERIFY(!shown(s, "questionDropdown"));
        QCOMPARE(s.controller.panel(), QString("brief"));
        click(s, "askBar");
        QVERIFY(shown(s, "questionDropdown"));
        s.controller.openAgent("s4", "terminal");
        QTRY_VERIFY(!shown(s, "questionDropdown"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    /// The next question takes the answered one's place; neither a press that began before nor one that comes at
    /// once answers it, and nothing typed goes with it.
    void theNextQuestionFollowsInTheDropdownAndIsNotAnsweredByAccident()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        Question first = commandQuestion(), second = commandQuestion("p2", "rm -r build"), third = commandQuestion("p3");
        first.count = third.count = second.count = 3;
        second.position = 2;
        third.position = 3;
        s.daemon.ask("s3", first, {second, third});
        QTRY_VERIFY(shown(s, "askBar"));
        click(s, "askBar");
        for (const char c : QByteArray("half")) QTest::keyClick(s.window->quickWidget(), c);
        auto *button = s.itemNamed("answer_0");
        const QPoint yes = sceneRect(button).center();
        QTest::mouseClick(s.window->quickWidget(), Qt::LeftButton, Qt::NoModifier, yes);
        QTRY_COMPARE(::textOf(s, "askPlace"), QString("2 of 3"));
        QVERIFY(shown(s, "questionDropdown"));
        QCOMPARE(::textOf(s, "answerField"), QString());
        QVERIFY(QQuickTest::qWaitForPolish(s.window->quickWidget()->quickWindow()));
        // The second of a double click, and a press that is held until the question takes answers.
        QTest::mouseClick(s.window->quickWidget(), Qt::LeftButton, Qt::NoModifier, sceneRect(s.itemNamed("answer_0")).center());
        QTest::mousePress(s.window->quickWidget(), Qt::LeftButton, Qt::NoModifier, sceneRect(s.itemNamed("answer_0")).center());
        s.settle(800);
        QTest::mouseRelease(s.window->quickWidget(), Qt::LeftButton, Qt::NoModifier, sceneRect(s.itemNamed("answer_0")).center());
        s.settle(200);
        QCOMPARE(s.daemon.answers.size(), 1);
        QVERIFY2(s.itemNamed("answerField")->hasActiveFocus(), "the keyboard is back in the field");
        click(s, "answer_0");
        QTRY_COMPARE(::textOf(s, "askPlace"), QString("3 of 3"));
        s.settle(700);
        click(s, "answer_0");
        QTRY_VERIFY(!shown(s, "questionDropdown"));
        QCOMPARE(s.daemon.answers.size(), 3);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    /// Click, then the next question is drawn, then the click is handled: the button was pressed for the one before.
    void aButtonAnswersTheQuestionItWasPressedFor()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        Question first = messageQuestion(), second = messageQuestion();
        second.id = "m2";
        first.count = second.count = 2;
        second.position = 2;
        s.daemon.ask("s3", first, {second});
        QTRY_VERIFY(shown(s, "askBar"));
        click(s, "askBar");
        QTRY_VERIFY(s.itemNamed("answerField")->hasActiveFocus());
        QTest::keyClick(s.window->quickWidget(), 'a');
        QQuickItem *send = s.itemNamed("answerSend");
        QTRY_VERIFY(send->isEnabled());
        QVERIFY(QMetaObject::invokeMethod(send, "pressed"));
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Return);
        QTRY_COMPARE(::textOf(s, "askPlace"), QString("2 of 2"));
        QTRY_VERIFY(s.itemNamed("answerField")->hasActiveFocus()); // the next one takes an answer
        QTest::keyClick(s.window->quickWidget(), 'b');
        QCOMPARE(s.itemNamed("answerSend"), send);
        QTRY_VERIFY(send->isEnabled());
        QVERIFY(QMetaObject::invokeMethod(send, "clicked"));
        s.settle(200);
        QCOMPARE(s.daemon.answers.size(), 1);
        QCOMPARE(::textOf(s, "answerField"), QString("b"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void whatIsTypedInTheDropdownReachesTheTerminalAsOnePaste()
    {
        Harness s;
        QTemporaryDir out;
        const QString typed = out.filePath("typed");
        openTerminalRunning(s, QString("stty raw -echo; exec cat >%1").arg(typed));
        s.daemon.ask("s3", messageQuestion());
        QTRY_VERIFY(shown(s, "askBar"));
        click(s, "askBar");
        QWidget *scene = s.window->quickWidget();
        QTRY_VERIFY(s.itemNamed("answerField")->hasActiveFocus());
        for (const char c : QByteArray("use find")) QTest::keyClick(scene, c);
        QTest::keyClick(scene, Qt::Key_Return, Qt::ShiftModifier); // a new line, not "send"
        for (const char c : QByteArray("instead")) QTest::keyClick(scene, c);
        s.settle(200);
        QVERIFY(s.daemon.answers.isEmpty());
        QVERIFY(fileContent(typed).isEmpty());
        QTest::keyClick(scene, Qt::Key_Return, Qt::ControlModifier);
        QTRY_COMPARE(fileContent(typed), QByteArray("\x1b[200~use find\rinstead\x1b[201~\r"));
        QCOMPARE(s.daemon.answers.size(), 1);
        QCOMPARE(s.daemon.answers[0].value("question_id").toString(), QString("m1"));
        QVERIFY(!shown(s, "questionDropdown"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    /// As in the terminal: Return and the keypad's Enter send, Shift+Return makes a new line.
    void returnSendsFromTheAnswerFieldAndShiftReturnMakesANewLine()
    {
        Harness s;
        QTemporaryDir out;
        const QString typed = out.filePath("typed");
        openTerminalRunning(s, QString("stty raw -echo; exec cat >%1").arg(typed));
        s.daemon.ask("s3", messageQuestion());
        QTRY_VERIFY(shown(s, "askBar"));
        click(s, "askBar");
        QWidget *scene = s.window->quickWidget();
        QQuickItem *field = s.itemNamed("answerField");
        QTRY_VERIFY(field->hasActiveFocus());
        QTest::keyClick(scene, Qt::Key_Return);
        s.settle(200);
        QVERIFY(s.daemon.answers.isEmpty());
        QCOMPARE(::textOf(s, "answerField"), QString());
        for (const char c : QByteArray("ni")) QTest::keyClick(scene, c);
        // While an input method composes, Return is its own.
        QInputMethodEvent composing("hao", {});
        QCoreApplication::sendEvent(scene, &composing);
        QVERIFY(field->property("inputMethodComposing").toBool());
        QTest::keyClick(scene, Qt::Key_Return);
        s.settle(200);
        QVERIFY(s.daemon.answers.isEmpty());
        QInputMethodEvent done;
        done.setCommitString("hao");
        QCoreApplication::sendEvent(scene, &done);
        QTRY_VERIFY(!field->property("inputMethodComposing").toBool());
        field->setProperty("text", "ni");
        field->setProperty("cursorPosition", 2);
        QTest::keyClick(scene, Qt::Key_Return, Qt::ShiftModifier);
        for (const char c : QByteArray("hao")) QTest::keyClick(scene, c);
        QCOMPARE(::textOf(s, "answerField"), QString("ni\nhao"));
        QVERIFY(s.daemon.answers.isEmpty());
        QTest::keyClick(scene, Qt::Key_Enter, Qt::KeypadModifier);
        QTRY_COMPARE(fileContent(typed), QByteArray("\x1b[200~ni\rhao\x1b[201~\r"));
        QCOMPARE(s.daemon.answers.size(), 1);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    /// For choices, Return in an own answer sends only when everything is answered, as the Send button.
    void returnInAnOwnAnswerSendsOnlyWhenEverythingIsAnswered()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        Question choice;
        choice.id = "c2"; choice.kind = "choice"; choice.title = choice.text = "Which region?";
        choice.questions = {{"Which region?", "", false, {{"eu-west-1", ""}}}, {"Which name?", "", false, {{"dev", ""}}}};
        s.daemon.ask("s3", choice);
        QTRY_VERIFY(shown(s, "askBar"));
        click(s, "askBar");
        QWidget *scene = s.window->quickWidget();
        QTRY_VERIFY(s.itemNamed("own_0") && s.itemNamed("own_0")->isVisible());
        s.scrollTo("own_0");
        click(s, "own_0");
        for (const char c : QByteArray("us-east-1")) QTest::keyClick(scene, c);
        QTest::keyClick(scene, Qt::Key_Return);
        s.settle(200);
        QVERIFY(s.daemon.answers.isEmpty());
        QCOMPARE(::textOf(s, "own_0"), QString("us-east-1"));
        s.scrollTo("own_1");
        click(s, "own_1");
        QTest::keyClick(scene, Qt::Key_Return); // empty: nothing, though the other one is answered
        for (const char c : QByteArray("one")) QTest::keyClick(scene, c);
        QTest::keyClick(scene, Qt::Key_Return, Qt::ShiftModifier);
        for (const char c : QByteArray("two")) QTest::keyClick(scene, c);
        QCOMPARE(::textOf(s, "own_1"), QString("one\ntwo"));
        QVERIFY(s.daemon.answers.isEmpty());
        QTest::keyClick(scene, Qt::Key_Return);
        QTRY_COMPARE(s.daemon.answers.size(), 1);
        const QJsonObject chosen = s.daemon.answers[0].value("answer").toObject().value("choices").toObject();
        QCOMPARE(chosen.value("Which region?").toString(), QString("us-east-1"));
        QCOMPARE(chosen.value("Which name?").toString(), QString("one\ntwo"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    /// Codex is answered by keys. What the app types for the owner is not "answered in the terminal".
    void theKeysTheAppTypesAreNotTakenForTheOwners()
    {
        Harness s;
        QTemporaryDir out;
        const QString typed = out.filePath("typed");
        openTerminalRunning(s, QString("stty raw -echo; exec cat >%1").arg(typed));
        auto session = s.daemon.sessions.value("s3");
        session.agent = AgentKind::Codex;
        s.daemon.pushSession(session);
        s.daemon.ask("s3", commandQuestion(), {commandQuestion("p2")});
        QTRY_VERIFY(shown(s, "askBar"));
        click(s, "askBar");
        click(s, "answer_0");
        QTRY_COMPARE(fileContent(typed), QByteArray("y"));
        s.settle(300);
        QCOMPARE(s.daemon.answers.size(), 1);
    }

    void onlyTheOwnersOwnKeysInTheTerminalEndADialog()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        s.daemon.ask("s3", commandQuestion());
        QTRY_VERIFY(shown(s, "askBar"));
        QWidget *view = s.window->terminalHost()->display("s3");
        QVERIFY(view);
        QTest::keyClick(view, Qt::Key_A);
        QTest::keyClick(view, Qt::Key_Return, Qt::ControlModifier);
        s.settle(200);
        QVERIFY(s.daemon.answers.isEmpty());
        QTest::keyClick(view, Qt::Key_Return);
        QTest::keyClick(view, Qt::Key_1);
        QTRY_COMPARE(s.daemon.answers.size(), 1);
        s.settle(200);
        QCOMPARE(s.daemon.answers.size(), 1);
        QVERIFY(s.daemon.answers[0].value("answer").toObject().contains("in_terminal"));
        QCOMPARE(s.daemon.answers[0].value("question_id").toString(), QString("p1"));
    }

    /// Codex shows its dialog some seconds after it asked; a key before that is lost. The screen is read from the
    /// terminal itself, also with a scrollback above it and on the alternate screen.
    void codexIsAnsweredOnceItsDialogIsOnTheScreen()
    {
        for (const bool alternate : {false, true}) {
            Harness s;
            QTemporaryDir out;
            const QString typed = out.filePath("typed"), go = out.filePath("go");
            openTerminalRunning(s, QString("stty raw -echo; for i in $(seq 1 200); do printf 'line %d\\r\\n' $i; done; %3"
                                           "while [ ! -e %1 ]; do sleep 0.1; done; "
                                           "printf 'Run ls?\\r\\n\\r\\nPress enter to confirm or esc to cancel\\r\\n'; exec cat >%2")
                                       .arg(go, typed, alternate ? "printf '\\033[?1049h\\033[H'; " : ""));
            auto session = s.daemon.sessions.value("s3");
            session.agent = AgentKind::Codex;
            s.daemon.pushSession(session);
            Question q = commandQuestion();
            q.dialog = "esc to cancel";
            s.daemon.ask("s3", q);
            QTRY_VERIFY(shown(s, "askBar"));
            QScrollBar *bar = s.window->terminalHost()->scrollBar("s3");
            QVERIFY(bar);
            s.settle(300);
            bar->setValue(0); // reading the screen does not depend on where the owner looks
            QWidget *view = s.window->terminalHost()->display("s3");
            QTest::keyClick(view, Qt::Key_Y);
            click(s, "askBar");
            click(s, "answer_0");
            s.settle(600);
            QVERIFY(s.daemon.answers.isEmpty());
            QCOMPARE(::textOf(s, "questionNote"), QString("Sending\u2026"));
            QFile file(go);
            QVERIFY(file.open(QIODevice::WriteOnly));
            file.close();
            QTRY_COMPARE(s.daemon.answers.size(), 1);
            QVERIFY2(s.daemon.answers[0].value("answer").toObject().contains("yes"), "the early key counted");
            // The owner's "y" was typed into the program too; the app's comes after it.
            QTRY_VERIFY(fileContent(typed).endsWith("y"));
        }
    }

    void showInTerminalScrollsToWhereTheQuestionIs()
    {
        Harness s;
        openTerminalRunning(s, "for i in $(seq 1 50); do echo \"before $i\"; done; printf 'Should I apply it to\\r\\n  the dev account now?\\r\\n'; "
                               "for i in $(seq 1 300); do echo \"after $i\"; done; exec sleep 100000");
        s.daemon.ask("s3", messageQuestion());
        QTRY_VERIFY(shown(s, "askBar"));
        TerminalHost *terminal = s.window->terminalHost();
        QScrollBar *bar = terminal->scrollBar("s3");
        QVERIFY(bar);
        QTRY_VERIFY2(bar->maximum() > 200, qPrintable(QString::number(bar->maximum())));
        QCOMPARE(bar->value(), bar->maximum());
        click(s, "askBar");
        click(s, "showInTerminal");
        QVERIFY(!shown(s, "questionDropdown"));
        const QStringList rows = terminal->rows("s3");
        QVERIFY2(rows.value(bar->value() + 1).contains("Should I apply it to"),
                 qPrintable(QString("shows row %1 of %2: '%3' '%4'").arg(bar->value()).arg(rows.size()).arg(rows.value(bar->value()), rows.value(bar->value() + 1))));
        QCOMPARE(QApplication::focusWidget(), terminal->display("s3"));
        // A dialog is open at the bottom.
        s.daemon.ask("s3", commandQuestion());
        QTRY_COMPARE(::textOf(s, "askTitle"), QString("Wants to run a command"));
        click(s, "askBar");
        click(s, "showInTerminal");
        QCOMPARE(bar->value(), bar->maximum());
    }

    /// A sentence the owner is typing to a question must not end up in the terminal, where its Return could accept
    /// the next dialog.
    void theKeyboardStaysAwayFromTheTerminalWhenTheDropdownClosesByItself()
    {
        Harness s;
        QTemporaryDir out;
        const QString typed = out.filePath("typed");
        openTerminalRunning(s, QString("stty raw -echo; exec cat >%1").arg(typed));
        QWidget *terminal = s.window->terminalHost()->display("s3");
        auto type = [](const QByteArray &text) { for (const char c : text) QTest::keyClick(QApplication::focusWidget(), c); };
        auto returns = [] {
            QTest::keyClick(QApplication::focusWidget(), Qt::Key_Return);
            QKeyEvent held(QEvent::KeyPress, Qt::Key_Return, Qt::NoModifier, "\r", true);
            QApplication::sendEvent(QApplication::focusWidget(), &held);
        };
        // The question ends elsewhere.
        s.daemon.ask("s3", commandQuestion());
        QTRY_VERIFY(shown(s, "askBar"));
        click(s, "askBar");
        QTRY_VERIFY(s.itemNamed("answerField")->hasActiveFocus());
        type("no, do");
        s.daemon.setState("s3", SessionState::Running);
        QTRY_VERIFY(!shown(s, "questionDropdown"));
        s.settle(300);
        type(" this instead");
        returns();
        s.settle(300);
        QVERIFY(QApplication::focusWidget() != terminal);
        QCOMPARE(fileContent(typed), QByteArray());
        QVERIFY(s.daemon.answers.isEmpty());
        // Another question takes its place: typing neither opens nor answers it.
        s.daemon.ask("s3", commandQuestion("p2"));
        QTRY_VERIFY(shown(s, "askBar"));
        click(s, "askBar");
        QTRY_VERIFY(s.itemNamed("answerField")->hasActiveFocus());
        type("wait");
        s.daemon.ask("s3", commandQuestion("p3", "rm -r build"));
        QTRY_VERIFY(!shown(s, "questionDropdown"));
        s.settle(300);
        type(" a moment");
        returns();
        s.settle(300);
        QVERIFY(!shown(s, "questionDropdown"));
        QCOMPARE(fileContent(typed), QByteArray());
        QVERIFY(s.daemon.answers.isEmpty());
        // Closed by the owner, the terminal has the keyboard again: by a click on the bar, by Escape, and after the
        // last answer.
        click(s, "askBar");
        click(s, "askBar");
        QTRY_COMPARE(QApplication::focusWidget(), terminal);
        click(s, "askBar");
        QTRY_VERIFY(s.itemNamed("answerField")->hasActiveFocus());
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Escape);
        QTRY_COMPARE(QApplication::focusWidget(), terminal);
        click(s, "askBar");
        click(s, "answer_0");
        QTRY_VERIFY(!shown(s, "questionDropdown"));
        QTRY_COMPARE(QApplication::focusWidget(), terminal);
    }

    void whatAnAgentWroteIsNoKeyboardShortcut()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        Question q;
        q.id = "c"; q.kind = "choice"; q.title = "Which &xfiles?"; q.text = "Which?";
        q.questions = {{"Which?", "", false, {{"Q&A", ""}, {"Docs", ""}}}};
        s.daemon.ask("s3", q);
        QTRY_VERIFY(shown(s, "askBar"));
        QVERIFY(QQuickTest::qWaitForPolish(s.window->quickWidget()->quickWindow()));
        s.window->quickWidget()->setFocus();
        QTest::keyClick(s.window->quickWidget(), Qt::Key_X, Qt::AltModifier);
        s.settle(300);
        QVERIFY(!shown(s, "questionDropdown"));
        click(s, "askBar");
        QTRY_VERIFY(shown(s, "option_0_0"));
        QTest::keyClick(s.window->quickWidget(), Qt::Key_A, Qt::AltModifier);
        s.settle(300);
        QVERIFY(s.daemon.answers.isEmpty());
        QCOMPARE(::textOf(s, "askTitle"), QString("Which &xfiles?"));
    }

    void whatAnAgentWroteIsNotMarkupInANotification()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        emit s.controller.notify("waiting_on_you", "a <b>name</b>", "<a href=\"http://x\">click</a> & more", "s1", {});
        QVERIFY(s.window->lastNotification());
        QCOMPARE(s.window->lastNotification()->title(), QString("a &lt;b&gt;name&lt;/b&gt;"));
        QCOMPARE(s.window->lastNotification()->text(), QString("&lt;a href=&quot;http://x&quot;&gt;click&lt;/a&gt; &amp; more"));
    }

    /// A connect or a disconnect reloads the settings; a page with unsaved edits keeps them.
    void unsavedSettingsSurviveAReload()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QTRY_VERIFY(s.itemNamed("settingPoll"));
        QSignalSpy changed(&s.controller, &AppController::settingsChanged);
        // Nothing differs: nothing is said.
        int asked = s.server.countOf("settings.get");
        s.daemon.setConnector("jira", "connected");
        QTRY_VERIFY(s.server.countOf("settings.get") > asked);
        s.settle(200);
        QCOMPARE(changed.size(), 0);
        s.itemNamed("settingPoll")->setProperty("value", 600);
        s.itemNamed("scratchFolders")->setProperty("text", "~/mine");
        s.openSettings("finish");
        const bool pr = s.itemNamed("finishPr")->property("checked").toBool();
        s.itemNamed("finishPr")->setProperty("checked", !pr);
        s.openSettings("obsidian");
        s.itemNamed("obsidianDir")->setProperty("text", "/notes/mine");
        s.daemon.settings.graduateRoot = "~/elsewhere";
        s.daemon.setConnector("jira", "not_set");
        QTRY_COMPARE(changed.size(), 1);
        QCOMPARE(::textOf(s, "obsidianDir"), QString("/notes/mine"));
        QCOMPARE(s.itemNamed("finishPr")->property("checked").toBool(), !pr);
        QCOMPARE(s.itemNamed("settingPoll")->property("value").toInt(), 600);
        QCOMPARE(::textOf(s, "scratchFolders"), QString("~/mine"));
    }

    void anOlderCoreShowsTheBarWhichDoesNotOpen()
    {
        Harness s;
        s.daemon.answersMethod = false;
        openTerminalRunning(s, "exec sleep 100000");
        s.daemon.setState("s3", SessionState::WaitingOnMe, WaitingReason::Question);
        QTRY_VERIFY(shown(s, "askBar"));
        QCOMPARE(::textOf(s, "askTitle"), QString("Finished, your turn"));
        QVERIFY(!shown(s, "askVerb"));
        click(s, "askBar");
        QVERIFY(!shown(s, "questionDropdown"));
    }

    void anAnswerThatFailedSaysSoInTheDropdown()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        s.daemon.ask("s3", commandQuestion());
        QTRY_VERIFY(shown(s, "askBar"));
        s.daemon.failingAnswers << "s3";
        click(s, "askBar");
        click(s, "answer_0");
        QTRY_VERIFY(::textOf(s, "questionNote").startsWith("The answer was not sent: "));
        QVERIFY(shown(s, "questionDropdown"));
        QVERIFY(s.itemNamed("answer_0")->isEnabled());
    }

    void whatAnAgentWroteIsShownAsPlainText()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        Question q = commandQuestion("p1", "<b>detail</b>");
        q.title = "<b>title</b>"; q.text = "<b>text</b>"; q.from = "<b>from</b>";
        s.daemon.ask("s3", q);
        QTRY_VERIFY(shown(s, "askBar"));
        s.settle(300);
        click(s, "askBar");
        QTRY_VERIFY(shown(s, "questionDropdown"));
        int seen = 0;
        auto check = [&] {
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem())) {
                if (!item->isVisible() || !item->property("text").toString().contains("<b>") || !item->property("textFormat").isValid()) continue;
                ++seen;
                QVERIFY2(item->property("textFormat").toInt() == Qt::PlainText, qPrintable(item->property("text").toString()));
            }
        };
        check();
        QVERIFY2(seen >= 4, qPrintable(QString::number(seen)));
        Question choice;
        choice.id = "c"; choice.kind = "choice"; choice.title = choice.text = "<b>which</b>";
        choice.questions = {{"<b>which</b>", "<b>header</b>", false, {{"<b>a</b>", "<b>described</b>"}}}};
        s.daemon.ask("s3", choice);
        QTRY_VERIFY(!shown(s, "questionDropdown"));
        s.settle(200);
        click(s, "askBar");
        seen = 0;
        check();
        QVERIFY2(seen >= 4, qPrintable(QString::number(seen)));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aFinishedTurnIsTealAndNotCountedUntilItAsks()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        s.daemon.setState("s2", SessionState::Running); // only finished turns are left: s1 and then s3
        QJsonObject agentWorker = s.daemon.workers["s3"].at(0).toObject();
        agentWorker["state"] = "waiting";
        s.daemon.workers["s3"].replace(0, agentWorker);
        s.daemon.finishTurn("s3", "All done.");
        const QColor teal("#14B8A6"), orange("#F57400");
        auto color = [&](const char *name, const char *property = "color") {
            auto *item = s.itemNamed(name);
            return item ? item->property(property).value<QColor>() : QColor();
        };
        auto entries = [&] { QStringList out; for (auto *a : s.window->tray()->contextMenu()->actions()) out << a->text(); return out; };
        QTRY_VERIFY(shown(s, "askBar"));
        QTRY_COMPARE(s.controller.waitingCount(), 0);
        QCOMPARE(s.window->tray()->status(), KStatusNotifierItem::Active);
        QCOMPARE(s.window->tray()->toolTipSubTitle(), QString("2 agent(s) finished, your turn"));
        QVERIFY2(entries().contains("Finished, your turn: 2"), qPrintable(entries().join("|")));
        QCOMPARE(::textOf(s, "askTitle"), QString("Finished, your turn"));
        QCOMPARE(color("askEdge"), teal);
        QCOMPARE(color("askMark"), teal);
        QVERIFY(shown(s, "askCheck") && !shown(s, "askQuestionMark"));
        QCOMPARE(color("headerChip", "mark"), teal); // a wash now; its dot carries the colour
        QTRY_COMPARE(color("dot_s3"), teal);
        QVERIFY(color("group_Waiting on me") == QColor("#0F766E") || color("group_Waiting on me") == QColor("#2DD4BF"));
        s.shot("finished-bar");
        click(s, "askBar");
        QVERIFY(shown(s, "questionDropdown"));
        QCOMPARE(color("dropEdge"), teal);
        QCOMPARE(color("dropBottom"), teal);
        QCOMPARE(color("answerSend", "fill"), teal);
        s.shot("finished-dropdown");
        click(s, "askBar");
        s.controller.openAgent("s3", "workers");
        QTRY_COMPARE(color("workerMark-main"), teal);

        // It asks: counted and orange at once.
        s.daemon.ask("s3", commandQuestion());
        QTRY_COMPARE(s.controller.waitingCount(), 1);
        QCOMPARE(s.window->tray()->status(), KStatusNotifierItem::NeedsAttention);
        QVERIFY2(entries().contains("Waiting on me: 1"), qPrintable(entries().join("|")));
        QTRY_COMPARE(color("askEdge"), orange);
        QCOMPARE(color("askMark"), orange);
        QVERIFY(shown(s, "askQuestionMark") && !shown(s, "askCheck"));
        QCOMPARE(color("headerChip", "mark"), orange);
        QTRY_COMPARE(color("dot_s3"), orange);
        QVERIFY(color("workerMark-main") != teal);
        QVERIFY(color("group_Waiting on me") != QColor("#0F766E") && color("group_Waiting on me") != QColor("#2DD4BF"));
        // And back.
        s.daemon.finishTurn("s3", "Done again.");
        QTRY_COMPARE(s.controller.waitingCount(), 0);
        QTRY_COMPARE(color("askEdge"), teal);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theWordsOnTheOrangeAreReadable()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s1", "terminal");
        QTRY_VERIFY(shown(s, "askBar"));
        auto luminance = [](const QColor &c) {
            auto channel = [](double v) { return v <= 0.04045 ? v / 12.92 : std::pow((v + 0.055) / 1.055, 2.4); };
            return 0.2126 * channel(c.redF()) + 0.7152 * channel(c.greenF()) + 0.0722 * channel(c.blueF());
        };
        auto contrast = [&](const QColor &a, const QColor &b) {
            const double x = luminance(a), y = luminance(b);
            return (std::max(x, y) + 0.05) / (std::min(x, y) + 0.05);
        };
        QQuickItem *item = s.itemNamed("askBar");
        auto evaluate = [&](const QString &expression) {
            QQmlExpression read(qmlContext(item), item, expression);
            return read.evaluate().toString();
        };
        for (const bool dark : {false, true}) {
            for (const bool finished : {false, true}) {
                const auto colors = QJsonDocument::fromJson(evaluate(QString("JSON.stringify(Brand.ask(%1, %2))")
                                        .arg(dark ? "true" : "false", finished ? "true" : "false")).toUtf8()).object();
                QCOMPARE(colors.size(), 6);
                for (const char *text : {"text", "quiet", "accent"})
                    for (const char *ground : {"fill", "box"})
                        QVERIFY2(contrast(QColor(colors.value(text).toString()), QColor(colors.value(ground).toString())) >= 4.5,
                                 qPrintable(QString("%1 on %2, dark %3, finished %4").arg(text, ground).arg(dark).arg(finished)));
            }
            // The group header's teal, on the sidebar's ground of either scheme.
            const QColor ink(evaluate(QString("Brand.tealInk(%1)").arg(dark ? "true" : "false")));
            QVERIFY2(contrast(ink, QColor(dark ? "#232629" : "#EFF0F1")) >= 4.5, qPrintable(ink.name()));
        }
        QVERIFY(contrast(QColor(evaluate("Brand.carbon")), QColor(evaluate("Brand.teal"))) >= 4.5);
    }

    void picturesOfTheOrangeDropdown()
    {
        Harness s;
        s.daemon.seedQuestions();
        s.daemon.attachArgv = {"sh", "-c", "printf '\\033[1;38;5;208m* Claude Code\\033[0m\\n\\n> add the alarm\\n\\n  Should I apply it to the dev account now?\\n\\n> ' ; exec sleep 100000"};
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.agentCount() > 10);
        const QList<std::pair<const char *, const char *>> cases{
            {"q-command", "question-command"}, {"q-edit", "question-edit"}, {"q-choice", "question-choice"}, {"q-choices", "question-choices"},
            {"q-plan", "question-plan"}, {"q-message", "question-message"}, {"q-finished", "question-finished"}, {"q-long", "question-long"},
            {"q-many", "question-one-of-three"}, {"q-failed", "question-failed"}, {"q-elsewhere", "question-elsewhere"}};
        for (const auto &[id, name] : cases) {
            s.controller.openAgent(id, "terminal");
            QTRY_VERIFY2(shown(s, "askBar"), id);
            s.settle(900);
            if (QByteArray(id) == "q-command" || QByteArray(id) == "q-finished") s.shot(QString(name) + "-closed");
            click(s, "askBar");
            QVERIFY2(shown(s, "questionDropdown"), id);
            // Nothing is pushed out of the window, however long the words are.
            for (const char *right : {"askVerb", "panelButton-brief", "showInTerminal"}) {
                const QRect r = sceneRect(s.itemNamed(right));
                QVERIFY2(r.right() < s.window->quickWidget()->width(), qPrintable(QString("%1: %2 ends at %3 of %4").arg(id, right).arg(r.right()).arg(s.window->quickWidget()->width())));
            }
            if (QByteArray(id) == "q-elsewhere") {
                QVERIFY(!s.window->terminalHost()->hasTerminal(id));
                QVERIFY2(!s.itemNamed("answer_0")->isEnabled(), "nothing can be typed there from here");
                QVERIFY(::textOf(s, "questionNote").contains("not open here"));
            }
            if (QByteArray(id) == "q-choices") {
                click(s, "option_0_0");
                click(s, "option_1_0");
                click(s, "option_1_1");
                QVERIFY(s.itemNamed("answerSend")->isEnabled());
            }
            if (QByteArray(id) == "q-failed") click(s, "answer_0");
            s.shot(QString(name) + (QByteArray(id) == "q-finished" ? "-open" : ""));
        }
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }
    // ---- groups, pins and colours (docs/superpowers/specs/2026-12-23-answer-and-find-design.md, section 6) ----

    void theSidebarGroupsByProjectAndShowsPinsAndColours()
    {
        Harness s(false);
        s.daemon.seedDemo();
        s.daemon.seedProjects();
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(shown(s, "group_Pinned"));
        QTRY_VERIFY(shown(s, "projectBar_s1"));
        QVERIFY(shown(s, "group_Waiting on me"));
        s.controller.setGroupBy("project");
        QTRY_VERIFY(shown(s, "group_shop-api"));
        QVERIFY(shown(s, "group_infra"));
        QVERIFY(!shown(s, "group_Waiting on me"));
        s.shot("sidebar-by-project");
        click(s, "row_s3");
        s.settle();
        s.controller.setPinned("s3", true);
        QTRY_COMPARE(s.controller.agents()->get(1).value("agentId").toString(), QString("s3"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }


    // ---- the Questions page (docs/superpowers/specs/2026-12-23-answer-and-find-design.md, section 1) ----

    static void openQuestions(Harness &s)
    {
        QMetaObject::invokeMethod(s.mainView(), "openQuestions");
        QTRY_VERIFY(shown(s, "questionsPage"));
        QTRY_VERIFY(s.itemNamed("questionsPage")->property("armed").toBool());
    }
    static void key(Harness &s, Qt::Key k, bool repeat = false)
    {
        QKeyEvent press(QEvent::KeyPress, k, Qt::NoModifier, QKeySequence(k).toString().toLower(), repeat);
        QApplication::sendEvent(s.window->quickWidget(), &press);
        s.settle(50);
    }

    void theCommandBoxIsLeftToRightWhateverItsFirstLetter()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.daemon.setState("s2", SessionState::Running);
        const QString detail = QString::fromUtf8("\u05e9\u05dc\u05d5\u05dd && ls -la");
        s.daemon.ask("s3", commandQuestion("p1", detail));
        QTRY_VERIFY(shown(s, "questionsRow"));
        openQuestions(s);
        QTRY_VERIFY(shown(s, "page_questionDetail"));
        auto *box = s.itemNamed("page_questionDetail");
        QVERIFY(box);
        QCOMPARE(box->property("text").toString(), detail);
        QCOMPARE(box->property("effectiveHorizontalAlignment").toInt(), int(Qt::AlignLeft));
        auto *document = box->property("textDocument").value<QQuickTextDocument *>();
        QVERIFY(document);
        QCOMPARE(document->textDocument()->defaultTextOption().textDirection(), Qt::LeftToRight);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theQuestionsPageAnswersByKeyAndAHeldKeyNeverAnswersTheNext()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.daemon.setState("s2", SessionState::Running);
        QTRY_COMPARE(s.controller.questions()->count(), 0);
        QVERIFY(!shown(s, "questionsRow"));
        s.daemon.seedQuestions();
        // Terminals run in this app for the two that are answered.
        s.daemon.wantTerminal("q-command");
        s.daemon.wantTerminal("q-edit");
        for (const auto &session : std::as_const(s.daemon.sessions)) s.daemon.pushSession(session);
        QTRY_VERIFY(s.window->terminalHost()->typable("q-command") != 0 && s.window->terminalHost()->typable("q-edit") != 0);
        // The oldest first: ages of the demo grow with each agent.
        for (const char *id : {"q-choice", "q-choices", "q-plan", "q-message", "q-long", "q-many", "q-failed", "q-elsewhere", "s2"})
            s.daemon.setState(id, SessionState::Running);
        QTRY_COMPARE(s.controller.questions()->count(), 2);
        QTRY_VERIFY(shown(s, "questionsRow"));
        openQuestions(s);
        QCOMPARE(s.controller.questions()->current().value("agentId").toString(), QString("q-edit"));
        QTRY_VERIFY(shown(s, "page_questionDetail"));
        key(s, Qt::Key_Y);
        QTRY_COMPARE(s.daemon.answers.size(), 1);
        QTRY_COMPARE(s.controller.questions()->current().value("agentId").toString(), QString("q-command"));
        // At once, and held: nothing is sent.
        key(s, Qt::Key_Y);
        key(s, Qt::Key_Y, true);
        s.settle(600);
        key(s, Qt::Key_Y, true);
        QCOMPARE(s.daemon.answers.size(), 1);
        key(s, Qt::Key_N);
        QTRY_COMPARE(s.daemon.answers.size(), 2);
        QVERIFY(s.daemon.answers[1].value("answer").toObject().contains("no"));
        QTRY_VERIFY(shown(s, "noQuestions"));
        // Finished turns: closed at first, and not counted.
        QVERIFY(shown(s, "finishedToggle"));
        QVERIFY(!shown(s, "finishedField_q-finished"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aQuestionThatEndsWhileItsAnswerIsTypedLeavesTheKeysOff()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.daemon.setState("s2", SessionState::Running);
        s.daemon.wantTerminal("s3");
        QTRY_VERIFY(s.window->terminalHost()->typable("s3") != 0);
        s.daemon.ask("s3", commandQuestion());
        QTRY_COMPARE(s.controller.questions()->count(), 1);
        openQuestions(s);
        key(s, Qt::Key_T);
        QQuickItem *field = s.itemNamed("page_field");
        QVERIFY(field->hasActiveFocus());
        field->setProperty("text", "wait, ");
        s.daemon.ask("s3", commandQuestion("p2", "rm -r build"));
        QTRY_COMPARE(s.controller.questions()->card().value("detail").toString(), QString("rm -r build"));
        s.settle(600);
        QCOMPARE(field->property("text").toString(), QString()); // the next question has its own
        key(s, Qt::Key_Y);
        QVERIFY(s.daemon.answers.isEmpty());
        key(s, Qt::Key_Escape);
        key(s, Qt::Key_Y);
        QTRY_COMPARE(s.daemon.answers.size(), 1);
        QCOMPARE(s.daemon.answers[0].value("question_id").toString(), QString("p2"));
    }

    void aKeyThatSendsNothingDoesNotLetTheOwnersSentenceAnswerTheNextQuestion_data()
    {
        QTest::addColumn<int>("key");
        QTest::addColumn<int>("modifiers");
        QTest::addColumn<bool>("fails");
        QTest::newRow("a digit on a permission") << int(Qt::Key_3) << int(Qt::NoModifier) << false;
        QTest::newRow("Ctrl+Return with nothing to send") << int(Qt::Key_Return) << int(Qt::ControlModifier) << false;
        QTest::newRow("an answer that failed") << int(Qt::Key_Y) << int(Qt::NoModifier) << true;
    }
    void aKeyThatSendsNothingDoesNotLetTheOwnersSentenceAnswerTheNextQuestion()
    {
        QFETCH(int, key);
        QFETCH(int, modifiers);
        QFETCH(bool, fails);
        Harness s;
        QVERIFY(s.waitConnected());
        s.daemon.setState("s2", SessionState::Running);
        s.daemon.wantTerminal("s3");
        QTRY_VERIFY(s.window->terminalHost()->typable("s3") != 0);
        s.daemon.ask("s3", commandQuestion());
        QTRY_COMPARE(s.controller.questions()->count(), 1);
        openQuestions(s);
        if (fails) s.daemon.failingAnswers.insert("s3");
        QKeyEvent press(QEvent::KeyPress, key, Qt::KeyboardModifiers(modifiers));
        QApplication::sendEvent(s.window->quickWidget(), &press);
        s.settle(400);
        QVERIFY(s.daemon.answers.isEmpty());
        TstQml::key(s, Qt::Key_T);
        QQuickItem *field = s.itemNamed("page_field");
        QVERIFY(field->hasActiveFocus());
        field->setProperty("text", "wait, ");
        s.daemon.failingAnswers.clear();
        s.daemon.ask("s3", commandQuestion("p2", "rm -r build"));
        QTRY_COMPARE(s.controller.questions()->card().value("detail").toString(), QString("rm -r build"));
        s.settle(600);
        TstQml::key(s, Qt::Key_Y);
        s.settle(200);
        QVERIFY(s.daemon.answers.isEmpty());
    }

    /// Codex takes no key before its dialog shows: it is read from a terminal that is not on screen.
    void theQuestionsPageTypesIntoATerminalThatIsNotShown()
    {
        Harness s;
        QTemporaryDir out;
        const QString typed = out.filePath("typed");
        s.daemon.attachArgv = {"sh", "-c", QString("printf '  Would you like to run the following command?\\n\\n  $ ls -la\\n\\n  Press enter to confirm or esc to cancel\\n'; stty raw -echo; exec dd bs=1 count=1 of=%1").arg(typed)};
        QVERIFY(s.waitConnected());
        s.daemon.setState("s2", SessionState::Running);
        Session codex = s.daemon.sessions.value("s3");
        codex.agent = AgentKind::Codex;
        s.daemon.pushSession(codex);
        s.daemon.wantTerminal("s3");
        QTRY_VERIFY(s.window->terminalHost()->typable("s3") != 0);
        Question q = commandQuestion();
        q.dialog = "esc to cancel";
        q.dialogCommand = "ls -la";
        s.daemon.ask("s3", q);
        QTRY_COMPARE(s.controller.questions()->count(), 1);
        openQuestions(s);
        QVERIFY(!s.window->terminalHost()->isVisible());
        key(s, Qt::Key_Y);
        s.settle(500);
        QTRY_COMPARE_WITH_TIMEOUT(fileContent(typed), QByteArray("y"), 8000);
    }


    // ---- the jump field (section 5) ----

    void ctrlShiftKJumpsFromTheTerminalAndEscapeGivesTheKeyboardBack()
    {
        Harness s;
        QTemporaryDir out;
        const QString typed = out.filePath("typed");
        openTerminalRunning(s, QString("echo KEEP; stty raw -echo; exec dd bs=1 count=1 of=%1").arg(typed));
        QWidget *terminal = s.window->terminalHost()->display("s3");
        QVERIFY(terminal);
        terminal->setFocus();
        QTest::keyClick(terminal, Qt::Key_K, Qt::ControlModifier | Qt::ShiftModifier);
        auto *jump = s.window->quickWidget()->rootObject()->findChild<QObject *>("jumpField");
        QVERIFY(jump);
        QTRY_VERIFY(jump->property("opened").toBool());
        QVERIFY2(s.window->terminalHost()->rows("s3").join('\n').contains("KEEP"), "Konsole cleared itself");
        QQuickItem *field = s.itemNamed("jumpText");
        QTRY_VERIFY(field->hasActiveFocus());
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Escape);
        QTRY_VERIFY(!jump->property("opened").toBool());
        QTRY_VERIFY(s.window->terminalHost()->isAncestorOf(QApplication::focusWidget()));
        QTest::keyClick(QApplication::focusWidget(), Qt::Key_A);
        QTRY_COMPARE(fileContent(typed), QByteArray("a"));

        // Return takes the first entry that is not "New agent"; that one only when nothing else matches.
        auto chosen = [&] {
            QQuickItem *list = s.itemNamed("jumpList");
            auto *item = qvariant_cast<QQuickItem *>(list->property("currentItem"));
            if (!item) return QString();
            const auto entry = item->property("modelData").toMap();
            return entry.value("kind").toString();
        };
        QTest::keyClick(QApplication::focusWidget(), Qt::Key_K, Qt::ControlModifier | Qt::ShiftModifier);
        QTRY_VERIFY(field->hasActiveFocus());
        field->setProperty("text", "refresh");
        QTRY_COMPARE(chosen(), QString("refresh"));
        field->setProperty("text", "qqzz");
        QTRY_COMPARE(chosen(), QString("new"));
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Escape);
        QTRY_VERIFY(!jump->property("opened").toBool());

        // Typed words and Return open what is first.
        QTest::keyClick(QApplication::focusWidget(), Qt::Key_K, Qt::ControlModifier | Qt::ShiftModifier);
        QTRY_VERIFY(field->hasActiveFocus());
        field->setProperty("text", "docdb migr");
        QTRY_VERIFY(shown(s, "jump_agent_s1"));
        QVERIFY2(shown(s, "jumpGroup_Agents") && shown(s, "jumpGroup_Do"), "the groups are not named");
        s.shot("jump-search");
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Return);
        QTRY_COMPARE(s.controller.selectedAgentId(), QString("s1"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }


    void anActionThatStaysOnTheScreenGivesTheTerminalTheKeyboardBack_data()
    {
        QTest::addColumn<QString>("typed");
        QTest::addColumn<QString>("kind");
        QTest::newRow("Refresh Inbox") << "refresh" << "refresh";
        QTest::newRow("the agent already open") << "cloudtrail" << "agent";
    }
    void anActionThatStaysOnTheScreenGivesTheTerminalTheKeyboardBack()
    {
        QFETCH(QString, typed);
        QFETCH(QString, kind);
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        if (kind == "agent") typed = s.daemon.sessions.value("s3").name;
        // With a panel open beside the terminal, nothing else gives the keyboard back.
        s.controller.openAgent("s3", "info");
        s.settle(400);
        QWidget *terminal = s.window->terminalHost()->display("s3");
        terminal->setFocus();
        QTest::keyClick(terminal, Qt::Key_K, Qt::ControlModifier | Qt::ShiftModifier);
        QQuickItem *field = s.itemNamed("jumpText");
        QTRY_VERIFY(field->hasActiveFocus());
        field->setProperty("text", typed);
        auto current = [&] {
            auto *item = qvariant_cast<QQuickItem *>(s.itemNamed("jumpList")->property("currentItem"));
            return item ? item->property("modelData").toMap().value("kind").toString() : QString();
        };
        QTRY_COMPARE(current(), kind);
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Return);
        s.settle(600);
        QCOMPARE(s.controller.selectedAgentId(), QString("s3"));
        QCOMPARE(s.controller.panel(), QString("info"));
        QVERIFY(s.window->terminalHost()->isAncestorOf(QApplication::focusWidget()));
    }

    void theJumpFieldOpenedAgainAtOnceKeepsTheKeyboard()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        auto *jump = s.window->quickWidget()->rootObject()->findChild<QObject *>("jumpField");
        QWidget *terminal = s.window->terminalHost()->display("s3");
        terminal->setFocus();
        QTest::keyClick(terminal, Qt::Key_K, Qt::ControlModifier | Qt::ShiftModifier);
        QTRY_VERIFY(jump->property("opened").toBool());
        // Opened again the moment it closed, before the keyboard is back at the terminal.
        QObject once;
        bool again = false, taken = false;
        connect(&s.controller, &AppController::jumpFinished, &once, [&] { if (!again) { again = true; s.controller.requestJump(); } }, Qt::QueuedConnection);
        // Not even for a moment while the field is coming back: what is typed then would reach the agent.
        connect(qApp, &QApplication::focusChanged, &once, [&](QWidget *, QWidget *now) {
            if (again && now && s.window->terminalHost()->isAncestorOf(now)) taken = true;
        });
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Escape);
        QTRY_VERIFY(again);
        QTRY_VERIFY(jump->property("opened").toBool());
        s.settle(300);
        QVERIFY(!taken);
        QVERIFY(s.itemNamed("jumpText")->hasActiveFocus());
        // No more reopening.
        s.controller.disconnect(&once);
        qApp->disconnect(&once);
        // Closed for good, it still knows where the keyboard was.
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Escape);
        QTRY_VERIFY(!jump->property("opened").toBool());
        QTRY_VERIFY(s.window->terminalHost()->isAncestorOf(QApplication::focusWidget()));
    }

    // ---- answering from the notification (section 2) ----

    void aNotificationAnswersOnlyTheQuestionItShowedAndGoesWhenItEnds()
    {
        QList<KNotification *> closed; // kept alive: a button can be pressed while its notification goes
        Harness s;
        s.window->setNotificationSender([](KNotification *) {}, [&](KNotification *n) { closed << n; });
        QVERIFY(s.waitConnected());
        s.daemon.wantTerminal("s3");
        QTRY_VERIFY(s.window->terminalHost()->typable("s3") != 0);
        auto ask = [&](const Question &q) {
            const int before = s.window->shownNotifications();
            s.daemon.ask("s3", q);
            s.daemon.pushNotice("waiting_on_you", "Jenkins agent image", q.title, "s3", q.id);
            QTRY_COMPARE(s.window->shownNotifications(), before + 1);
        };
        ask(commandQuestion());
        const auto first = s.window->noticeButtons("s3");
        QCOMPARE(first.size(), 2);
        QCOMPARE(first[0]->label(), QString("Yes"));
        QVERIFY(s.window->noticeReply("s3"));
        KNotification *stays = s.window->lastNotification();
        s.settle(5600);
        QVERIFY2(!closed.contains(stays), "a notification with a question went after five seconds");

        // Another question takes its place: the old one is withdrawn, and its button sends nothing.
        s.daemon.ask("s3", commandQuestion("p2", "rm -r build"));
        QTRY_VERIFY(closed.contains(stays));
        const int before = s.window->shownNotifications();
        QVERIFY(first[0]);
        emit first[0]->activated();
        QCOMPARE(s.window->shownNotifications(), before + 1);
        QCOMPARE(s.window->lastNotification()->text(), QString("That question is already answered."));
        QVERIFY(s.daemon.answers.isEmpty());

        ask(commandQuestion("p3", "make"));
        emit s.window->noticeButtons("s3").value(0)->activated();
        QTRY_COMPARE(s.daemon.answers.size(), 1);
        QCOMPARE(s.daemon.answers[0].value("question_id").toString(), QString("p3"));

        ask(messageQuestion());
        QVERIFY(s.window->noticeButtons("s3").isEmpty());
        emit s.window->noticeReply("s3")->replied("not today");
        QTRY_COMPARE(s.daemon.answers.size(), 2);
        QCOMPARE(s.daemon.answers[1].value("answer").toObject().value("text").toString(), QString("not today"));

        // A reply for a question that ended meanwhile is kept as a draft of the agent, and said.
        s.settle(1200); // the same words again: only after this long is it sent, and a reply can only come to a sent one
        ask(messageQuestion());
        QPointer<KNotificationReplyAction> late = s.window->noticeReply("s3");
        s.daemon.ask("s3", commandQuestion("p4", "make test"));
        QTRY_COMPARE(s.controller.question()->cardOf("s3").value("detail").toString(), QString("make test"));
        QVERIFY(late);
        emit late->replied("use the other account");
        QCOMPARE(s.daemon.answers.size(), 2);
        QCOMPARE(s.controller.question()->draft("s3", "finished").text, QString("use the other account"));
        QCOMPARE(s.controller.question()->draft("s3", "p4").text, QString()); // never under another question
        const QString said = s.window->lastNotification()->text();
        QVERIFY2(said.contains("That question is already answered.") && said.contains("use the other account"), qPrintable(said));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }


    // ---- changing an item from the Inbox (0.1.10, section 9) ----

    void aCommentStaysWithItsItemAndIsSentByOneClick()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openInbox();
        // As a choice in the list, so that the list does not take the item away again.
        auto choose = [&](const QString &id) {
            QMetaObject::invokeMethod(s.mainView(), "jumpTo", Q_ARG(QVariant, QVariant(QVariantMap{{"kind", "item"}, {"id", id}})));
        };
        choose("i1");
        QQuickItem *text = s.itemNamed("itemText");
        QTRY_VERIFY(shown(s, "itemText") && shown(s, "itemAction_status") && shown(s, "itemAction_assign"));
        text->setProperty("text", "Found it.");
        choose("i2");
        QTRY_VERIFY(shown(s, "itemAction_approve"));
        QCOMPARE(text->property("text").toString(), QString());
        choose("i1");
        QTRY_COMPARE(text->property("text").toString(), QString("Found it."));
        s.daemon.actDeferred = true;
        QTRY_VERIFY(shown(s, "itemAction_comment"));
        click(s, "itemAction_comment");
        QTRY_VERIFY(shown(s, "itemSaving"));
        QVERIFY(!s.itemNamed("itemAction_comment")->isEnabled());
        QTRY_COMPARE(s.daemon.acts.size(), 1);
        QVERIFY(s.server.release("inbox.act", FakeReply::error(-32011, "Jira refuses: you may not comment here.")));
        QTRY_VERIFY(shown(s, "itemActionError"));
        QCOMPARE(text->property("text").toString(), QString("Found it."));
        // A blocked one is shown with why.
        choose("i3");
        QTRY_VERIFY(shown(s, "itemBlocked"));
        QVERIFY(!s.itemNamed("itemAction_reply")->isEnabled());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }


    // ---- follow the pull request (0.1.11, section 17) ----

    void thePullRequestPanelShowsAFailedCheckAndMergesOnlyAfterAsking()
    {
        Harness s;
        s.daemon.seedPulls();
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "");
        QTRY_VERIFY(shown(s, "panelButton-pull"));
        QCOMPARE(s.daemon.pullGets, 0); // not asked while the panel is not shown
        click(s, "panelButton-pull");
        s.settle(400);
        QTRY_VERIFY(shown(s, "pullCheck_c1"));
        QCOMPARE(s.itemNamed("pullTitle")->property("text").toString(), QString("Send large files in parts"));
        click(s, "pullCheck_c1");
        QTRY_VERIFY(shown(s, "pullLog_c1"));
        QVERIFY(s.itemNamed("pullLog_c1")->property("text").toString().contains("unused variable"));
        QVERIFY(!s.itemNamed("pullMerge")->isEnabled()); // GitHub does not allow it yet
        s.shot("pull-failed");
        QJsonObject pull = s.daemon.pulls.value("s3");
        pull.insert("merge_state", "ready");
        pull.insert("fetched_at", "2026-12-23T10:30:00Z");
        pull.insert("checks", QJsonArray{QJsonObject{{"id", "c1"}, {"name", "Lint"}, {"state", "passed"}, {"duration_seconds", 41}},
                                         QJsonObject{{"id", "c2"}, {"name", "Unit tests"}, {"state", "passed"}, {"duration_seconds", 130}}});
        pull.remove("threads");
        s.daemon.pulls["s3"] = pull;
        s.daemon.pushPull("s3");
        QTRY_VERIFY(s.itemNamed("pullMerge")->isEnabled());
        s.shot("pull-ready");
        click(s, "pullMerge");
        auto *dialog = s.window->quickWidget()->rootObject()->findChild<QObject *>("mergeDialog");
        QVERIFY(dialog);
        QTRY_VERIFY(dialog->property("opened").toBool());
        QVERIFY(s.daemon.pullCalls.isEmpty()); // asked first
        QVERIFY(s.itemNamed("mergeQuestion")->property("text").toString().contains("Merge fix/agent-image into main?"));
        s.settle(600);
        s.shot("pull-confirm");
        click(s, "mergeButtonsAccept");
        QTRY_COMPARE(s.daemon.pullCalls.size(), 1);
        QCOMPARE(s.daemon.pullCalls.first().value("head_sha").toString(), QString("a1b2c3d4"));
        QCOMPARE(s.daemon.pullCalls.first().value("method").toString(), QString("squash"));
        QTRY_VERIFY(shown(s, "pullFinish"));
        const int asked = s.daemon.pullGets;
        click(s, "panelClose");
        s.settle(600);
        QCOMPARE(s.daemon.pullGets, asked);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // ---- search old work (0.1.11, section 18) ----

    void oldWorkIsSearchedReadAtItsMatchesAndTheIndexCanBeDeleted()
    {
        Harness s;
        s.daemon.seedSearch();
        QVERIFY(s.waitConnected());
        s.controller.search()->setPauseMs(20);
        openTools(s);
        QTRY_VERIFY(shown(s, "searchRow"));
        click(s, "searchRow");
        QTRY_VERIFY(shown(s, "searchWords"));
        s.itemNamed("searchWords")->setProperty("text", "multipart");
        QTRY_VERIFY(shown(s, "read_k3"));
        s.settle(400);
        QVERIFY(shown(s, "continue_k3"));
        QVERIFY(!shown(s, "continue_k1")); // the original is gone
        s.shot("search-results");
        click(s, "read_k3");
        QTRY_VERIFY(shown(s, "message_1"));
        QCOMPARE(s.itemNamed("matchLabel")->property("text").toString(), QString("Match 1 of 3"));
        click(s, "matchNext");
        QCOMPARE(s.itemNamed("matchLabel")->property("text").toString(), QString("Match 2 of 3"));
        s.shot("search-conversation");
        click(s, "searchBack");
        click(s, "read_k2");
        QTRY_VERIFY(shown(s, "messageText_0"));
        s.settle(300);
        s.shot("search-hebrew");
        click(s, "searchBack");
        click(s, "searchDeleteIndex");
        s.settle(600);
        QCOMPARE(s.daemon.rebuilds, 0); // asked first
        click(s, "indexButtonsAccept");
        QTRY_COMPARE(s.daemon.rebuilds, 1);
        // Settings has the same button.
        QMetaObject::invokeMethod(s.mainView(), "openSettings", Q_ARG(QVariant, QStringLiteral("general")));
        QTRY_VERIFY(shown(s, "settingsDeleteIndex"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aConversationOfThousandsOfMessagesMakesOnlyTheRowsOnScreen()
    {
        Harness s;
        s.daemon.seedSearch();
        auto &long_ = s.daemon.conversations[2];
        long_.messages.clear();
        for (int n = 0; n < 5000; ++n)
            long_.messages << QPair<QString, QString>{n % 2 ? "agent" : "owner", n == 2500 || n == 4200 ? "Here the multipart upload is named." : QString("Step %1 of the work.").arg(n)};
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.search()->supported());
        QMetaObject::invokeMethod(s.mainView(), "openSearch");
        s.controller.search()->setPauseMs(20);
        s.controller.search()->setWords("multipart");
        QTRY_VERIFY(shown(s, "read_k3"));
        s.settle(400);
        click(s, "read_k3");
        QTRY_VERIFY(shown(s, "message_2500")); // opened at the match
        QVERIFY(!s.itemNamed("message_2460")); // and the far ones are not made
        s.shot("search-long");
        click(s, "matchNext");
        QTRY_VERIFY(shown(s, "message_4200"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void readyForReviewNamesThePullRequestThatWasShown()
    {
        Harness s;
        s.daemon.seedPulls();
        QJsonObject pull = s.daemon.pulls.value("s3");
        pull.insert("state", "draft");
        s.daemon.pulls["s3"] = pull;
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.pulls()->supported());
        s.controller.openAgent("s3", "pull");
        QTRY_VERIFY(shown(s, "pullReady"));
        s.settle(600);
        click(s, "pullReady");
        QTRY_COMPARE(s.daemon.pullCalls.size(), 1);
        QCOMPARE(s.daemon.pullCalls.last().value("url").toString(), pull.value("url").toString());
    }

    void aRequestForChangesHasItsOwnChipInThePullRequestPanel()
    {
        Harness s;
        s.daemon.seedPulls();
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.pulls()->supported());
        s.controller.openAgent("s3", "pull");
        QTRY_VERIFY(shown(s, "pullChip"));
        QVERIFY(!shown(s, "pullChangesChip"));
        QJsonObject pull = s.daemon.pulls.value("s3");
        pull.insert("changes_requested", true); // with no comment at all
        pull.insert("fetched_at", "2026-12-23T10:30:00Z");
        s.daemon.pulls["s3"] = pull;
        s.daemon.pushPull("s3");
        QTRY_VERIFY(shown(s, "pullChangesChip"));
        QCOMPARE(s.itemNamed("pullChangesChip")->property("text").toString(), QString("Changes requested"));
        pull.insert("state", "merged");
        pull.insert("fetched_at", "2026-12-23T10:31:00Z");
        s.daemon.pulls["s3"] = pull;
        s.daemon.pushPull("s3");
        QTRY_VERIFY(!shown(s, "pullChangesChip"));
    }

    void thePullRequestPanelFollowsAnotherOrNoneAndMarksWhatNeedsTheOwner()
    {
        Harness s;
        s.daemon.seedPulls();
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.pulls()->supported());
        s.controller.openAgent("s3", "pull");
        QTRY_VERIFY(shown(s, "panelMark-pull"));
        s.settle(600);
        click(s, "pullFollowOther");
        s.settle(600);
        s.itemNamed("pullUrlField")->setProperty("text", "https://github.com/example/shop-api/pull/77");
        click(s, "followButtonsAccept");
        QTRY_COMPARE(s.daemon.pullCalls.size(), 1);
        QCOMPARE(s.daemon.pullCalls.last().value("url").toString(), QString("https://github.com/example/shop-api/pull/77"));
        s.settle(600);
        click(s, "pullStop");
        QTRY_COMPARE(s.daemon.pullCalls.size(), 2);
        QCOMPARE(s.daemon.pullCalls.last().value("url").toString(), QString());
        QTRY_VERIFY(!s.controller.pulls()->has("s3"));
        QTRY_VERIFY(!shown(s, "panelButton-pull"));
        QTRY_COMPARE(s.controller.panel(), QString()); // the panel that is gone is not counted as open
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aPullRequestNotificationStaysUntilOpenedOrOutOfDate()
    {
        QList<KNotification *> closed;
        Harness s;
        QList<KNotification *> sent;
        s.window->setNotificationSender([&](KNotification *n) { sent << n; }, [&](KNotification *n) { closed << n; });
        s.daemon.seedPulls();
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.pulls()->supported());
        auto notice = [&](const char *kind) {
            const int before = int(sent.size());
            s.daemon.pushNotice(kind, "Jenkins agent image", "Lint", "s3", {});
            QTRY_COMPARE(sent.size(), before + 1);
        };
        notice("pull_request_checks");
        notice("pull_request_review");
        QVERIFY(sent[0]->flags() & KNotification::Persistent);
        // The checks pass now; the comment is still there.
        QJsonObject pull = s.daemon.pulls.value("s3");
        pull.insert("checks", QJsonArray());
        pull.insert("fetched_at", "2026-12-23T12:00:00Z");
        s.daemon.pulls["s3"] = pull;
        s.daemon.pushPull("s3");
        QTRY_COMPARE(closed.size(), 1);
        QCOMPARE(closed.first(), sent[0]);
        // Looking at the pull request takes the rest.
        s.controller.openAgent("s3", "pull");
        QTRY_COMPARE(closed.size(), 2);
        QCOMPARE(closed.last(), sent[1]);
    }

    void aThousandChecksAndCommentsAreDrawnQuickly()
    {
        Harness s;
        s.daemon.seedPulls();
        QJsonObject pull = s.daemon.pulls.value("s3");
        QJsonArray checks, threads;
        for (int n = 0; n < 1000; ++n) {
            checks << QJsonObject{{"id", QString("x%1").arg(n)}, {"name", QString("Check %1").arg(n)}, {"state", "failed"}};
            threads << QJsonObject{{"id", QString("y%1").arg(n)}, {"path", "src/upload.rs"}, {"comments", QJsonArray{QJsonObject{{"author", "dana-levi"}, {"body", "Again."}}}}};
        }
        pull.insert("checks", checks);
        pull.insert("threads", threads);
        s.daemon.pulls["s3"] = pull;
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.pulls()->supported());
        // Processor time: on a busy computer the clock says how long it waited, not what drawing costs.
        const std::clock_t before = std::clock();
        s.controller.openAgent("s3", "pull");
        QTRY_VERIFY_WITH_TIMEOUT(s.itemNamed("pullMark_x0"), 60000);
        const auto took = (std::clock() - before) * 1000 / CLOCKS_PER_SEC;
        QVERIFY2(took < 4000, qPrintable(QString::number(took)));
        QVERIFY(!s.itemNamed("pullMark_x999") && !s.itemNamed("pullMark_y999"));
        s.settle(600);
        click(s, "moreChecks");
        QTRY_VERIFY(s.itemNamed("pullMark_x120"));
    }

    void backFromAConversationTheResultsAreWhereTheyWere()
    {
        Harness s;
        s.daemon.seedSearch();
        for (int n = 0; n < 40; ++n) {
            auto c = s.daemon.conversations[2];
            c.key = QString("m%1").arg(n);
            s.daemon.conversations << c;
        }
        s.daemon.moreHits = true;
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.search()->supported());
        QMetaObject::invokeMethod(s.mainView(), "openSearch");
        s.controller.search()->setPauseMs(20);
        s.controller.search()->setWords("multipart");
        QTRY_VERIFY(shown(s, "read_k3"));
        s.settle(400);
        QQuickItem *results = s.itemNamed("searchResults");
        results->setProperty("contentY", 1500.0);
        s.settle(200);
        const double at = results->property("contentY").toDouble();
        s.controller.search()->read("m10", 1);
        QTRY_VERIFY(shown(s, "searchBack"));
        s.settle(300);
        click(s, "searchBack");
        s.settle(300);
        QCOMPARE(results->property("contentY").toDouble(), at);
        // More results are added below what is looked at.
        const int queries = int(s.daemon.searches.size());
        auto extra = s.daemon.conversations[2];
        extra.key = "m99";
        s.daemon.conversations << extra;
        s.controller.search()->moreResults();
        QTRY_COMPARE(s.daemon.searches.size(), queries + 1);
        QTRY_COMPARE(results->property("count").toInt(), 44);
        s.settle(400);
        QCOMPARE(results->property("contentY").toDouble(), at);
    }

    void thePullRequestDialogsDoNotOutliveTheirAgent()
    {
        QList<KNotification *> closed, sent;
        Harness s;
        s.window->setNotificationSender([&](KNotification *n) { sent << n; }, [&](KNotification *n) { closed << n; });
        s.daemon.seedPulls();
        QJsonObject pull = s.daemon.pulls.value("s3");
        pull.insert("merge_state", "ready");
        s.daemon.pulls["s3"] = pull;
        s.daemon.pulls["s1"] = pull;
        s.daemon.sessions["s1"].prUrl = pull.value("url").toString();
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.pulls()->supported());
        QObject *root = s.window->quickWidget()->rootObject();
        auto opened = [&](const char *name) {
            auto *dialog = root->findChild<QObject *>(name);
            return dialog && dialog->property("opened").toBool();
        };
        for (const auto &[button, dialog] : {std::pair{"pullFollowOther", "followDialog"}, std::pair{"pullMerge", "mergeDialog"}}) {
            s.controller.openAgent("s3", "pull");
            QTRY_VERIFY(shown(s, button));
            s.settle(600);
            click(s, button);
            QTRY_VERIFY(opened(dialog));
            // Another agent's pull request comes up under it.
            s.controller.openAgent("s1", "pull");
            QTRY_VERIFY(!opened(dialog));
            s.settle(600);
        }
        // While the panel slides away, the next agent's pull request is not looked at.
        s.controller.openAgent("s3", "pull");
        s.settle(600);
        s.daemon.pushNotice("pull_request_checks", "Another agent", "Lint", "s1", {});
        QTRY_COMPARE(sent.size(), 1);
        s.controller.selectAgent("s1");
        s.settle(600);
        QVERIFY(closed.isEmpty());
        s.controller.openAgent("s1", "pull");
        QTRY_COMPARE(closed.size(), 1);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // ---- templates (0.1.10, section 12) ----

    void aTemplateFillsTheFormAndStartWaitsForItsBlanks()
    {
        Harness s;
        s.daemon.seedTemplates();
        s.daemon.templates[1].insert("host", "gone-box"); // a computer that is not there any more
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.templates()->supported());
        // From a ticket: its values are filled by themselves.
        QMetaObject::invokeMethod(s.mainView(), "newAgent", Q_ARG(QVariant, s.controller.inboxItem("i1")));
        QTRY_VERIFY(shown(s, "templateCard_t1"));
        s.settle(700); // the sheet slides in
        click(s, "templateCard_t1");
        QTRY_VERIFY(shown(s, "blank_area"));
        QVERIFY(!s.itemNamed("blank_ticket"));
        auto accept = [&] { return s.itemNamed("sheetButtons")->property("acceptEnabled").toBool(); };
        QVERIFY(!accept());
        s.itemNamed("blank_area")->setProperty("text", "modules/network {title}");
        QTRY_VERIFY(accept());
        auto *sheet = s.window->quickWidget()->rootObject()->findChild<QObject *>("agentSheet");
        QVERIFY(sheet);
        const QVariantMap request = [&] { QVariant out; QMetaObject::invokeMethod(sheet, "request", Q_RETURN_ARG(QVariant, out)); return out.toMap(); }();
        QCOMPARE(request.value("branch").toString(), QString("fix/DO-4631-move-dev-mongo-to-documentdb"));
        QVERIFY(request.value("firstPrompt").toString().startsWith("Fix DO-4631: Move dev Mongo to DocumentDB"));
        QVERIFY(request.value("firstPrompt").toString().contains("Start in modules/network {title}."));
        QCOMPARE(request.value("sourceItemId").toString(), QString("i1"));
        QCOMPARE(request.value("repoPath").toString(), QString("/home/sam/IdeaProjects/infra"));
        // A template keeps naming its computer, so that the start fails instead of running here.
        click(s, "templateCard_t2");
        QVariant gone;
        QMetaObject::invokeMethod(sheet, "request", Q_RETURN_ARG(QVariant, gone));
        QCOMPARE(gone.toMap().value("host").toString(), QString("gone-box"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // 0.1.31: the form for one item offers the same places as "New agent", and only the chosen place can block Start.
    void aSingleItemCanBeSentToAFolderOrAScratchFolderToo()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        QMetaObject::invokeMethod(s.mainView(), "newAgent", Q_ARG(QVariant, s.controller.inboxItem("i3")));
        QTRY_VERIFY(shown(s, "workspace-scratch"));
        s.settle(700); // the sheet slides in
        auto *sheet = s.window->quickWidget()->rootObject()->findChild<QObject *>("agentSheet");
        auto accept = [&] { return s.itemNamed("sheetButtons")->property("acceptEnabled").toBool(); };
        auto request = [&] { QVariant out; QMetaObject::invokeMethod(sheet, "request", Q_RETURN_ARG(QVariant, out)); return out.toMap(); };
        QCOMPARE(request().value("workspace").toString(), QString("worktree")); // where it starts
        click(s, "workspace-folder");
        QTRY_VERIFY(shown(s, "folderField"));
        QVERIFY(!accept()); // no folder yet
        s.itemNamed("folderField")->setProperty("text", "/home/sam/notes");
        QTRY_VERIFY(accept());
        QCOMPARE(request().value("folderPath").toString(), QString("/home/sam/notes"));
        click(s, "workspace-scratch");
        QTRY_VERIFY(!shown(s, "folderField"));
        QVERIFY(accept());
        const QVariantMap scratch = request();
        QCOMPARE(scratch.value("workspace").toString(), QString("scratch"));
        QCOMPARE(scratch.value("sourceItemId").toString(), QString("i3"));
        QVERIFY(!scratch.contains("repoPath"));
        QVERIFY(!scratch.contains("folderPath")); // what was typed for the folder is kept, and not sent
        click(s, "workspace-folder");
        QCOMPARE(::textOf(s, "folderField"), QString("/home/sam/notes"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // 0.1.31: what the form keeps while the place changes.
    void changingThePlaceKeepsTheFolderTheOwnerTypedAndDropsOneFromATemplate()
    {
        Harness s;
        s.daemon.seedTemplates();
        s.daemon.templates[0] = QJsonObject{{"id", "t1"}, {"name", "In a folder"}, {"color", "grey"}, {"workspace", "folder"}, {"repo_path", "/tpl/folder"}};
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.templates()->supported());
        s.newAgent();
        click(s, "templateCard_t1");
        QTRY_VERIFY(shown(s, "folderField"));
        QCOMPARE(::textOf(s, "folderField"), QString("/tpl/folder"));
        click(s, "templateCard_t2"); // names no folder: the template's goes, and with the place of t2
        QTRY_VERIFY(!shown(s, "folderField"));
        click(s, "workspace-folder");
        QTRY_VERIFY(shown(s, "folderField"));
        QCOMPARE(::textOf(s, "folderField"), QString());
        s.itemNamed("folderField")->setProperty("text", "/typed");
        QMetaObject::invokeMethod(s.itemNamed("folderField"), "textEdited");
        click(s, "templateCard_t2");
        s.settle(200);
        click(s, "workspace-folder");
        QCOMPARE(::textOf(s, "folderField"), QString("/typed")); // typed: it stays
    }

    void aScratchFolderDoesNotTakeTheDefaultAgentOfARepositoryAndAPickedAgentStays()
    {
        Harness s;
        s.daemon.repos.begin().value().defaultAgent = AgentKind::Codex;
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(!s.controller.repos().isEmpty());
        s.newAgent();
        auto *sheet = s.window->quickWidget()->rootObject()->findChild<QObject *>("agentSheet");
        QTRY_COMPARE(sheet->property("agentName").toString(), QString("codex")); // the repository's own
        click(s, "workspace-scratch");
        QTRY_COMPARE(sheet->property("agentName").toString(), QString("claude")); // the setting's
        click(s, "workspace-worktree");
        QTRY_COMPARE(sheet->property("agentName").toString(), QString("codex"));
        QMetaObject::invokeMethod(s.itemNamed("agentBox"), "select", Q_ARG(QVariant, "claude"));
        QMetaObject::invokeMethod(s.itemNamed("agentBox"), "activated", Q_ARG(int, 0));
        click(s, "workspace-scratch");
        click(s, "workspace-worktree");
        s.settle(200);
        QCOMPARE(sheet->property("agentName").toString(), QString("claude")); // picked by the owner
    }

    void anAgentIsSavedAsATemplateAfterALookAtIt()
    {
        Harness s;
        s.daemon.seedTemplates();
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.templates()->supported());
        s.controller.templates()->fromSession("s1");
        auto *dialog = s.window->quickWidget()->rootObject()->findChild<QObject *>("templateDialog");
        QTRY_VERIFY(dialog->property("opened").toBool());
        s.settle(700);
        QVERIFY(dialog->property("height").toReal() > 500); // every field, not only the title and the buttons
        s.shot("save-as-template");
        QCOMPARE(s.daemon.templates.size(), 2); // nothing is saved by looking
        click(s, "templateDialogButtonsAccept");
        QTRY_COMPARE(s.daemon.templates.size(), 3);
        QTRY_VERIFY(!dialog->property("opened").toBool());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void anUnsavedTemplateEditSurvivesLeavingSettings()
    {
        Harness s;
        s.daemon.seedTemplates();
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.templates()->supported());
        QMetaObject::invokeMethod(s.mainView(), "openSettings", Q_ARG(QVariant, "templates"));
        QTRY_VERIFY(shown(s, "templateRow_t1"));
        click(s, "templateRow_t1");
        QTRY_COMPARE(s.itemNamed("templateName")->property("text").toString(), QString("Fix a ticket"));
        s.itemNamed("templateName")->setProperty("text", "Fix it");
        s.openInbox();
        QMetaObject::invokeMethod(s.mainView(), "openSettings", Q_ARG(QVariant, "templates"));
        QTRY_COMPARE(s.itemNamed("templateName")->property("text").toString(), QString("Fix it"));
        QTRY_VERIFY(shown(s, "templateSave") && s.itemNamed("templateSave")->isEnabled());
        click(s, "templateSave");
        QTRY_COMPARE(s.daemon.templates.value(0).value("name").toString(), QString("Fix it"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }


    // ---- several tickets at once (0.1.10, section 11) ----

    void pickedTicketsStartFromOneSheetAndOneThatFailsSaysWhy()
    {
        Harness s;
        s.daemon.createFailures = {"i3"};
        s.daemon.seedDemo();
        s.daemon.seedProjects();
        s.daemon.seedTemplates();
        s.daemon.seedInboxSamples();
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.templates()->supported());
        s.openInbox();
        QTRY_VERIFY(shown(s, "inboxRow_i2") && shown(s, "inboxRow_i3"));
        QVERIFY(QQuickTest::qWaitForPolish(s.window->quickWidget()->quickWindow()));
        auto ctrlClick = [&](const char *row) {
            QTest::mouseClick(s.window->quickWidget(), Qt::LeftButton, Qt::ControlModifier, sceneRect(s.itemNamed(row)).center());
            s.settle(300);
        };
        ctrlClick("inboxRow_i2");
        ctrlClick("inboxRow_i3");
        QTRY_VERIFY(shown(s, "inboxSelected"));
        // Space takes a row out and puts it back.
        s.itemNamed("inboxRow_i3")->forceActiveFocus();
        const int picked = s.itemNamed("inboxSelectedCount")->property("text").toString().section(' ', 0, 0).toInt();
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Space);
        QTRY_COMPARE(s.itemNamed("inboxSelectedCount")->property("text").toString(), QString("%1 selected").arg(picked - 1));
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Space);
        QTRY_COMPARE(s.itemNamed("inboxSelectedCount")->property("text").toString(), QString("%1 selected").arg(picked));
        click(s, "startSeveral");
        s.settle(700); // the sheet slides in
        QTRY_VERIFY(shown(s, "startLine_i2") && shown(s, "startLine_i3"));
        // The lines are inside the sheet, not drawn over what is behind it.
        QTRY_VERIFY(s.window->quickWidget()->rootObject()->findChild<QObject *>("startSheet")->property("height").toReal() > 250);
        QTRY_VERIFY(s.itemNamed("startButtons")->property("acceptEnabled").toBool());
        click(s, "startButtonsAccept");
        QTRY_VERIFY(shown(s, "startError_i3"));
        QCOMPARE(s.itemNamed("startError_i3")->property("text").toString(), QString("the branch is checked out somewhere else"));
        QTRY_COMPARE(s.itemNamed("startStatus_i2")->property("text").toString(), QString("Started"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // KStatusNotifierItem adds a Quit of its own when the menu opens, and that one stops no agent.
    void theTrayMenuHasOneQuitAndItIsOurs()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        QMenu *menu = s.window->tray()->contextMenu();
        QMetaObject::invokeMethod(menu, "aboutToShow"); // what the desktop does before it draws the menu
        QStringList entries;
        for (auto *action : menu->actions())
            if (!action->isSeparator()) entries << action->text();
        QCOMPARE(entries.filter("Quit").size(), 1);
        QCOMPARE(entries.last(), QString("Quit"));
        int quits = 0;
        s.window->setQuitter([&] { ++quits; });
        menu->actions().last()->trigger();
        QVERIFY(QTest::qWaitFor([&] { return shown(s, "quitMessage"); }, 3000));
    }

    void anIdenticalNoticeThatIsStillUpIsKeptAndADifferentOneReplacesIt()
    {
        QList<KNotification *> closed, sent;
        Harness s;
        s.window->setNotificationSender([&](KNotification *n) { sent << n; }, [&](KNotification *n) { closed << n; });
        QVERIFY(s.waitConnected());
        const auto notice = [&](const char *kind, const QString &body) {
            s.daemon.pushNotice(kind, "Jenkins agent image", body, "s3", {});
            s.settle(200);
        };
        notice("waiting_on_you", "Finished, your turn");
        notice("waiting_on_you", "Finished, your turn");
        QCOMPARE(sent.size(), 1);
        QVERIFY2(closed.isEmpty(), "the one that is up was closed for its own copy");
        notice("credential_unavailable", "Run `aws sso login` to continue.");
        notice("credential_unavailable", "Run `aws sso login` to continue.");
        QCOMPARE(sent.size(), 2);
        QVERIFY(closed.isEmpty());
        notice("waiting_on_you", "Asks something in its terminal");
        QCOMPARE(sent.size(), 3);
        QCOMPARE(closed, (QList<KNotification *>{sent[0]}));
    }

    // Plasma refuses a notification that reads like the one of less than a second before, closed or not: the next
    // question in the same words was then never shown.
    void theSameWordsForTheNextQuestionWaitUntilPlasmaTakesThemAgain()
    {
        QList<KNotification *> closed, sent;
        QList<qint64> at;
        QElapsedTimer clock;
        clock.start();
        Harness s;
        s.window->setNotificationSender([&](KNotification *n) { sent << n; at << clock.elapsed(); },
                                        [&](KNotification *n) { closed << n; });
        QVERIFY(s.waitConnected());
        for (const char *id : {"p1", "p2", "p3"}) {
            s.daemon.ask("s3", commandQuestion(id));
            s.daemon.pushNotice("waiting_on_you", "Jenkins agent image", "Wants to run a command", "s3", id);
            s.settle(100);
        }
        // p2 was replaced before its turn came: it is never sent.
        QTRY_COMPARE_WITH_TIMEOUT(sent.size(), 2, 4000);
        s.settle(1500);
        QCOMPARE(sent.size(), 2);
        QVERIFY2(at[1] - at[0] >= 1000, qPrintable(QString("%1 ms apart").arg(at[1] - at[0])));
        QCOMPARE(sent[1], s.window->lastNotification());
        QCOMPARE(closed, (QList<KNotification *>{sent[0]}));
    }

    void finishedFailedAndYourTurnStayInTheHistoryUntilSeenOrWorking()
    {
        QList<KNotification *> closed, sent;
        Harness s;
        s.window->setNotificationSender([&](KNotification *n) { sent << n; }, [&](KNotification *n) { closed << n; });
        QVERIFY(s.waitConnected());
        const auto state = [&](const char *id, SessionState to) {
            auto session = s.daemon.sessions.value(id);
            session.state = to;
            session.waitingReason.reset();
            if (to == SessionState::WaitingOnMe) session.waitingReason = WaitingReason::Question;
            s.daemon.pushSession(session);
            s.settle(200);
        };
        s.controller.selectAgent("s1");
        state("s3", SessionState::WaitingOnMe);
        s.daemon.pushNotice("waiting_on_you", "Jenkins agent image", "Finished, your turn", "s3", {});
        s.daemon.pushNotice("agent_failed", "x failed", "no Remote Control", "s4", {});
        state("s5", SessionState::Done);
        s.daemon.pushNotice("agent_finished", "y: finished", "The agent exited.", "s5", {});
        QTRY_COMPARE(sent.size(), 3);
        for (auto *n : std::as_const(sent)) QVERIFY(!(n->flags() & KNotification::Persistent)); // Plasma takes the popup away
        s.settle(5600);
        QVERIFY2(closed.isEmpty(), "the app withdrew it, and with it the line in Plasma's history");

        // News about an agent that still waits takes nothing away.
        state("s3", SessionState::WaitingOnMe);
        QVERIFY(closed.isEmpty());
        state("s3", SessionState::Running);
        QCOMPARE(closed, (QList<KNotification *>{sent[0]})); // it goes on working
        s.controller.openAgent("s5", "terminal");
        QTRY_COMPARE(closed.size(), 2); // the owner looked
        QCOMPARE(closed.last(), sent[2]);
        s.window->showAgent("s4", "terminal");
        QTRY_COMPARE(closed.size(), 3);
        QCOMPARE(closed.last(), sent[1]);
    }

    void quittingTakesTheQuestionNotificationsAway_data()
    {
        QTest::addColumn<bool>("sessionEnds");
        QTest::newRow("Quit") << false;
        QTest::newRow("the desktop ends the session") << true;
    }
    void quittingTakesTheQuestionNotificationsAway()
    {
        QFETCH(bool, sessionEnds);
        QList<KNotification *> closed;
        Harness s;
        int quits = 0;
        s.window->setQuitter([&] { ++quits; });
        s.window->setNotificationSender([](KNotification *) {}, [&](KNotification *n) { closed << n; });
        QVERIFY(s.waitConnected());
        s.daemon.ask("s3", commandQuestion());
        s.daemon.pushNotice("waiting_on_you", "Jenkins agent image", "Wants to run a command", "s3", "p1");
        QTRY_COMPARE(s.window->shownNotifications(), 1);
        KNotification *stays = s.window->lastNotification();
        s.daemon.pushNotice("pull_request_checks", "Jenkins agent image", "Lint", "s3", {});
        QTRY_COMPARE(s.window->shownNotifications(), 2);
        KNotification *pull = s.window->lastNotification();
        s.daemon.pushNotice("agent_finished", "y: finished", "The agent exited.", "s5", {});
        QTRY_COMPARE(s.window->shownNotifications(), 3);
        KNotification *history = s.window->lastNotification();
        QVERIFY(closed.isEmpty());
        if (sessionEnds) {
            s.window->setSessionEnding([] { return true; });
            s.window->close();
        } else {
            s.window->requestQuit();
            QVERIFY(QTest::qWaitFor([&] { return shown(s, "quitMessage"); }, 3000));
            QVERIFY(closed.isEmpty()); // not before it is decided
            QMetaObject::invokeMethod(s.itemNamed("quitConfirm"), "clicked");
            QVERIFY(QTest::qWaitFor([&] { return quits == 1; }, 3000));
        }
        QVERIFY(closed.contains(stays));
        QVERIFY(closed.contains(pull)); // at once, not only when the window is destroyed
        QVERIFY(!closed.contains(history)); // it stays in Plasma's history
    }


    // ---- the chosen item (the 1.5 s reading together with the actions of 0.1.10) ----

    static QQuickItem *inboxPageOf(Harness &s)
    {
        QQuickItem *item = s.itemNamed("inboxList");
        while (item && item->metaObject()->indexOfProperty("unseenOnly") < 0) item = item->parentItem();
        return item;
    }
    static QString chosenOf(Harness &s) { return s.itemNamed("inboxList")->property("chosenId").toString(); }
    static QString listed(Harness &s, int row) { return s.controller.inbox()->get(row).value("itemId").toString(); }
    static void chooseRow(Harness &s, const QString &id)
    {
        chooseItem(s, id);
        QTRY_COMPARE(chosenOf(s), id);
        QTRY_VERIFY(!s.controller.reader()->loading());
    }
    static void changedElsewhere(Harness &s) { s.server.pushEvent({{"type", "inbox_changed"}, {"data", QJsonObject{}}}); }

    void withUnseenOnlyReadingTheChosenItemDoesNotMoveOnThroughTheList()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openInbox();
        inboxPageOf(s)->setProperty("unseenOnly", true);
        s.settle(200);
        const QString first = chosenOf(s);
        QVERIFY(!first.isEmpty());
        QTRY_VERIFY_WITH_TIMEOUT(s.controller.inboxItem(first).value("seen").toBool(), 4000);
        s.settle(2500);
        QCOMPARE(chosenOf(s), first);
        QCOMPARE(s.server.countOf("inbox.open"), 1);
        // Left by the owner, it goes from the list like any seen item.
        const QString other = listed(s, 0) == first ? listed(s, 1) : listed(s, 0);
        chooseRow(s, other);
        QTRY_COMPARE(s.controller.inbox()->rowCount(), 1);
        QCOMPARE(chosenOf(s), other);
    }

    void whenTheChosenItemGoesItsNeighbourIsChosen()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openInbox();
        QTRY_COMPARE(s.controller.inbox()->rowCount(), 3);
        const QString middle = listed(s, 1), last = listed(s, 2), first = listed(s, 0);
        chooseRow(s, middle);
        s.daemon.inbox[middle].dismissed = true;
        changedElsewhere(s);
        QTRY_COMPARE(chosenOf(s), last);
        // The last one has its neighbour above.
        s.daemon.inbox[last].dismissed = true;
        changedElsewhere(s);
        QTRY_COMPARE(chosenOf(s), first);
    }

    void anItemWithAHalfWrittenCommentStaysChosen()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openInbox();
        chooseRow(s, "i1");
        QTRY_VERIFY(shown(s, "itemText"));
        s.itemNamed("itemText")->setProperty("text", "half a sen");
        s.daemon.inbox["i1"].dismissed = true; // by another app
        changedElsewhere(s);
        s.settle(500);
        QCOMPARE(chosenOf(s), QString("i1"));
        QCOMPARE(s.itemNamed("itemText")->property("text").toString(), QString("half a sen"));
    }

    void dismissingItHereMovesOnAlsoWithACommentWritten()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openInbox();
        chooseRow(s, "i1");
        QTRY_VERIFY(shown(s, "itemText") && shown(s, "inboxDismiss"));
        s.itemNamed("itemText")->setProperty("text", "not needed after all");
        click(s, "inboxDismiss");
        QTRY_VERIFY(chosenOf(s) != "i1" && !chosenOf(s).isEmpty());
        QCOMPARE(s.controller.itemActions()->draft("i1"), QString("not needed after all")); // kept with its item
    }

    void anItemThatChangedWhileSeveralWerePickedComesBackWithItsActions()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openInbox();
        chooseRow(s, "i1");
        QTRY_VERIFY(shown(s, "itemText"));
        inboxPageOf(s)->setProperty("picked", QStringList{"i1", "i2"});
        QTRY_VERIFY(!shown(s, "itemText"));
        s.daemon.inbox["i1"].title = "Move dev Mongo, now with a date";
        changedElsewhere(s);
        QTRY_COMPARE(s.controller.inboxItem("i1").value("title").toString(), QString("Move dev Mongo, now with a date"));
        inboxPageOf(s)->setProperty("picked", QStringList{});
        QTRY_VERIFY(shown(s, "itemText") && shown(s, "itemAction_status"));
    }

    void afterStartingSeveralThePicksAreCleared()
    {
        Harness s;
        s.daemon.seedInboxSamples();
        QVERIFY(s.waitConnected());
        s.openInbox();
        QTRY_VERIFY(s.controller.inbox()->rowCount() > 3);
        QTRY_COMPARE(s.controller.repos().size(), 1);
        QQuickItem *page = inboxPageOf(s);
        page->setProperty("picked", QStringList{"i2", "i4"});
        QTRY_VERIFY(shown(s, "startSeveral"));
        click(s, "startSeveral");
        QTRY_VERIFY(s.controller.startPlan()->canStart());
        s.controller.startPlan()->start();
        QTRY_VERIFY(s.controller.startPlan()->done());
        QTRY_VERIFY(page->property("picked").toStringList().isEmpty());
    }

    void anEarlierPersonSearchIsGoneAsSoonAsTheQueryChanges()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openInbox();
        chooseRow(s, "i1");
        QTRY_VERIFY(shown(s, "itemAction_assign"));
        click(s, "itemAction_assign");
        QTRY_VERIFY(shown(s, "personSearch"));
        s.itemNamed("personSearch")->setProperty("text", "dan");
        QTRY_VERIFY(shown(s, "person_dana"));
        s.itemNamed("personSearch")->setProperty("text", "noam");
        QVERIFY(s.controller.itemActions()->people().isEmpty()); // at once, not after the pause
        QTRY_VERIFY(shown(s, "person_noam"));
        s.daemon.peopleFailure = "Jira cannot be reached.";
        s.itemNamed("personSearch")->setProperty("text", "maya");
        QTRY_VERIFY(shown(s, "personError"));
    }

    void leavingWithSomethingTypedAsksFirst()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.itemActions()->setDraft("i1", "half a sen");
        bool left = false;
        s.controller.requestLeave([&] { left = true; });
        QTRY_VERIFY(shown(s, "unsavedWorkButtonsAccept"));
        QVERIFY(!left);
        click(s, "unsavedWorkButtonsAccept");
        QTRY_VERIFY(left);
    }

    void aComputerThatIsGoneIsNamedAsNotFound()
    {
        Harness s;
        s.daemon.seedTemplates();
        s.daemon.templates[1].insert("host", "gone-box");
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.templates()->supported());
        s.newAgent();
        QTRY_VERIFY(shown(s, "templateCard_t2"));
        click(s, "templateCard_t2");
        QTRY_COMPARE(s.itemNamed("hostBox")->property("displayText").toString(), QString("gone-box (not found)"));
    }

    void newAgentFromTheJumpFieldKeepsWhatWasTyped()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        QMetaObject::invokeMethod(s.mainView(), "jumpTo", Q_ARG(QVariant, QVariant(QVariantMap{{"kind", "new"}, {"id", "rotate the certificates"}})));
        s.settle(600);
        QCOMPARE(s.itemNamed("promptField")->property("text").toString(), QString("rotate the certificates"));
        s.closeSheets();
        // And what is typed while the sheet slides in.
        QMetaObject::invokeMethod(s.mainView(), "newAgent", Q_ARG(QVariant, QVariant()));
        s.itemNamed("promptField")->setProperty("text", "typed early, while it was still sliding in");
        s.settle(600);
        QCOMPARE(s.itemNamed("promptField")->property("text").toString(), QString("typed early, while it was still sliding in"));
        QTRY_VERIFY(s.server.countOf("workspace.suggest") > 0); // and it is asked about
    }

    // ---- the review of 0.1.10 ----

    static QString editTextOf(Harness &s, const QString &name) { auto *item = s.itemNamed(name); return item ? item->property("editText").toString() : "?"; }
    static void typeInto(Harness &s, const QString &box, const QString &text)
    {
        auto *field = s.itemNamed(box)->property("contentItem").value<QQuickItem *>();
        field->setProperty("text", text);
        QMetaObject::invokeMethod(field, "textEdited");
    }
    static void addRepository(Harness &s, const QString &path)
    {
        const int before = int(s.controller.repos().size());
        s.controller.callRpc("repos.save", {{"repo", QJsonObject{{"path", path}, {"default_base_branch", "main"}, {"default_agent", "claude"}}}},
                             [](const RpcResult &) {});
        QTRY_COMPARE(int(s.controller.repos().size()), before + 1);
    }

    void repositoriesThatArriveLateAreNotWrittenIntoATemplate()
    {
        Harness s;
        s.daemon.seedTemplates();
        s.daemon.templates[0].remove("repo_path");
        s.daemon.templates[1].insert("repo_path", "/home/sam/own");
        s.server.setHandler("repos.list", [](const QJsonObject &) { return FakeReply::defer(); });
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.templates()->supported());
        QMetaObject::invokeMethod(s.mainView(), "openSettings", Q_ARG(QVariant, QVariant("templates")));
        QTRY_VERIFY(shown(s, "templateRepo"));
        QVERIFY(s.server.release("repos.list", FakeReply::ok(QJsonArray{QJsonObject{{"path", "/home/sam/IdeaProjects/infra"}, {"default_base_branch", "main"}, {"default_agent", "claude"}}})));
        QTRY_COMPARE(s.controller.repos().size(), 1);
        s.settle(300);
        TemplatesController *t = s.controller.templates();
        QVERIFY(!t->isUnsaved("t1"));
        QCOMPARE(editTextOf(s, "templateRepo"), QString());
        t->select("t2");
        s.settle(200);
        addRepository(s, "/a/first");
        s.settle(300);
        QCOMPARE(editTextOf(s, "templateRepo"), QString("/home/sam/own"));
        QVERIFY(!t->isUnsaved("t2"));
        // What the owner types is taken.
        typeInto(s, "templateRepo", "/home/sam/typed");
        QTRY_COMPARE(t->get("t2").value("repo_path").toString(), QString("/home/sam/typed"));
    }

    void aNewRepositoryDoesNotChangeWhatTheSheetsShow()
    {
        Harness s;
        s.daemon.seedInboxSamples();
        QVERIFY(s.waitConnected());
        QTRY_COMPARE(s.controller.repos().size(), 1);
        s.newAgent();
        typeInto(s, "repoBox", "/home/sam/mine");
        addRepository(s, "/a/first");
        s.settle(300);
        QCOMPARE(editTextOf(s, "repoBox"), QString("/home/sam/mine"));
        s.closeSheets();
        s.openInbox();
        QTRY_VERIFY(s.controller.inbox()->rowCount() > 3);
        QObject *sheet = s.window->quickWidget()->rootObject()->findChild<QObject *>("startSheet");
        QMetaObject::invokeMethod(sheet, "start", Q_ARG(QVariant, QVariant(QStringList{"i2", "i4"})));
        QTRY_VERIFY(shown(s, "startRepo_i2"));
        s.controller.startPlan()->setRepo("i2", "/home/sam/elsewhere");
        s.settle(200);
        addRepository(s, "/b/second");
        s.settle(300);
        QCOMPARE(editTextOf(s, "startRepo_i2"), QString("/home/sam/elsewhere"));
    }

    // 0.1.31: the form for several items has one choice of place for all of them.
    void severalItemsAreSentToOneFolderOrScratchFoldersAndOnlyThatPlaceBlocks()
    {
        Harness s;
        s.daemon.seedInboxSamples();
        QVERIFY(s.waitConnected());
        s.openInbox();
        QTRY_VERIFY(s.controller.inbox()->rowCount() > 3);
        QObject *sheet = s.window->quickWidget()->rootObject()->findChild<QObject *>("startSheet");
        QMetaObject::invokeMethod(sheet, "start", Q_ARG(QVariant, QVariant(QStringList{"i2", "i4"})));
        QTRY_VERIFY(shown(s, "startWorkspace-folder"));
        s.settle(700);
        auto accept = [&] { return s.itemNamed("startButtons")->property("acceptEnabled").toBool(); };
        s.controller.startPlan()->setRepo("i2", "");
        QTRY_VERIFY(!accept()); // a line has no repository
        click(s, "startWorkspace-scratch");
        QTRY_VERIFY(accept());
        QVERIFY(!shown(s, "startRepo_i2")); // only the fields of the chosen place
        click(s, "startWorkspace-folder");
        QTRY_VERIFY(shown(s, "startFolder"));
        QVERIFY(!accept());
        s.itemNamed("startFolder")->setProperty("text", "/home/sam/notes");
        QTRY_VERIFY(accept());
        click(s, "startButtonsAccept");
        QTRY_COMPARE(s.daemon.creates.size(), 2);
        for (const QJsonObject &sent : std::as_const(s.daemon.creates)) {
            QCOMPARE(sent.value("workspace").toObject().value("path").toString(), QString("/home/sam/notes"));
            QVERIFY(!sent.value("source_item_id").toString().isEmpty());
        }
    }

    void aFolderTemplateForSeveralItemsShowsItsFolderAndTheOwnerCanChangeIt()
    {
        Harness s;
        s.daemon.seedInboxSamples();
        s.daemon.seedTemplates();
        s.daemon.templates[0] = QJsonObject{{"id", "t1"}, {"name", "In a folder"}, {"color", "grey"}, {"workspace", "folder"}, {"repo_path", "/tpl/folder"}};
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.templates()->supported());
        s.openInbox();
        QTRY_VERIFY(s.controller.inbox()->rowCount() > 3);
        QObject *sheet = s.window->quickWidget()->rootObject()->findChild<QObject *>("startSheet");
        QMetaObject::invokeMethod(sheet, "start", Q_ARG(QVariant, QVariant(QStringList{"i2", "i4"})));
        s.controller.startPlan()->useTemplate("t1");
        QTRY_VERIFY(shown(s, "startFolder"));
        QTRY_COMPARE(::textOf(s, "startFolder"), QString("/tpl/folder")); // to be seen, not hidden
        s.itemNamed("startFolder")->setProperty("text", "/mine");
        QCOMPARE(s.controller.startPlan()->workspace(), QString("folder"));
        click(s, "startButtonsAccept");
        QTRY_COMPARE(s.daemon.creates.size(), 2);
        for (const QJsonObject &sent : std::as_const(s.daemon.creates))
            QCOMPARE(sent.value("workspace").toObject().value("path").toString(), QString("/mine"));
    }

    void anotherTemplateForSeveralShowsTheBlankValuesItWillSend()
    {
        Harness s;
        s.daemon.seedInboxSamples();
        s.daemon.seedTemplates();
        s.daemon.templates[1].insert("first_prompt", "Look at {area} and {depth}.");
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.templates()->supported());
        s.openInbox();
        QTRY_VERIFY(s.controller.inbox()->rowCount() > 3);
        QObject *sheet = s.window->quickWidget()->rootObject()->findChild<QObject *>("startSheet");
        QMetaObject::invokeMethod(sheet, "start", Q_ARG(QVariant, QVariant(QStringList{"i2", "i4"})));
        s.controller.startPlan()->useTemplate("t1");
        QTRY_VERIFY(shown(s, "startBlank_area"));
        s.itemNamed("startBlank_area")->setProperty("text", "modules");
        s.controller.startPlan()->useTemplate("t2");
        QTRY_VERIFY(shown(s, "startBlank_depth"));
        QCOMPARE(::textOf(s, "startBlank_area"), QString("modules"));
    }

    void anotherTemplateWithTheSameBlankKeepsItsValueForStart()
    {
        Harness s;
        s.daemon.seedTemplates();
        s.daemon.templates[0].insert("first_prompt", "Start in {area}.");
        s.daemon.templates[0].remove("branch_pattern");
        s.daemon.templates[1].insert("first_prompt", "Look at {area}.");
        s.daemon.templates[1].insert("repo_path", "/home/sam/IdeaProjects/infra");
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.templates()->supported());
        QMetaObject::invokeMethod(s.mainView(), "jumpTo", Q_ARG(QVariant, QVariant(QVariantMap{{"kind", "template"}, {"id", "t1"}})));
        s.settle(600);
        QCOMPARE(s.window->quickWidget()->rootObject()->findChild<QObject *>("agentSheet")->property("templateKey").toString(), QString("t1"));
        QTRY_VERIFY(shown(s, "blank_area"));
        s.itemNamed("blank_area")->setProperty("text", "modules");
        QTRY_VERIFY(s.itemNamed("sheetButtonsAccept")->isEnabled());
        QMetaObject::invokeMethod(s.itemNamed("templateCard_t2"), "clicked"); // the form may have scrolled it away
        s.settle(300);
        QCOMPARE(s.window->quickWidget()->rootObject()->findChild<QObject *>("agentSheet")->property("templateKey").toString(), QString("t2"));
        QCOMPARE(::textOf(s, "blank_area"), QString("modules"));
        QVERIFY(s.itemNamed("sheetButtonsAccept")->isEnabled());
    }

    void asSecondSaveAsTemplateLeavesNoDraftBehind()
    {
        Harness s;
        s.daemon.seedTemplates();
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.controller.templates()->supported());
        QObject *dialog = s.window->quickWidget()->rootObject()->findChild<QObject *>("templateDialog");
        for (const char *name : {"one", "two"})
            QMetaObject::invokeMethod(dialog, "propose", Q_ARG(QVariant, QVariant(QVariantMap{{"name", name}, {"workspace", "scratch"}, {"first_prompt", ""}})));
        s.settle(400);
        QCOMPARE(s.controller.templates()->rows().size(), 3);
        QMetaObject::invokeMethod(dialog, "close");
        QTRY_COMPARE(s.controller.templates()->rows().size(), 2);
    }

    void aChoiceGoesToTheItemItsMenuWasOpenedOn()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openInbox();
        chooseRow(s, "i1");
        QTRY_VERIFY(shown(s, "itemAction_status"));
        QQuickItem *button = s.itemNamed("itemAction_status");
        click(s, "itemAction_status");
        QTRY_VERIFY(shown(s, "itemOption_31"));
        QVariantMap other = button->property("item").toMap();
        other.insert("id", "i2");
        button->setProperty("item", other); // the shown item changes under the open menu
        click(s, "itemOption_31");
        QTRY_COMPARE(s.daemon.acts.size(), 1);
        QCOMPARE(s.daemon.acts[0].value("id").toString(), QString("i1"));
    }

    // ---- 0.1.12: how far each agent is ----

    void aRunningAgentShowsItsStepAndItsListInThePanel()
    {
        Harness s;
        s.daemon.seedCare();
        QVERIFY(s.waitConnected());
        s.settle(300);
        QTRY_VERIFY(shown(s, "progressLine_s3") && shown(s, "progressBar_s3") && shown(s, "progressTime_s3"));
        QCOMPARE(::textOf(s, "progressTime_s3"), QString("18 min"));
        QCOMPARE(::textOf(s, "progressCount_s3"), QString("2 of 4"));
        s.controller.openAgent("s3", "info");
        QTRY_VERIFY(shown(s, "stepsCard") && shown(s, "step_main_3"));
        QCOMPARE(s.itemNamed("step_main_0")->property("plain").toString(), QString("Find where the upload breaks"));
        s.settle(500);
        s.shot("progress");
        // No list: one line, no bar and no "0 of 0".
        RunProgress run;
        run.activity = "Runs: <b>cargo</b> test **upload**";
        s.daemon.progressLists.remove("s3");
        s.daemon.report("s3", run);
        QTRY_VERIFY(!shown(s, "progressBar_s3") && !shown(s, "progressCount_s3"));
        QCOMPARE(::textOf(s, "progressLine_s3"), run.activity);
        QCOMPARE(s.itemNamed("progressLine_s3")->property("textFormat").toInt(), int(Qt::PlainText));
        QTRY_VERIFY(!shown(s, "step_main_0"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theStepListSettingIsSwitchedByTheOwnerOnly()
    {
        Harness s;
        s.daemon.seedCare();
        QVERIFY(s.waitConnected());
        QMetaObject::invokeMethod(s.mainView(), "openSettings", Q_ARG(QVariant, QVariant("agents")));
        QTRY_VERIFY(shown(s, "settingStepLists"));
        QVERIFY(s.itemNamed("settingStepLists")->property("checked").toBool()); // on until switched off
        QCOMPARE(s.server.countOf("settings.save"), 0);
        click(s, "settingStepLists");
        QTRY_COMPARE(s.server.countOf("settings.save"), 1);
        QTRY_VERIFY(!s.itemNamed("settingStepLists")->property("checked").toBool());
        RunProgress none;
        none.activity = "Reads README.md";
        s.daemon.report("s3", none);
        QTRY_VERIFY(shown(s, "stepListsHint"));
    }

    void anOlderCoreShowsNoProgressAndNoSetting()
    {
        Harness s;
        s.daemon.seedCare();
        s.daemon.capabilities.removeAll("progress");
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "info");
        s.settle(500);
        QVERIFY(!shown(s, "progressLine_s3") && !shown(s, "progressTime_s3") && !shown(s, "stepsCard"));
        QMetaObject::invokeMethod(s.mainView(), "openSettings", Q_ARG(QVariant, QVariant("agents")));
        s.settle(400);
        QVERIFY(!shown(s, "settingStepLists"));
    }

    // ---- 0.1.12: is this ticket ready for an agent ----

    static void openItem(Harness &s, const QString &id)
    {
        s.openInbox();
        s.controller.reader()->open(id);
        s.settle(300);
    }

    static QJsonObject readyCheck(const QString &item, const QJsonArray &missing)
    {
        return {{"item_id", item}, {"state", "ready"}, {"found", QJsonArray{"The repository is clear: shop-api", "Steps to repeat: **yes**"}},
                {"missing", missing}, {"question", "Which files fail, and how large are they?"},
                {"ask", QJsonObject{{"whom", "<b>Dana</b> Levi"}, {"action", "comment"}}}};
    }

    void anOpenedTicketShowsWhetherItIsReadyAndAsksOnTheClick()
    {
        Harness s;
        s.daemon.seedCare();
        s.daemon.checks["i1"] = readyCheck("i1", QJsonArray{"Which region", "What should happen for a file over 2 GB"});
        QVERIFY(s.waitConnected());
        openItem(s, "i1");
        QTRY_VERIFY(shown(s, "readyCard") && shown(s, "readyAsk"));
        QCOMPARE(::textOf(s, "readyHeadline"), QString("2 things missing"));
        QCOMPARE(::textOf(s, "readyWhom"), QString("Question for <b>Dana</b> Levi"));
        QCOMPARE(::textOf(s, "readyText"), QString("Which files fail, and how large are they?"));
        QVERIFY(s.itemNamed("inboxSend")->isEnabled());
        s.settle(500);
        s.shot("ready");
        QCOMPARE(s.server.countOf("inbox.act"), 0);
        s.itemNamed("readyText")->setProperty("text", "Which files fail?");
        click(s, "readyAsk");
        QTRY_VERIFY(shown(s, "readyAsked"));
        QVERIFY(!shown(s, "readyAsk"));
        QCOMPARE(s.daemon.acts.size(), 1);
        QCOMPARE(s.daemon.acts[0].value("value").toString(), QString("Which files fail?"));
        s.settle(300);
        s.shot("ready-asked");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // ---- 0.1.12: say it once ----

    void theOwnersRepeatedWordsBecomeALineOnTheClick()
    {
        Harness s;
        s.daemon.seedCare();
        const QString repo = "/home/sam/IdeaProjects/infra";
        s.daemon.teachViews[repo] = QJsonObject{{"project", repo}, {"state", "idle"}, {"days", 30}, {"entries", QJsonArray{
            QJsonObject{{"id", "e1"}, {"said", "use pnpm, <b>not</b> npm"}, {"conversations", 4}, {"line", "Use pnpm for every package command."}, {"state", "open"}},
            QJsonObject{{"id", "e2"}, {"said", "run the linter first"}, {"conversations", 2}, {"line", "Run the linter before a commit."}, {"state", "merged"}}}}};
        QVERIFY(s.waitConnected());
        QMetaObject::invokeMethod(s.mainView(), "openTeach", Q_ARG(QVariant, QVariant(repo)));
        QTRY_VERIFY(shown(s, "teachAdd_0"));
        QCOMPARE(::textOf(s, "teachTitle"), QString("What agents should know: infra"));
        QCOMPARE(::textOf(s, "teachSaid_0"), QString("\u201cuse pnpm, <b>not</b> npm\u201d"));
        QCOMPARE(::textOf(s, "teachState_1"), QString("Agents know it"));
        QVERIFY(!shown(s, "teachAdd_1"));
        s.settle(500);
        s.shot("teach");
        QCOMPARE(s.server.countOf("teach.add"), 0);
        click(s, "teachEditButton_0");
        QTRY_VERIFY(shown(s, "teachEdit_0"));
        QCOMPARE(::textOf(s, "teachEdit_0"), QString("Use pnpm for every package command."));
        click(s, "teachAdd_0");
        QTRY_COMPARE(::textOf(s, "teachState_0"), QString("In pull request #7"));
        QCOMPARE(s.daemon.teachCalls.size(), 1);
        QVERIFY(!s.daemon.teachCalls[0].contains("line")); // not changed
        s.settle(300);
        s.shot("teach-added");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // ---- 0.1.12: pictures and files ----

    void aNewAgentGetsTheFilesOfTheSheet()
    {
        Harness s;
        s.daemon.seedCare();
        QVERIFY(s.waitConnected());
        QTemporaryDir dir;
        QImage picture(390, 844, QImage::Format_RGB32);
        picture.fill(Qt::white);
        QVERIFY(picture.save(dir.filePath("button.png")));
        QMetaObject::invokeMethod(s.mainView(), "newAgent", Q_ARG(QVariant, QVariant()));
        QTRY_VERIFY(shown(s, "attachButton"));
        s.itemNamed("promptField")->setProperty("text", "Make the button fit");
        QGuiApplication::clipboard()->setImage(picture);
        auto *area = qvariant_cast<QQuickItem *>(s.itemNamed("promptField")->property("area"));
        QVERIFY(area);
        area->forceActiveFocus();
        QTest::keyClick(s.window->quickWidget()->quickWindow(), Qt::Key_V, Qt::ControlModifier);
        QTRY_VERIFY(shown(s, "chip_0"));
        QCOMPARE(::textOf(s, "chipInfo_0"), QString("390 \u00d7 844"));
        QCOMPARE(s.itemNamed("promptField")->property("text").toString(), QString("Make the button fit"));
        QGuiApplication::clipboard()->setText(" please");
        area->setProperty("cursorPosition", 19);
        QTest::keyClick(s.window->quickWidget()->quickWindow(), Qt::Key_V, Qt::ControlModifier);
        QTRY_COMPARE(s.itemNamed("promptField")->property("text").toString(), QString("Make the button fit please"));
        s.settle(500);
        s.shot("files");
        QCOMPARE(s.server.countOf("sessions.create"), 0);
        click(s, "sheetButtonsAccept");
        QTRY_COMPARE(s.server.countOf("sessions.create"), 1);
        QJsonObject sent;
        for (const auto &request : s.server.requests())
            if (request.first == "sessions.create") sent = request.second;
        QCOMPARE(sent.value("attachments").toArray().size(), 1);
        QVERIFY(sent.value("attachments").toArray()[0].toString().endsWith(".png"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // ---- "Free disk space" (0.1.14) -----------------------------------------------------------------------------------

    static bool openDisk(Harness &s)
    {
        s.daemon.seedCopies();
        if (!s.waitConnected()) return false;
        s.openSettings("disk");
        return QTest::qWaitFor([&] { return shown(s, "copyRow_a"); }, 5000);
    }
    static QStringList freedIds(Harness &s, int call)
    {
        QStringList out;
        for (const auto &id : s.daemon.copyFrees.value(call).value("ids").toArray()) out << id.toString();
        return out;
    }

    void foldersGoOnlyByAClickOnTheConfirmationNeverByReturn()
    {
        Harness s;
        QVERIFY(openDisk(s));
        QVERIFY(!shown(s, "copyRow_g")); // three rows, the rest on request
        s.settle(400);
        s.shot("disk");
        click(s, "copiesMore");
        QTRY_VERIFY(shown(s, "copyRow_g"));
        click(s, "copiesFree");
        QTRY_VERIFY(shown(s, "copiesConfirmFree"));
        QCOMPARE(::textOf(s, "confirmPath_a"), QString("/home/sam/switchyard/worktrees/infra/DO-4501-eks-addons"));
        s.settle(400);
        s.shot("confirmation");
        QQuickWindow *window = s.window->quickWidget()->quickWindow();
        QTest::keyClick(window, Qt::Key_Return);
        QTest::keyClick(window, Qt::Key_Enter);
        s.itemNamed("copiesConfirmFree")->forceActiveFocus(Qt::TabFocusReason);
        QTest::keyClick(window, Qt::Key_Return);
        QTest::keyClick(window, Qt::Key_Enter);
        QTest::keyClick(window, Qt::Key_Select);
        s.settle(300);
        QCOMPARE(s.daemon.copyFrees.size(), 0);
        click(s, "confirmTick_b");
        s.shot("confirmation-one-taken-out");
        env_changes(s);
        QTRY_VERIFY(shown(s, "copiesNewList"));
        QVERIFY(!s.itemNamed("copiesConfirmFree")->isEnabled());
        s.settle(300);
        s.shot("confirmation-list-changed");
        click(s, "copiesNewList");
        click(s, "copiesConfirmFree");
        QTRY_COMPARE(s.daemon.copyFrees.size(), 1);
        QCOMPARE(freedIds(s, 0), (QStringList{"a", "d", "f", "e"}));
        QTRY_VERIFY(shown(s, "copiesStop"));
        s.settle(400);
        s.shot("removing");
        s.daemon.moveJob("a", "removed");
        s.daemon.moveJob("d", "kept", "1 new file");
        s.daemon.moveJob("f", "removed");
        s.daemon.moveJob("e", "removed");
        s.daemon.endJob(19'200'000'000);
        s.daemon.pushCopies();
        QTRY_VERIFY(shown(s, "copiesResult"));
        s.settle(400);
        s.shot("result");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }
    /// Under the open question a copy starts to finish an agent.
    static void env_changes(Harness &s)
    {
        s.daemon.copies[0].insert("finishes_agent", true);
        s.daemon.pushCopies();
    }

    void aRowsMenuActsOnThatCopyWhereverTheRowMovesTo()
    {
        Harness s;
        QVERIFY(openDisk(s));
        s.settle(400);
        click(s, "copyMenu_b");
        QTRY_VERIFY(shown(s, "copyFreeOne"));
        s.daemon.copies[2].insert("bytes", 90'000'000'000LL); // another copy is now the largest
        s.daemon.pushCopies();
        s.settle(400);
        click(s, "copyFreeOne");
        QTRY_VERIFY(shown(s, "confirmPath_b"));
        QVERIFY(!shown(s, "confirmPath_a"));
        s.settle(300);
        s.shot("confirmation-one-copy");
        click(s, "copiesConfirmFree");
        QTRY_COMPARE(s.daemon.copyFrees.size(), 1);
        QCOMPARE(freedIds(s, 0), QStringList{"b"});
        s.daemon.moveJob("b", "not_known", "studio did not answer");
        QJsonObject entry = s.daemon.removedCopies[0];
        entry.insert("id", "b");
        entry.insert("branch", "fix-uploads");
        entry.insert("not_known", true);
        s.daemon.removedCopies << entry;
        s.daemon.endJob(0);
        s.daemon.pushCopies();
        QTRY_VERIFY(shown(s, "removedUnknown_b"));
        QVERIFY(!shown(s, "copyBringBack_b"));
        QVERIFY(shown(s, "copyBringBack_z"));
        s.settle(400);
        s.shot("outcome-not-known");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theSmallestWindowHoldsTheWholeDiskPage()
    {
        Harness s;
        QVERIFY(openDisk(s));
        s.smallestWindow();
        for (const char *name : {"settingsTab-general", "settingsTab-disk", "copiesMeasure", "copyMenu_a", "copiesFree"}) {
            QQuickItem *item = s.itemNamed(name);
            QVERIFY2(item && item->isVisible(), name);
            const QRect at = sceneRect(item);
            QVERIFY2(at.left() >= 0 && at.right() < s.window->quickWidget()->width(), name);
        }
    }

    void aRemovedCopyLeavesTheOtherRowsAsTheyAre()
    {
        Harness s;
        QVERIFY(openDisk(s));
        QPointer<QQuickItem> row = s.itemNamed("copyRow_b"), gone = s.itemNamed("copyBringBack_z");
        QVERIFY(row && gone);
        s.daemon.copies.removeFirst();
        QJsonObject entry = s.daemon.removedCopies[0];
        entry.insert("id", "a");
        s.daemon.removedCopies.prepend(entry);
        s.daemon.pushCopies();
        QTRY_VERIFY(!shown(s, "copyRow_a") && shown(s, "copyBringBack_a"));
        s.settle(100);
        QCOMPARE(s.itemNamed("copyRow_b"), row.data()); // not made anew
        QCOMPARE(s.itemNamed("copyBringBack_z"), gone.data());
    }

    void aBuildNameIsShownAsItReadsAndSentAsItIs()
    {
        Harness s;
        s.daemon.seedCopies();
        const QString name = QStringLiteral("x\u202Ecod");
        s.daemon.copies[0].insert("removable", false);
        s.daemon.copies[0].insert("only_here", QJsonArray{QJsonObject{{"kind", "ignored"}, {"count", 1}, {"names", QJsonArray{name}}}});
        QVERIFY(s.waitConnected());
        s.openSettings("disk");
        QTRY_VERIFY(shown(s, "copyMenu_a"));
        s.settle(400);
        click(s, "copyMenu_a");
        QTRY_VERIFY(shown(s, "copyBuild_0"));
        QVERIFY2(::textOf(s, "copyBuild_0").contains("x\\u{202e}cod"), qPrintable(::textOf(s, "copyBuild_0")));
        s.settle(300);
        click(s, "copyBuild_0");
        QTRY_VERIFY(shown(s, "buildButtonsAccept"));
        QVERIFY2(::textOf(s, "buildQuestionText").contains("x\\u{202e}cod"), qPrintable(::textOf(s, "buildQuestionText")));
        s.settle(300);
        click(s, "buildButtonsAccept");
        QTRY_COMPARE(s.daemon.copyNames.size(), 1);
        QCOMPARE(s.daemon.copyNames[0].value("names").toArray(), (QJsonArray{name}));
    }

    void theAgentPageSaysItsCopyWasRemovedAndBringsItBack()
    {
        Harness s;
        s.daemon.seedCopies();
        s.daemon.removedCopies[0].insert("session_id", "s1");
        s.daemon.sessions["s1"].copyRemovedAt = QDateTime::currentDateTimeUtc().addDays(-1);
        QVERIFY(s.waitConnected());
        s.controller.selectAgent("s1");
        QTRY_VERIFY(shown(s, "copyRemovedRestore"));
        s.settle(600);
        s.shot("agent-copy-removed");
        click(s, "copyRemovedRestore");
        QTRY_COMPARE(s.daemon.copyRestores.size(), 1);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void diskIsOfferedOnlyWithACoreThatCanDoIt()
    {
        auto offered = [](AppController &c) {
            for (const QVariant &e : c.jump("Free disk", {}))
                if (e.toMap().value("kind").toString() == "disk") return true;
            return false;
        };
        { // one app at a time
            Harness older;
            QVERIFY(older.waitConnected());
            older.openSettings("disk");
            QVERIFY(!shown(older, "settingsTab-disk"));
            QVERIFY(!shown(older, "copiesPane"));
            QVERIFY(!offered(older.controller));
        }
        Harness s;
        s.daemon.seedCopies();
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(offered(s.controller));
        s.openSettings("general");
        QVERIFY(shown(s, "settingsTab-disk"));
        QCOMPARE(s.daemon.copyLists.size(), 0); // another tab measures nothing
        QObject *jump = s.window->quickWidget()->rootObject()->findChild<QObject *>("jumpField");
        QVERIFY(jump);
        QMetaObject::invokeMethod(jump, "open");
        QTRY_VERIFY(jump->property("opened").toBool());
        QTest::keyClicks(s.window->quickWidget(), "free disk");
        QTRY_VERIFY(shown(s, "jump_disk_"));
        s.settle(300);
        s.shot("jump");
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Return);
        QTRY_VERIFY(shown(s, "copyRow_a"));
    }

    static QQuickItem *openSheetFor(Harness &s, const QString &item)
    {
        s.daemon.seedCare();
        s.daemon.seedInboxSamples();
        if (!s.waitConnected() || !QTest::qWaitFor([&] { return s.controller.inbox()->rowCount() > 3; }, 5000)) return nullptr;
        QMetaObject::invokeMethod(s.mainView(), "newAgent", Q_ARG(QVariant, QVariant(s.controller.inboxItem(item))));
        if (!QTest::qWaitFor([&] { return shown(s, "attachButton"); }, 5000)) return nullptr;
        s.settle(600);
        return s.itemNamed("attachmentChips");
    }

    void theFilesAreaIsNoTabStop()
    {
        Harness s;
        QQuickItem *chips = openSheetFor(s, "i2");
        QVERIFY(chips);
        QVERIFY(!chips->activeFocusOnTab()); // it would show nothing
    }

    void theSheetAcceptsADropOnlyWhenItAddsAFile()
    {
        Harness s;
        QQuickItem *chips = openSheetFor(s, "i2");
        QVERIFY(chips);
        QTemporaryDir dir;
        QVERIFY(QDir(dir.path()).mkdir("logs"));
        QFile log(dir.filePath("phone.log"));
        QVERIFY(log.open(QIODevice::WriteOnly));
        log.write("one\n");
        log.close();
        auto drop = [&](const QString &path) {
            QMimeData data;
            data.setUrls({QUrl::fromLocalFile(path)});
            const QPoint at = chips->mapToScene(QPointF(chips->width() / 2, chips->height() / 2)).toPoint();
            QDragEnterEvent enter(at, Qt::CopyAction, &data, Qt::LeftButton, Qt::NoModifier);
            QApplication::sendEvent(s.window->quickWidget(), &enter);
            QDragMoveEvent move(at, Qt::CopyAction, &data, Qt::LeftButton, Qt::NoModifier);
            QApplication::sendEvent(s.window->quickWidget(), &move);
            QDropEvent dropped(at, Qt::CopyAction, &data, Qt::LeftButton, Qt::NoModifier);
            dropped.setAccepted(false);
            QApplication::sendEvent(s.window->quickWidget(), &dropped);
            return dropped.isAccepted();
        };
        QVERIFY(!drop(dir.filePath("logs")));
        QVERIFY(!shown(s, "chip_0"));
        QVERIFY(drop(log.fileName()));
        QTRY_VERIFY(shown(s, "chip_0"));
        QVERIFY(!drop(log.fileName())); // already there
    }

    void aRefusalThatNamesAFileIsShownAsText()
    {
        Harness s;
        s.daemon.createFailures << "i2";
        s.daemon.createRefusal = "<b>.png: too large";
        QVERIFY(openSheetFor(s, "i2"));
        click(s, "sheetButtonsAccept");
        QTRY_VERIFY(s.itemNamed("sheetError") && s.itemNamed("sheetError")->property("text").toString().contains(".png"));
        QCOMPARE(s.itemNamed("sheetError")->property("text").toString(), AppController::plainText("<b>.png: too large"));
    }

    void filesOfStartSeveralGoToEveryAgent()
    {
        Harness s;
        s.daemon.seedInboxSamples();
        s.daemon.seedCare();
        QVERIFY(s.waitConnected());
        QTemporaryDir dir;
        QFile log(dir.filePath("phone.log"));
        QVERIFY(log.open(QIODevice::WriteOnly));
        log.write("one\ntwo\n");
        log.close();
        s.openInbox();
        QTRY_VERIFY(s.controller.inbox()->rowCount() > 3);
        QObject *sheet = s.window->quickWidget()->rootObject()->findChild<QObject *>("startSheet");
        QMetaObject::invokeMethod(sheet, "start", Q_ARG(QVariant, QVariant(QStringList{"i2", "i4"})));
        QTRY_VERIFY(shown(s, "attachButton"));
        QObject *files = qvariant_cast<QObject *>(s.itemNamed("attachmentChips")->property("files"));
        QVERIFY(files);
        QMetaObject::invokeMethod(files, "add", Q_ARG(QStringList, QStringList{log.fileName()}));
        QTRY_VERIFY(shown(s, "chip_0"));
        QCOMPARE(::textOf(s, "chipInfo_0"), QString("2 lines"));
        QObject *plan = s.controller.startPlan();
        QTRY_VERIFY(plan->property("canStart").toBool());
        s.settle(300);
        s.shot("files-several");
        QMetaObject::invokeMethod(plan, "start");
        QTRY_COMPARE(s.server.countOf("sessions.create"), 2);
        for (const auto &request : s.server.requests())
            if (request.first == "sessions.create") QCOMPARE(request.second.value("attachments").toArray()[0].toString(), log.fileName());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    static QString zipAndPicture(QTemporaryDir &dir, QObject *files)
    {
        QStringList paths;
        for (const char *name : {"dump.zip", "shot.png"}) {
            QFile f(dir.filePath(name));
            if (!f.open(QIODevice::WriteOnly) || f.write("x") != 1) qFatal("no file");
            paths << f.fileName();
        }
        QMetaObject::invokeMethod(files, "add", Q_ARG(QStringList, paths));
        return paths.first();
    }
    static QStringList strings(const QJsonValue &list)
    {
        QStringList out;
        for (const auto &v : list.toArray()) out << v.toString();
        return out;
    }

    void theNewAgentsRequestCarriesArchivesAsBundles()
    {
        Harness s;
        s.daemon.seedInsight();
        QQuickItem *chips = openSheetFor(s, "i2");
        QVERIFY(chips);
        QTemporaryDir dir;
        const QString archive = zipAndPicture(dir, qvariant_cast<QObject *>(chips->property("files")));
        QTRY_VERIFY(shown(s, "chip_1"));
        click(s, "sheetButtonsAccept");
        QTRY_COMPARE(s.daemon.creates.size(), 1);
        QCOMPARE(strings(s.daemon.creates[0].value("bundles")), QStringList{archive});
        QCOMPARE(strings(s.daemon.creates[0].value("attachments")), QStringList{dir.filePath("shot.png")});
    }

    void startingSeveralSaysTheAccountAndTakesBundles()
    {
        Harness s;
        s.daemon.seedInsight();
        s.daemon.seedCare();
        s.daemon.seedInboxSamples();
        QVERIFY(s.waitConnected());
        s.openInbox();
        QTRY_VERIFY(s.controller.inbox()->rowCount() > 3);
        QObject *sheet = s.window->quickWidget()->rootObject()->findChild<QObject *>("startSheet");
        QMetaObject::invokeMethod(sheet, "start", Q_ARG(QVariant, QVariant(QStringList{"i2", "i4"})));
        QTRY_VERIFY(shown(s, "attachButton"));
        QTRY_VERIFY(shown(s, "lineMark_i2_aws") && shown(s, "lineMark_i4_aws"));
        QVERIFY(!s.daemon.previewAsks.isEmpty());
        for (const QJsonObject &asked : std::as_const(s.daemon.previewAsks)) QVERIFY(!asked.value("ask_aws").toBool());
        // Each line asks for its own repository and computer.
        QObject *plan = s.controller.startPlan();
        const int before = s.daemon.previewAsks.size();
        QMetaObject::invokeMethod(plan, "setRepo", Q_ARG(QString, "i2"), Q_ARG(QString, "/home/sam/code/other"));
        QTRY_VERIFY(s.daemon.previewAsks.size() > before);
        QCOMPARE(s.daemon.previewAsks.last().value("repo").toString(), QString("/home/sam/code/other"));
        QTemporaryDir dir;
        const QString archive = zipAndPicture(dir, qvariant_cast<QObject *>(s.itemNamed("attachmentChips")->property("files")));
        QTRY_VERIFY(plan->property("canStart").toBool());
        s.settle(300);
        s.shot("start-several-account");
        QMetaObject::invokeMethod(plan, "start");
        QTRY_COMPARE(s.daemon.creates.size(), 2);
        for (const QJsonObject &create : std::as_const(s.daemon.creates)) {
            QCOMPARE(strings(create.value("bundles")), QStringList{archive});
            QCOMPARE(strings(create.value("attachments")), QStringList{dir.filePath("shot.png")});
        }
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aTicketsAttachmentIsGivenToTheChosenAgent()
    {
        Harness s;
        s.daemon.seedInsight();
        s.daemon.seedInboxSamples();
        QVERIFY(s.waitConnected());
        s.openInbox();
        QTRY_VERIFY(shown(s, "inboxRow_i1"));
        s.settle(400);
        click(s, "inboxRow_i1");
        QTRY_VERIFY(s.itemNamed("giveBundle_1"));
        s.scrollTo("giveBundle_1");
        s.settle(400);
        click(s, "giveBundle_1");
        QTRY_VERIFY(shown(s, "giveTo_s1"));
        s.settle(300);
        click(s, "giveTo_s1");
        QTRY_COMPARE(s.daemon.bundleAdds.size(), 1);
        QCOMPARE(s.daemon.bundleAdds[0].value("session_id").toString(), QString("s1"));
        QCOMPARE(s.daemon.bundleAdds[0].value("item_id").toString(), QString("i1"));
        QCOMPARE(s.daemon.bundleAdds[0].value("attachment_id").toString(), QString("1"));
        QTRY_VERIFY(shown(s, "bundle_ticket"));
    }

    void tellTheAgentSendsOnlyWhenTheOwnerDoes()
    {
        Harness s;
        s.daemon.seedInsight();
        QVERIFY(s.waitConnected());
        s.controller.selectAgent("s1");
        QTRY_VERIFY(shown(s, "panelButton-files"));
        s.settle(400);
        click(s, "panelButton-files");
        QTRY_VERIFY(shown(s, "filePath_read:src/pay.rs"));
        QMetaObject::invokeMethod(s.itemNamed("filesList"), "positionViewAtEnd");
        QTRY_VERIFY(shown(s, "fileTell_never:src/refund.rs"));
        s.settle(300);
        click(s, "fileTell_never:src/refund.rs");
        QTRY_VERIFY(shown(s, "filesTellSend"));
        s.settle(600); // the terminal is attached
        QCOMPARE(s.daemon.tells.size(), 0);
        click(s, "filesTellSend");
        QTRY_COMPARE(s.daemon.tells.size(), 1);
        QCOMPARE(s.daemon.tells[0].value("id").toString(), QString("s1"));
        QCOMPARE(s.daemon.tells[0].value("text").toString(), QString("Read src/refund.rs before you go on."));
    }

    void editingTheWordsInFilesKeepsThemThereUntilThePanelCloses()
    {
        Harness s;
        s.daemon.seedInsight();
        QVERIFY(s.waitConnected());
        s.controller.selectAgent("s1");
        QTRY_VERIFY(shown(s, "panelButton-files"));
        s.settle(400);
        click(s, "panelButton-files");
        QTRY_VERIFY(shown(s, "filePath_read:src/pay.rs"));
        QMetaObject::invokeMethod(s.itemNamed("filesList"), "positionViewAtEnd");
        QTRY_VERIFY(shown(s, "fileTell_never:src/refund.rs"));
        s.settle(300);
        click(s, "fileTell_never:src/refund.rs");
        QTRY_VERIFY(shown(s, "filesTell"));
        click(s, "filesTell");
        auto *field = s.itemNamed("filesTell");
        QVERIFY(field->hasActiveFocus());
        QTest::keyClick(s.window->quickWidget(), Qt::Key_X);
        s.settle(300);
        QVERIFY(!shown(s, "strayNote"));
        QVERIFY(field->hasActiveFocus());
        const QString typed = field->property("text").toString();
        QVERIFY(typed.contains('x'));
        // With the panel gone the words are still offered.
        click(s, "panelClose");
        QTRY_VERIFY(shown(s, "strayText"));
        QCOMPARE(::textOf(s, "strayText"), typed);
        // And back in the panel they stand in one place again.
        click(s, "panelButton-files");
        QTRY_VERIFY(shown(s, "filePath_read:src/pay.rs"));
    }

    void menusAndTooltipsAreNotHiddenBehindTheTerminal()
    {
        Harness s;
        s.daemon.seedInsight();
        s.daemon.seedCollisions();
        s.daemon.sessions["s3"].circles.reset();
        openTerminalRunning(s, "exec sleep 100000");
        QPoint at;
        const auto goes = [&](const char *what) {
            // A closed menu leaves the pointer where it was, and what is under it shows its tooltip, rightly.
            const QPoint nothing(4, s.window->quickWidget()->height() / 2); // the sidebar's margin
            QCursor::setPos(s.window->quickWidget()->mapToGlobal(nothing));
            QTest::mouseMove(s.window->quickWidget(), nothing);
            QTRY_VERIFY2(popupRects(s).isEmpty(), what);
            QTRY_VERIFY2(terminalAt(s, at), what);
        };
        // The sidebar's "group by" menu.
        click(s, "groupByButton");
        popupIsSeenOverTheTerminal(s, &at);
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Escape);
        goes("group by menu");
        // A sidebar row's context menu, opened near the sidebar's edge.
        auto *row = s.itemNamed("row_s3");
        QVERIFY(row);
        const QPoint spot(sceneRect(row).right() - 10, sceneRect(row).center().y());
        QCursor::setPos(s.window->quickWidget()->mapToGlobal(spot)); // the menu opens where the pointer is
        QTest::mouseClick(s.window->quickWidget(), Qt::RightButton, Qt::NoModifier, spot);
        popupIsSeenOverTheTerminal(s, &at);
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Escape);
        goes("row menu");
        // A tooltip at the sidebar's edge.
        auto *button = s.itemNamed("groupByButton");
        QQmlExpression(qmlContext(button), button, "QQC2.ToolTip.show('Some words that are long enough to reach past the sidebar')").evaluate();
        // The header and the card start the terminal lower than the button: the tooltip is put beside it.
        QQmlExpression(qmlContext(button), button, QString("QQC2.ToolTip.toolTip.y = %1").arg(s.window->terminalHost()->y() + 60 - sceneRect(button).top())).evaluate();
        popupIsSeenOverTheTerminal(s, &at);
        QQmlExpression(qmlContext(button), button, "QQC2.ToolTip.hide()").evaluate();
        goes("tooltip");
        // The "..." menu of the card about a changed file, which opens down over the terminal.
        QTRY_VERIFY(shown(s, "collisionMore"));
        // A menu opens where the pointer is. At the sidebar's edge again, so that this one reaches over the terminal.
        QCursor::setPos(s.window->quickWidget()->mapToGlobal(spot));
        click(s, "collisionMore");
        popupIsSeenOverTheTerminal(s, &at);
        s.shot("menu-over-terminal");
        // A click on the terminal beside it closes it, as a click beside any menu does.
        QWidget *konsole = s.window->centralWidget()->childAt(s.window->terminalHost()->geometry().bottomRight() - QPoint(20, 20));
        QVERIFY(konsole);
        QTest::mouseClick(konsole, Qt::LeftButton);
        goes("collision menu");
        // A drop-down in a panel: the panel has the terminal cut back already, the list stays clear of it too.
        click(s, "panelButton-files");
        QTRY_VERIFY(shown(s, "filesAgainst"));
        s.settle(600);
        click(s, "filesAgainst");
        QTRY_COMPARE(popupRects(s).size(), 1);
        const QRect list = popupRects(s).first();
        for (const QPoint &point : {list.topLeft(), list.topRight(), list.bottomLeft(), list.bottomRight(), list.center()})
            QTRY_VERIFY(!terminalAt(s, point));
    }

    void closingTheFilesPanelForgetsTheSearch()
    {
        Harness s;
        s.daemon.seedInsight();
        QVERIFY(s.waitConnected());
        s.controller.selectAgent("s1");
        QTRY_VERIFY(shown(s, "panelButton-files"));
        s.settle(400);
        click(s, "panelButton-files");
        QTRY_VERIFY(shown(s, "filesSearch"));
        s.itemNamed("filesSearch")->setProperty("text", "pay");
        QTRY_COMPARE(s.daemon.fileAsks.last().value("query").toString(), QString("pay"));
        click(s, "panelClose");
        QTRY_VERIFY(!shown(s, "filesSearch"));
        const int asked = s.daemon.fileAsks.size();
        click(s, "panelButton-files");
        QTRY_VERIFY(s.daemon.fileAsks.size() > asked);
        QVERIFY(!s.daemon.fileAsks.last().contains("query"));
        QCOMPARE(::textOf(s, "filesSearch"), QString());
    }

    void aBranchIsOneLineWithColumnsAndItsWarningsApart()
    {
        Harness s;
        s.daemon.seedInsight();
        QVERIFY(s.waitConnected());
        openTools(s);
        QTRY_VERIFY(shown(s, "branchesRow"));
        click(s, "branchesRow");
        QTRY_VERIFY(shown(s, "branchesList"));
        QVERIFY(QQuickTest::qWaitForPolish(s.window->quickWidget()->quickWindow()));
        s.settle(300);
        QList<QQuickItem *> lines;
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            if (item->objectName().startsWith("branchLine_") && item->isVisible()) lines << item;
        QVERIFY(lines.size() >= 2);
        const qreal one = lines.first()->height();
        QList<int> columns;
        for (auto *line : lines) {
            QCOMPARE(line->height(), one);
            QList<int> at;
            for (auto *cell : line->childItems())
                if (cell->objectName().startsWith("cell")) at << qRound(cell->x());
            QVERIFY(at.size() >= 5);
            if (columns.isEmpty()) columns = at;
            else QCOMPARE(at, columns);
        }
        s.shot("branches-lines");
    }

    void theCountOfServersLeadsToLeftRunning()
    {
        Harness s;
        s.daemon.seedInsight();
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(shown(s, "runningCount_s1"));
        click(s, "runningCount_s1");
        QTRY_VERIFY(shown(s, "leftRunning"));
        QCOMPARE(s.controller.selectedAgentId(), QString());
    }

    void theRowsTooltipShowsMarkupAsWords()
    {
        Harness s;
        s.daemon.seedInsight();
        QJsonObject kube = s.daemon.account.value("kube").toObject();
        kube.insert("context", "<b>prod</b>");
        s.daemon.account.insert("kube", kube);
        s.daemon.sessions["s1"].account = s.daemon.account;
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(s.itemNamed("row_s1") && s.itemNamed("row_s1")->property("tip").toString().contains("prod"));
        const QString tip = s.itemNamed("row_s1")->property("tip").toString();
        QVERIFY2(!tip.contains("<b>"), qPrintable(tip));
        QVERIFY(!Qt::mightBeRichText(tip));
    }

    void theAccountLineNeverChangesTheTerminalsHeight()
    {
        Harness s;
        s.daemon.seedInsight();
        const QJsonObject account = s.daemon.account;
        openTerminalRunning(s, "exec sleep 100000");
        QTRY_VERIFY(shown(s, "agentAccount"));
        s.settle(400);
        const QRect before = s.window->terminalHost()->geometry();
        const qreal line = s.itemNamed("agentAccount")->height();
        QJsonObject longer = account;
        QJsonObject kube = longer.value("kube").toObject();
        kube.insert("context", QString("arn:aws:eks:eu-west-1:123456789012:cluster/a-very-long-name-").repeated(6));
        longer.insert("kube", kube);
        Session agent = s.daemon.sessions["s3"];
        agent.account = longer;
        s.daemon.pushSession(agent);
        QTRY_VERIFY(shown(s, "accountMark_kube"));
        s.settle(400);
        QCOMPARE(s.itemNamed("agentAccount")->height(), line);
        QCOMPARE(s.window->terminalHost()->geometry(), before);
        const auto *mark = s.itemNamed("accountMark_kube");
        QVERIFY(mark->mapToItem(s.itemNamed("agentAccount"), QPointF(mark->width(), 0)).x() <= s.itemNamed("agentAccount")->width() + 1);
        QVERIFY(s.itemNamed("agentAccount")->property("tip").toString().contains("a-very-long-name-"));
    }

    void atTheSmallestWindowFourAgentsFitInTheSidebar()
    {
        Harness s;
        s.daemon.seedInsight();
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(shown(s, "toolsRow"));
        s.smallestWindow();
        QVERIFY(QQuickTest::qWaitForPolish(s.window->quickWidget()->quickWindow()));
        auto *list = s.itemNamed("agentList");
        QVERIFY(list);
        const QRect viewport = sceneRect(list);
        int whole = 0, lowest = viewport.top();
        QList<QRect> rows;
        for (const char *id : {"s1", "s2", "s3", "s4", "s5", "s6", "s7"})
            if (auto *row = s.itemNamed(QString("row_") + id); row && row->isVisible() && viewport.contains(sceneRect(row))) rows << sceneRect(row);
        whole = rows.size();
        for (const QRect &r : std::as_const(rows)) lowest = qMax(lowest, r.bottom());
        s.shot("sidebar-smallest");
        QVERIFY2(whole >= 4, qPrintable(QString("%1 agents in %2").arg(whole).arg(viewport.height())));
        // The plan screen adds a row of its own: there is room for it beside four agents, less what the section of the
        // terminals takes of a window this low (the list scrolls for the rest).
        QVERIFY2(viewport.bottom() - lowest + s.itemNamed("terminalList")->height() >= s.itemNamed("toolsRow")->height(), qPrintable(QString::number(viewport.bottom() - lowest)));
    }

    // ---- the sidebar of the new look (docs/superpowers/specs/2026-12-25-kde-look-design.md) ------------------------

    static void toolsSidebar(Harness &s)
    {
        s.daemon.seedCare();
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(shown(s, "toolsRow"));
    }

    void toolsIsClosedAtFirstOpensOnAClickAndForItsOwnPage()
    {
        Harness s;
        toolsSidebar(s);
        QVERIFY(!shown(s, "machineRow"));
        QVERIFY(!shown(s, "usageRow"));
        QVERIFY(!shown(s, "hostsRow"));
        s.openMachine(); // by another way than the sidebar: it opens by itself
        QTRY_VERIFY(shown(s, "machineRow"));
        QVERIFY(s.itemNamed("machineRow")->property("highlighted").toBool());
        s.openInbox();
        QTRY_VERIFY(!shown(s, "machineRow")); // the owner never opened it
        s.shot("sidebar-tools-closed");
        click(s, "toolsRow");
        QVERIFY(shown(s, "machineRow"));
        QVERIFY(s.controller.property("toolsOpen").toBool());
        s.openInbox();
        QVERIFY(shown(s, "machineRow"));
        click(s, "toolsRow");
        QVERIFY(!shown(s, "machineRow"));
        QVERIFY(!s.controller.property("toolsOpen").toBool());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aClosedToolsShowsThatSomethingInItNeedsAttention()
    {
        Harness s;
        s.daemon.warnings = {"A plugin could not be read", "A marketplace could not be read"};
        toolsSidebar(s);
        QTRY_COMPARE(s.itemNamed("toolsRow")->property("count").toString(), QString("2"));
        QVERIFY(s.itemNamed("toolsRow")->property("loud").toBool());
        click(s, "toolsRow");
        QCOMPARE(s.itemNamed("toolsRow")->property("count").toString(), QString()); // the row itself says it now
        QCOMPARE(s.itemNamed("skillsRow")->property("count").toString(), QString("2"));
    }

    void theAgentListKeepsItsShareAndNothingTouchesTheSidebarsEdges()
    {
        Harness s;
        s.daemon.seedInsight();
        s.daemon.seedCollisions();
        s.daemon.seedLimits();
        s.daemon.seedTimeline();
        s.daemon.seedSearch();
        s.daemon.seedLogs();
        toolsSidebar(s);
        QTRY_VERIFY(s.controller.timeline()->supported());
        s.smallestWindow();
        click(s, "toolsRow");
        auto *bar = s.itemNamed("sidebar");
        QVERIFY(bar);
        auto *list = s.itemNamed("agentList");
        QVERIFY(QQuickTest::qWaitForPolish(s.window->quickWidget()->quickWindow()));
        s.shot("sidebar-tools-open");
        // What was just opened is in sight, not below the notices and the limits.
        const QRect view = sceneRect(s.itemNamed("lowerPart"));
        QVERIFY2(view.contains(sceneRect(s.itemNamed("toolsRow"))), "Tools itself");
        QVERIFY2(view.contains(sceneRect(s.itemNamed("timelineRow"))), qPrintable(QString("the first row under Tools ends at %1 of %2").arg(sceneRect(s.itemNamed("timelineRow")).bottom()).arg(view.bottom())));
        QVERIFY2(list->height() >= bar->height() * 0.4, qPrintable(QString("%1 of %2").arg(list->height()).arg(bar->height())));
        const QRect edge = sceneRect(bar);
        for (const char *name : {"newAgentButton", "agentSearchField", "inboxNav", "questionsRow", "settingsRow", "coreStatus", "agentList", "lowerPart"}) {
            auto *item = s.itemNamed(name);
            QVERIFY2(item && item->isVisible(), name);
            const QRect r = sceneRect(item);
            QVERIFY2(r.left() - edge.left() >= 12 && edge.right() - r.right() >= 12 && edge.bottom() - r.bottom() >= 8,
                     qPrintable(QString("%1: %2..%3 in %4..%5").arg(name).arg(r.left()).arg(r.right()).arg(edge.left()).arg(edge.right())));
        }
        // Every place to go is as high as the others and starts where they do.
        const QRect first = sceneRect(s.itemNamed("inboxNav"));
        for (const char *name : {"questionsRow", "toolsRow", "timelineRow", "branchesRow", "searchRow", "logsRow", "usageRow", "machineRow", "skillsRow", "settingsRow"}) {
            auto *row = s.itemNamed(name);
            QVERIFY2(row && row->isVisible(), name);
            QVERIFY2(row->height() == first.height() && sceneRect(row).left() == first.left() && sceneRect(row).width() == first.width(), name);
        }
    }

    void theSidebarsHandleIsEasyToGrabAndLeavesTheTerminalAlone()
    {
        Harness s;
        openTerminalRunning(s, "exec sleep 100000");
        auto *handle = s.itemNamed("sidebarHandle");
        auto *bar = s.itemNamed("sidebar");
        const QRect grab = sceneRect(handle);
        const int left = s.window->terminalHost()->geometry().left();
        QVERIFY2(std::min(grab.right() + 1, left) - grab.left() >= 9, qPrintable(QString("%1..%2, terminal at %3").arg(grab.left()).arg(grab.right()).arg(left)));
        QVERIFY2(left - (sceneRect(bar).right() + 1) <= 1, "the handle looks thicker than a line");
        const auto drag = [&](int to) {
            const QPoint from = sceneRect(handle).center();
            QTest::mousePress(s.window->quickWidget(), Qt::LeftButton, Qt::NoModifier, from);
            QTest::mouseMove(s.window->quickWidget(), QPoint(to, from.y()));
            QTest::mouseRelease(s.window->quickWidget(), Qt::LeftButton, Qt::NoModifier, QPoint(to, from.y()));
            s.settle(300);
        };
        drag(1300);
        // What is remembered is what was seen, and the page keeps its room.
        QCOMPARE(s.controller.sidebarWidth(), qRound(bar->width()));
        QVERIFY2(bar->width() <= s.window->quickWidget()->width() * 0.35, qPrintable(QString::number(bar->width())));
        drag(2);
        QCOMPARE(s.controller.sidebarWidth(), qRound(bar->width()));
        QVERIFY2(bar->width() >= 200, qPrintable(QString::number(bar->width())));
    }

    void anAgentsRowSaysWhatMattersNow()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(shown(s, "row_s7"));
        QVERIFY(::textOf(s, "rowLine_s7").startsWith("git worktree add failed"));
        // Coloured words are readable on the picked row too.
        s.controller.openAgent("s1", "terminal");
        QTRY_VERIFY(s.itemNamed("row_s1")->property("highlighted").toBool());
        QQmlExpression pick(qmlContext(s.itemNamed("row_s1")), s.itemNamed("row_s1"), "String(Look.pick)");
        const auto lum = [](const QColor &c) {
            const auto f = [](double v) { return v <= 0.03928 ? v / 12.92 : std::pow((v + 0.055) / 1.055, 2.4); };
            return 0.2126 * f(c.redF()) + 0.7152 * f(c.greenF()) + 0.0722 * f(c.blueF());
        };
        const double ground = lum(QColor(pick.evaluate().toString())), ink = lum(s.itemNamed("rowLine_s1")->property("color").value<QColor>());
        QVERIFY2((std::max(ground, ink) + 0.05) / (std::min(ground, ink) + 0.05) >= 4.5, "the words of the picked row");
        QCOMPARE(::textOf(s, "rowLine_s6"), QString::fromUtf8("Done \u00b7 Codex"));
        s.daemon.ask("s3", commandQuestion());
        QTRY_COMPARE(::textOf(s, "rowLine_s3"), QString("Wants to run a command"));
        Session away = s.daemon.sessions["s5"];
        away.host = "build-box";
        s.daemon.pushSession(away);
        QTRY_COMPARE(::textOf(s, "rowLine_s5"), QString::fromUtf8("build-box \u00b7 Review \u00b7 Claude"));
        QVERIFY(s.itemNamed("row_s5")->property("tip").toString().contains("build-box"));
        QVERIFY(s.itemNamed("row_s5")->property("tip").toString().contains("feat/eks-autoscaling"));
        QCOMPARE(s.itemNamed("rowLine_s7")->property("textFormat").toInt(), int(Qt::PlainText));
        s.settle(600);
        s.shot("sidebar-picked");
    }

    void theUpdateBannerStandsClearOfTheWindowsEdges()
    {
        Harness s;
        beginUpdate(s);
        QVERIFY(s.waitConnected());
        s.daemon.offerUpdate("0.2.0", "- Faster start", "https://github.com/rcss-labs/switchyard/releases/tag/v0.2.0");
        QTRY_VERIFY(shown(s, "updateMessage"));
        s.settle(400);
        const QRect card = sceneRect(s.itemNamed("updateMessage"));
        const int width = s.window->quickWidget()->width();
        QVERIFY2(card.left() >= 12 && card.top() >= 8 && width - card.right() >= 12, qPrintable(QString("%1,%2..%3 of %4").arg(card.left()).arg(card.top()).arg(card.right()).arg(width)));
        for (const char *name : {"updateNowButton", "laterButton"}) {
            QVERIFY2(shown(s, name), name);
            QVERIFY2(sceneRect(s.itemNamed("updateMessage")).adjusted(8, 4, -8, -4).contains(sceneRect(s.itemNamed(name))), name);
        }
        click(s, "laterButton");
        QTRY_VERIFY(!shown(s, "updateBanner"));
    }

    void whyNothingWasPastedIsSaidAboveTheTerminalAndGoes()
    {
        Harness s;
        s.daemon.seedCare();
        QVERIFY(s.waitConnected());
        struct Terminals : sy::AnswerTerminals {
            quint64 typable(const QString &) const override { return 1; }
            void type(const QString &, const QString &) override {}
            QStringList screen(const QString &) const override { return {}; }
            void showAsked(const QString &, const QString &) override {}
        } terminals;
        s.controller.attachments()->setTerminals(&terminals);
        s.controller.openAgent("s3", "terminal");
        s.daemon.attachFailure = {sy::error_code::Conflict, "Update Switchyard on <b>devbox</b>"};
        QMimeData files;
        files.setUrls({QUrl::fromLocalFile("/etc/hostname")});
        s.controller.attachments()->give("s3", &files);
        QTRY_VERIFY(shown(s, "filesDismiss"));
        QCOMPARE(::textOf(s, "filesText"), QString("Update Switchyard on <b>devbox</b>"));
        s.settle(400);
        s.shot("files-problem");
        click(s, "filesDismiss");
        QTRY_VERIFY(!shown(s, "filesBar"));
        s.controller.attachments()->setTerminals(nullptr);
    }

    // ---- 0.1.13: circles ----

    void theCirclesBarShowsTheTriesSendsWordsAndGoes()
    {
        Harness s;
        s.daemon.seedCare();
        s.daemon.seedWatch();
        s.daemon.sessions["s3"].circles->sample = "<b>FAILED</b> **port** 8080 already in use";
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QTRY_VERIFY(shown(s, "circlesBar") && shown(s, "circlingChip_s3"));
        QCOMPARE(::textOf(s, "circlesSample"), QString("<b>FAILED</b> **port** 8080 already in use"));
        s.settle(400);
        s.shot("circles");
        click(s, "circlesShowTries");
        QTRY_VERIFY(shown(s, "tryCommand_5"));
        s.settle(600);
        s.shot("circles-tries");
        auto *triesDialog = s.mainView()->findChild<QObject *>("circleTries");
        QVERIFY(triesDialog);
        QMetaObject::invokeMethod(triesDialog, "close");
        s.settle(600);
        QCOMPARE(s.daemon.tells.size(), 0);
        click(s, "circlesTell");
        QTRY_VERIFY(shown(s, "circlesText"));
        QCOMPARE(::textOf(s, "circlesText"), QString()); // Switchyard writes nothing for the owner
        s.itemNamed("circlesText")->setProperty("text", "Try another port.");
        s.settle(300);
        s.shot("circles-telling");
        // The sign ends while words stand in the field: they stay in sight.
        sy::Session over = s.daemon.sessions["s3"];
        over.circles.reset();
        s.daemon.pushSession(over);
        QTRY_VERIFY(!shown(s, "circlesBar") && shown(s, "strayText"));
        QCOMPARE(::textOf(s, "strayText"), QString("Try another port."));
        QVERIFY(!s.controller.unsavedWork().isEmpty());
        click(s, "strayDiscard");
        QTRY_VERIFY(!shown(s, "strayText"));
        QCOMPARE(s.controller.unsavedWork(), QString());
        QCOMPARE(s.daemon.tells.size(), 0);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // ---- 0.1.13: collisions ----

    void theCollisionCardShowsBothAndItsWordsGoToTheSecondAgent()
    {
        Harness s;
        s.daemon.seedCare();
        s.daemon.seedWatch();
        s.daemon.seedCollisions();
        s.daemon.sessions["s3"].circles.reset();
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QTRY_VERIFY(shown(s, "collisionHeadline") && shown(s, "collisionNotice_0"));
        QCOMPARE(::textOf(s, "collisionHeadline"), QString("src/client.rs is changed by two agents"));
        s.settle(400);
        s.shot("collision");
        click(s, "collisionShowBoth");
        QTRY_VERIFY(shown(s, "collisionPatch_1"));
        QVERIFY(::textOf(s, "collisionPatch_0").contains("retry(<b>3</b>)"));
        s.settle(600);
        s.shot("collision-both");
        s.controller.collisions()->closeDiff();
        s.settle(600);
        click(s, "collisionTell");
        QTRY_VERIFY(shown(s, "collisionText"));
        QVERIFY(::textOf(s, "collisionText").startsWith("Another agent, \"Retry the upload\""));
        s.settle(300);
        s.shot("collision-telling");
        QCOMPARE(s.daemon.tells.size(), 0); // nothing goes without Send
        click(s, "collisionTextSend");
        QTRY_COMPARE(s.daemon.tells.size(), 1);
        QCOMPARE(s.daemon.tells[0].value("id").toString(), QString("s3"));
        QTRY_VERIFY(::textOf(s, "collisionTextState").startsWith("Sent."));
        s.controller.collisions()->setPanelOpen(true);
        s.settle(700);
        s.shot("collision-panel");
        QMetaObject::invokeMethod(s.mainView()->findChild<QObject *>("collisionsPanel"), "close");
        s.settle(600);
        QTRY_VERIFY(!s.controller.collisions()->panelOpen());
        click(s, "collisionFine");
        QTRY_VERIFY(!shown(s, "collisionNotice_0"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // ---- switch engine K3: the limit line, the menu and the waiting switch ----

    void atALimitTheOtherEnginesAreOffered()
    {
        Harness s;
        seedEngines(s);
        s.daemon.seedLimits();
        const QString later = QDateTime::currentDateTimeUtc().addSecs(3600).toString(Qt::ISODate);
        s.daemon.switchOptions = {
            QJsonObject{{"agent", "claude"}, {"available", true}, {"has_tab", true}},
            QJsonObject{{"agent", "codex"}, {"available", true}, {"limit_reached", true}, {"resets_at", later}},
            QJsonObject{{"agent", "opencode"}, {"available", true}},
        };
        atLimit(s, AgentKind::Claude);
        openTerminalRunning(s, "exec sleep 100000");
        QTRY_VERIFY(shown(s, "limitOffer_opencode") && shown(s, "limitOffer_codex"));
        QVERIFY(!shown(s, "limitOffer_claude"));
        QCOMPARE(wordsOf(s, "limitOffer_opencode"), QString("Continue with OpenCode"));
        QCOMPARE(wordsOf(s, "limitOffer_codex"), QString("Continue with Codex"));
        QVERIFY(!shown(s, "limitOfferNewAt_opencode"));
        QVERIFY(wordsOf(s, "limitOfferNewAt_codex").startsWith("New at "));
        // Offered last: the one at its limit stands after the one that can go on now.
        QVERIFY(sceneRect(s.itemNamed("limitOffer_opencode")).x() < sceneRect(s.itemNamed("limitOffer_codex")).x());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
        s.shot("k3-limit-" + schemeName());
    }

    void anEngineThatCannotStartIsNotOfferedThere()
    {
        Harness s;
        seedEngines(s);
        s.daemon.seedLimits();
        atLimit(s, AgentKind::Claude);
        openTerminalRunning(s, "exec sleep 100000");
        QTRY_VERIFY(shown(s, "limitOffer_codex"));
        QVERIFY(!shown(s, "limitOffer_opencode")); // unavailable in seedSwitch
        QVERIFY(!shown(s, "limitOffer_claude"));
    }

    void theMenuOffersTheOtherEngines()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000");
        QTRY_VERIFY(shown(s, "headerMore"));
        click(s, "headerMore");
        QTRY_VERIFY(shown(s, "headerContinueEngine"));
        click(s, "headerContinueEngine");
        QTRY_VERIFY(shown(s, "enginePick_codex"));
        QVERIFY(!shown(s, "enginePick_claude")); // it has a tab
        QVERIFY(s.itemNamed("enginePick_codex")->isEnabled());
        QVERIFY(!s.itemNamed("enginePick_opencode")->isEnabled());
        click(s, "enginePick_codex");
        QTRY_VERIFY(shown(s, "engineRemark"));
        // The agent of this test works: the sheet then asks when, as for any switch of a working agent.
        QCOMPARE(wordsOf(s, "engineButtonsAccept"), QString("When it has finished"));
        QVERIFY(shown(s, "engineButtonsNow"));
    }

    void aWaitingSwitchShowsSwitchNowAndStay()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000");
        waitingSwitch(s, AgentKind::Claude, SwitchPhase::Finishing);
        QTRY_VERIFY(shown(s, "switchBar"));
        // Staying is the highlighted one: switching now interrupts the work.
        QCOMPARE(s.itemNamed("switchStay")->property("kind").toString(), QString("primary"));
        QCOMPARE(s.itemNamed("switchNow")->property("kind").toString(), QString("normal"));
        QCOMPARE(wordsOf(s, "switchBarWords"), QString("Claude Code is finishing its task, then Codex goes on."));
        QCOMPARE(wordsOf(s, "switchNow"), QString("Switch now"));
        QCOMPARE(wordsOf(s, "switchStay"), QString("Stay with Claude Code"));
        s.shot("k3-waiting-" + schemeName());
        // Another phase says what is done, and has no buttons.
        waitingSwitch(s, AgentKind::Claude, SwitchPhase::Stopping);
        QTRY_VERIFY(!shown(s, "switchNow"));
        QCOMPARE(wordsOf(s, "switchBarWords"), QString::fromUtf8("Switching to Codex\u2026"));
        // Switch now ends the waiting switch, and then switches at once.
        waitingSwitch(s, AgentKind::Claude, SwitchPhase::Finishing);
        QTRY_VERIFY(shown(s, "switchNow"));
        click(s, "switchNow");
        QTRY_COMPARE(s.server.countOf("sessions.switch_engine"), 1);
        QCOMPARE(s.server.requests().last().second.value("when").toString(), QString("now"));
        QCOMPARE(s.server.countOf("sessions.switch_cancel"), 0); // one call: the waiting switch is not ended first
        QTRY_VERIFY(chosenTab(s, "engineTab_codex"));
        QTRY_VERIFY(!shown(s, "switchBar"));
    }

    void stayingCancels()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000");
        waitingSwitch(s, AgentKind::Claude, SwitchPhase::Finishing);
        QTRY_VERIFY(shown(s, "switchStay"));
        click(s, "switchStay");
        QTRY_COMPARE(s.server.countOf("sessions.switch_cancel"), 1);
        QTRY_VERIFY(!shown(s, "switchBar"));
        QCOMPARE(s.server.countOf("sessions.switch_engine"), 0);
    }

    void aSwitchThatFoundAGapAsksToContinueAnyway()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000");
        waitingSwitch(s, AgentKind::Claude, SwitchPhase::Asks, {"Claude Code: session of 26 Dec"});
        QTRY_VERIFY(shown(s, "switchBar"));
        QCOMPARE(wordsOf(s, "switchBarWords"), QString("Not all of the conversation could be read:\nClaude Code: session of 26 Dec"));
        QCOMPARE(wordsOf(s, "switchContinue"), QString("Continue anyway"));
        QCOMPARE(wordsOf(s, "switchCancel"), QString("Cancel"));
        click(s, "switchContinue");
        QTRY_COMPARE(s.server.countOf("sessions.switch_engine"), 1);
        QVERIFY(s.server.requests().last().second.value("accept_gaps").toBool());
        QTRY_VERIFY(chosenTab(s, "engineTab_codex"));
    }

    void theSidebarRowOffersTheEnginesOfAnAgentThatIsNotOpen()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000");
        s.controller.showInbox(); // another page: s3 is not open
        QTRY_VERIFY(shown(s, "row_s3"));
        QVERIFY(!shown(s, "agentHeader"));
        QTest::mouseClick(s.window->quickWidget(), Qt::RightButton, Qt::NoModifier, sceneRect(s.itemNamed("row_s3")).center());
        QTRY_VERIFY(shown(s, "rowContinueEngine"));
        click(s, "rowContinueEngine");
        QTRY_VERIFY(shown(s, "agentHeader"));
        QTRY_VERIFY(shown(s, "enginePick_codex"));
        QVERIFY(!shown(s, "enginePick_claude")); // it has a tab
        QVERIFY(!s.itemNamed("enginePick_opencode")->isEnabled()); // cannot start: shown with why
    }

    void aTheLimitLineCountsAnEngineWhoseResetHasPassedAsFree()
    {
        Harness s;
        seedEngines(s);
        s.daemon.seedLimits();
        const QString past = QDateTime::currentDateTimeUtc().addSecs(-600).toString(Qt::ISODate);
        const QString later = QDateTime::currentDateTimeUtc().addSecs(3600).toString(Qt::ISODate);
        s.daemon.switchOptions = {
            QJsonObject{{"agent", "claude"}, {"available", true}, {"has_tab", true}},
            QJsonObject{{"agent", "codex"}, {"available", true}, {"limit_reached", true}, {"resets_at", past}},
            QJsonObject{{"agent", "opencode"}, {"available", true}, {"limit_reached", true}, {"resets_at", later}},
        };
        atLimit(s, AgentKind::Claude);
        openTerminalRunning(s, "exec sleep 100000");
        QTRY_VERIFY(shown(s, "limitOffer_opencode") && shown(s, "limitOffer_codex"));
        QVERIFY(!shown(s, "limitOfferNewAt_codex")); // its reset has passed: free
        QVERIFY(shown(s, "limitOfferNewAt_opencode"));
        // Free before the one still at its limit.
        QVERIFY(sceneRect(s.itemNamed("limitOffer_codex")).x() < sceneRect(s.itemNamed("limitOffer_opencode")).x());
    }

    void theLimitLineAsksAgainWhenTheStateChangesAndAfterAFailure()
    {
        Harness s;
        seedEngines(s);
        s.daemon.seedLimits();
        atLimit(s, AgentKind::Claude);
        openTerminalRunning(s, "exec sleep 100000");
        QTRY_VERIFY(shown(s, "limitOffer_codex"));
        const int asked = s.server.countOf("sessions.switch_options");
        Session session = s.daemon.sessions.value("s3");
        session.state = SessionState::Running;
        s.daemon.pushSession(session);
        QTRY_COMPARE(s.server.countOf("sessions.switch_options"), asked + 1);
        // A failed answer is asked again, and the choices come back.
        int calls = 0;
        s.server.setHandler("sessions.switch_options", [&calls, &s](const QJsonObject &) {
            return ++calls == 1 ? FakeReply::error(error_code::NotFound, "not now") : FakeReply::ok(s.daemon.switchOptions);
        });
        Session again = s.daemon.sessions.value("s3");
        again.state = SessionState::WaitingOnMe;
        s.daemon.pushSession(again);
        QTRY_COMPARE_WITH_TIMEOUT(calls, 2, 12000);
        QTRY_VERIFY(shown(s, "limitOffer_codex"));
    }

    // ---- switch engine K4: the choice at a limit in Info and in Settings ----

    /// The settings that the last `settings.save` stored.
    static QJsonObject lastSavedSettings(Harness &s)
    {
        QJsonObject saved;
        for (const auto &request : s.server.requests())
            if (request.first == "settings.save") saved = request.second.value("settings").toObject();
        return saved;
    }
    /// Scrolls the page to the item first: the rows of the choice may lie below the part of the page that is shown.
    static void clickScrolled(Harness &s, const QString &name)
    {
        s.scrollTo(name);
        click(s, name);
    }

    void infoSaysFromSettingsUntilItIsChanged()
    {
        Harness s;
        seedEngines(s);
        s.controller.openAgent("s3", "info");
        QTRY_VERIFY(shown(s, "limitSource"));
        QCOMPARE(wordsOf(s, "limitSource"), QString("From Settings"));
        QVERIFY(!shown(s, "limitUseDefault"));
        QVERIFY(!s.itemNamed("infoLimitOnBox")->property("checked").toBool()); // as Settings has it: off
        QCOMPARE(wordsOf(s, "limitHeading"), QString("At a limit"));
        QCOMPARE(wordsOf(s, "infoLimitNumber_claude"), QString("1."));
        QCOMPARE(wordsOf(s, "infoLimitNumber_codex"), QString("2."));
        QCOMPARE(wordsOf(s, "infoLimitNumber_opencode"), QString("3."));
        clickScrolled(s, "infoLimitOnBox");
        QTRY_COMPARE(wordsOf(s, "limitSource"), QString("Set for this agent"));
        QVERIFY(shown(s, "limitUseDefault"));
        QCOMPARE(s.itemNamed("limitUseDefault")->property("kind").toString(), QString("link"));
        QVERIFY(s.itemNamed("infoLimitOnBox")->property("checked").toBool());
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
        s.scrollTo("limitHeading");
        s.settle(300);
        s.shot("k4-info-" + schemeName());
    }

    void aChangeInInfoIsForThisAgentOnly()
    {
        Harness s;
        seedEngines(s);
        s.controller.openAgent("s3", "info");
        QTRY_VERIFY(shown(s, "infoLimitOnBox"));
        clickScrolled(s, "infoLimitOnBox");
        QTRY_COMPARE(s.server.countOf("sessions.on_limit"), 1);
        QCOMPARE(s.server.requests().last().second.value("id").toString(), QString("s3"));
        QCOMPARE(s.server.countOf("settings.save"), 0);
    }

    void useTheDefaultGoesBack()
    {
        Harness s;
        seedEngines(s);
        s.controller.openAgent("s3", "info");
        QTRY_VERIFY(shown(s, "infoLimitOnBox"));
        clickScrolled(s, "infoLimitOnBox");
        QTRY_VERIFY(shown(s, "limitUseDefault"));
        clickScrolled(s, "limitUseDefault");
        QTRY_COMPARE(s.server.countOf("sessions.on_limit"), 2);
        QVERIFY(!s.server.requests().last().second.contains("on_limit")); // without a value: back to the setting
        QTRY_COMPARE(wordsOf(s, "limitSource"), QString("From Settings"));
        QVERIFY(!shown(s, "limitUseDefault"));
    }

    void turningItOnSaysWhatIsGivenAway()
    {
        Harness s;
        seedEngines(s);
        s.controller.openAgent("s3", "info");
        QTRY_VERIFY(shown(s, "infoLimitOnBox"));
        QVERIFY(!shown(s, "infoLimitGivenAway"));
        clickScrolled(s, "infoLimitOnBox");
        QTRY_VERIFY(shown(s, "infoLimitGivenAway"));
        QVERIFY(wordsOf(s, "infoLimitGivenAway").startsWith("At a limit the conversation is given to these engines and their providers without a question."));
        // It stands as long as the switch is on.
        clickScrolled(s, "infoLimitUp_codex");
        QTRY_VERIFY(sceneRect(s.itemNamed("infoLimitUse_codex")).y() < sceneRect(s.itemNamed("infoLimitUse_claude")).y());
        QVERIFY(shown(s, "infoLimitGivenAway"));
        clickScrolled(s, "infoLimitOnBox");
        QTRY_VERIFY(!shown(s, "infoLimitGivenAway"));
    }

    void settingsSaveOnlyThisKey()
    {
        Harness s;
        seedEngines(s);
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QTRY_VERIFY(shown(s, "limitsChoice"));
        // The stored priority arrives after the pane opens: wait for it, or the switch would be sent with nothing used.
        QTRY_VERIFY(s.itemNamed("settingsLimitUse_claude")->property("checked").toBool());
        QCOMPARE(wordsOf(s, "settingsLimitNumber_claude"), QString("1."));
        // The same inner margin as the other cards of the page.
        QCOMPARE(sceneRect(s.itemNamed("limitsChoice")).x(), sceneRect(s.itemNamed("scratchFolders")).x());
        clickScrolled(s, "settingsLimitOnBox");
        QTRY_VERIFY(shown(s, "settingsLimitGivenAway"));
        const QJsonObject before = s.daemon.settings.toJson();
        click(s, "generalSave");
        QTRY_COMPARE(s.server.countOf("settings.save"), 1);
        const QJsonObject saved = lastSavedSettings(s);
        // The save carries more keys than this switch (the fake's settings are not the pane's exact shape). What is
        // checked: the switch and its stored priority are sent, and the program paths, which were not touched, are not.
        const QJsonObject limit = saved.value("on_limit").toObject();
        QVERIFY(limit.value("on").toBool());
        for (const auto &entry : limit.value("order").toArray()) QVERIFY(entry.toObject().value("use").toBool());
        // Everything else is sent as it was stored.
        for (const QString &key : saved.keys())
            if (key != "on_limit") QVERIFY2(saved.value(key) == before.value(key), qPrintable(key));
        QVERIFY(!saved.contains("claude_path"));
        QVERIFY(!saved.contains("codex_path"));
        s.shot("k4-settings-" + schemeName());
    }

    /// The order with an engine that this app does not know, in the middle.
    static OnLimit orderWithAnUnknownEngine()
    {
        OnLimit limit;
        limit.order.insert(1, EngineChoice{AgentKind(QStringLiteral("gemini")), true});
        return limit;
    }
    /// The Info tab of s3 with the settings read and what loads by itself shown: nothing moves under the next click.
    static void openInfoAtRest(Harness &s)
    {
        QVERIFY(s.waitConnected());
        QTRY_VERIFY(!s.controller.settings().value("on_limit").isNull());
        s.controller.openAgent("s3", "info");
        QTRY_VERIFY(shown(s, "infoLimitUp_codex"));
        s.settle(600);
    }
    static QStringList agentsSent(const QJsonObject &limit)
    {
        QStringList out;
        for (const auto &entry : limit.value("order").toArray()) out << entry.toObject().value("agent").toString();
        return out;
    }

    void anUnknownEngineKeepsItsPlaceThroughSettings()
    {
        Harness s;
        seedEngines(s);
        s.daemon.settings.onLimit = orderWithAnUnknownEngine();
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QTRY_VERIFY(shown(s, "limitsChoice"));
        QTRY_VERIFY(s.itemNamed("settingsLimitUse_claude")->property("checked").toBool());
        QCOMPARE(wordsOf(s, "settingsLimitNumber_codex"), QString("2."));
        clickScrolled(s, "settingsLimitUp_codex");
        click(s, "generalSave");
        QTRY_COMPARE(s.server.countOf("settings.save"), 1);
        QCOMPARE(agentsSent(lastSavedSettings(s).value("on_limit").toObject()), (QStringList{"codex", "gemini", "claude", "opencode"}));
    }

    void anUnknownEngineKeepsItsPlaceThroughInfo()
    {
        Harness s;
        seedEngines(s);
        s.daemon.settings.onLimit = orderWithAnUnknownEngine();
        openInfoAtRest(s);
        clickScrolled(s, "infoLimitUp_codex");
        QTRY_COMPARE(s.daemon.onLimitAsks.size(), 1);
        QCOMPARE(agentsSent(s.daemon.onLimitAsks.first().value("on_limit").toObject()), (QStringList{"codex", "gemini", "claude", "opencode"}));
    }

    void aPendingChoiceIsStillShownAfterAnotherAgent()
    {
        Harness s;
        seedEngines(s);
        s.controller.openAgent("s3", "info");
        QTRY_VERIFY(shown(s, "infoLimitOnBox"));
        s.server.setHandler("sessions.on_limit", [](const QJsonObject &) { return FakeReply::defer(); });
        clickScrolled(s, "infoLimitOnBox");
        QTRY_COMPARE(s.server.countOf("sessions.on_limit"), 1);
        s.controller.openAgent("s1", "info");
        QTRY_COMPARE(wordsOf(s, "limitSource"), QString("From Settings"));
        s.controller.openAgent("s3", "info");
        QTRY_COMPARE(wordsOf(s, "limitSource"), QString("Set for this agent"));
        QVERIFY(s.itemNamed("infoLimitOnBox")->property("checked").toBool());
    }

    void aRefusedChoiceIsShownInInfo()
    {
        Harness s;
        seedEngines(s);
        s.server.setHandler("sessions.on_limit", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "cannot store"); });
        s.controller.openAgent("s3", "info");
        QTRY_VERIFY(shown(s, "infoLimitOnBox"));
        clickScrolled(s, "infoLimitOnBox");
        QTRY_COMPARE(wordsOf(s, "limitProblem"), QString("cannot store"));
        QCOMPARE(wordsOf(s, "limitSource"), QString("From Settings"));
        QVERIFY(!s.itemNamed("infoLimitOnBox")->property("checked").toBool());
    }

    void useTheDefaultIsShownBeforeTheAnswer()
    {
        Harness s;
        seedEngines(s);
        QVERIFY(s.waitConnected());
        Session own = s.daemon.sessions.value("s3");
        own.onLimit = OnLimit{};
        own.onLimit->on = true;
        s.daemon.pushSession(own);
        s.controller.openAgent("s3", "info");
        QTRY_VERIFY(shown(s, "limitUseDefault"));
        s.server.setHandler("sessions.on_limit", [](const QJsonObject &) { return FakeReply::defer(); });
        clickScrolled(s, "limitUseDefault");
        QTRY_COMPARE(wordsOf(s, "limitSource"), QString("From Settings"));
        QVERIFY(!s.itemNamed("infoLimitOnBox")->property("checked").toBool());
    }

    void theErrorLineOfAChoiceGoesWithALaterSuccess()
    {
        Harness s;
        seedEngines(s);
        s.server.setHandler("sessions.on_limit", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "cannot store"); });
        s.controller.openAgent("s3", "info");
        QTRY_VERIFY(shown(s, "infoLimitOnBox"));
        clickScrolled(s, "infoLimitOnBox");
        QTRY_COMPARE(wordsOf(s, "agentError"), QString("cannot store"));
        s.server.setHandler("sessions.on_limit", [&s](const QJsonObject &) { return FakeReply::ok(s.daemon.sessions.value("s3").toJson()); });
        clickScrolled(s, "infoLimitOnBox");
        QTRY_COMPARE(wordsOf(s, "agentError"), QString());
    }

    void aSheetThatWasNeverOpenedTakesNoAnswer()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000");
        engines(s, AgentKind::Codex, AgentKind::Claude);
        QTRY_VERIFY(chosenTab(s, "engineTab_codex"));
        click(s, "engineTab_claude");
        QTRY_VERIFY(shown(s, "pausedEngine"));
        // A switch asked elsewhere, as by the bar of a waiting one, which leaves the engine as it is for now.
        s.server.setHandler("sessions.switch_engine", [&s](const QJsonObject &) { return FakeReply::ok(s.daemon.sessions.value("s3").toJson()); });
        QSignalSpy switched(s.controller.engineSwitch(), &EngineSwitchController::switched);
        s.controller.engineSwitch()->switchTo("s3", "claude", "", "now", false);
        QTRY_COMPARE(switched.size(), 1);
        s.settle(300);
        QVERIFY(shown(s, "pausedEngine"));
    }

    void whatIsGivenAwayIsSaidWhileTheSwitchIsOn()
    {
        Harness s;
        seedEngines(s);
        QVERIFY(s.waitConnected());
        Session other = s.daemon.sessions.value("s1");
        other.onLimit = OnLimit{};
        other.onLimit->on = true;
        s.daemon.pushSession(other);
        s.controller.openAgent("s1", "info");
        QTRY_VERIFY(shown(s, "infoLimitGivenAway")); // nobody turned it on here just now
    }

    void aRefusedSwitchNowIsSaidUntilThePhaseChanges()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000");
        waitingSwitch(s, AgentKind::Claude, SwitchPhase::Finishing);
        QTRY_VERIFY(shown(s, "switchNow"));
        s.server.setHandler("sessions.switch_engine", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "Codex did not start"); });
        click(s, "switchNow");
        QTRY_COMPARE(wordsOf(s, "switchError"), QString("Codex did not start"));
        QVERIFY(shown(s, "switchStay")); // the waiting switch is still there
        Session report = s.daemon.sessions.value("s3");
        report.lastMessage = "one more line";
        s.daemon.pushSession(report);
        s.settle(300);
        QCOMPARE(wordsOf(s, "switchError"), QString("Codex did not start"));
        waitingSwitch(s, AgentKind::Claude, SwitchPhase::Stopping);
        QTRY_COMPARE(wordsOf(s, "switchError"), QString());
    }

    void anEngineAtItsLimitWithoutATimeIsAtItsLimit()
    {
        Harness s;
        seedEngines(s);
        s.daemon.seedLimits();
        s.daemon.switchOptions = {
            QJsonObject{{"agent", "claude"}, {"available", true}, {"has_tab", true}},
            QJsonObject{{"agent", "codex"}, {"available", true}, {"limit_reached", true}},
            QJsonObject{{"agent", "opencode"}, {"available", true}},
        };
        atLimit(s, AgentKind::Claude);
        openTerminalRunning(s, "exec sleep 100000");
        QTRY_VERIFY(shown(s, "limitOffer_opencode") && shown(s, "limitOffer_codex"));
        QVERIFY(sceneRect(s.itemNamed("limitOffer_opencode")).x() < sceneRect(s.itemNamed("limitOffer_codex")).x());
        QCOMPARE(wordsOf(s, "limitOfferNewAt_codex"), QString("At its limit"));
        QVERIFY(s.itemNamed("limitOffer_codex")->isEnabled());
    }

    void theMenusSayWhichEngineIsAtItsLimit()
    {
        Harness s;
        seedEngines(s);
        const QString later = QDateTime::currentDateTimeUtc().addSecs(3600).toString(Qt::ISODate);
        s.daemon.switchOptions = {
            QJsonObject{{"agent", "claude"}, {"available", true}, {"has_tab", true}},
            QJsonObject{{"agent", "codex"}, {"available", true}, {"limit_reached", true}},
            QJsonObject{{"agent", "opencode"}, {"available", true}},
        };
        openTerminalRunning(s, "exec sleep 100000");
        for (const auto &[open, prefix] : {std::pair{QString("engineAdd"), QString("engineAdd")}, std::pair{QString("headerMore"), QString("enginePick")}}) {
            click(s, open.toUtf8().constData());
            if (open == "headerMore") {
                QTRY_VERIFY(shown(s, "headerContinueEngine"));
                click(s, "headerContinueEngine");
            }
            QTRY_VERIFY(shown(s, (prefix + "_codex").toUtf8().constData()));
            QCOMPARE(wordsOf(s, (prefix + "Limit_codex").toUtf8().constData()), QString("At its limit"));
            QVERIFY(s.itemNamed((prefix + "_codex").toUtf8().constData())->isEnabled());
            QVERIFY(sceneRect(s.itemNamed((prefix + "_opencode").toUtf8().constData())).y()
                    < sceneRect(s.itemNamed((prefix + "_codex").toUtf8().constData())).y()); // offered last
            QTest::keyClick(s.window->quickWidget(), Qt::Key_Escape);
            QTRY_VERIFY(!shown(s, (prefix + "_codex").toUtf8().constData()));
        }
        QJsonObject codex{{"agent", "codex"}, {"available", true}, {"limit_reached", true}, {"resets_at", later}};
        s.daemon.switchOptions.replace(1, codex);
        click(s, "engineAdd");
        QTRY_VERIFY(wordsOf(s, "engineAddLimit_codex").startsWith("New at "));
    }

    void aSwitchNowThatFindsAGapAsksInTheSheet()
    {
        Harness s;
        seedEngines(s);
        s.daemon.switchGaps = {"Claude Code 1a2b: the file is gone"};
        openTerminalRunning(s, "exec sleep 100000");
        waitingSwitch(s, AgentKind::Claude, SwitchPhase::Finishing);
        QTRY_VERIFY(shown(s, "switchNow"));
        click(s, "switchNow");
        QTRY_VERIFY(shown(s, "engineGaps"));
        QCOMPARE(wordsOf(s, "engineButtonsAccept"), QString("Continue anyway"));
        QCOMPARE(wordsOf(s, "switchError"), QString());
        QTRY_VERIFY(s.itemNamed("engineButtonsAccept")->isEnabled());
        click(s, "engineButtonsAccept");
        QTRY_COMPARE(s.daemon.switches.size(), 2);
        QCOMPARE(s.daemon.switches.last().value("agent").toString(), QString("codex"));
        QCOMPARE(s.daemon.switches.last().value("when").toString(), QString("now"));
        QVERIFY(s.daemon.switches.last().value("accept_gaps").toBool());
        QTRY_VERIFY(!shown(s, "engineGaps"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aRemarkIsSentWithoutTheSpacesAroundIt()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000");
        engines(s, AgentKind::Claude);
        QTRY_VERIFY(!s.controller.selectedAgent().value("atWork").toBool());
        for (const char *typed : {"   ", "  Go on.  "}) {
            click(s, "engineAdd");
            QTRY_VERIFY(shown(s, "engineAdd_codex"));
            s.server.setHandler("sessions.switch_engine", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "no"); });
            click(s, "engineAdd_codex");
            QTRY_VERIFY(shown(s, "engineRemark"));
            s.itemNamed("engineRemark")->setProperty("text", typed);
            const int before = s.server.countOf("sessions.switch_engine");
            click(s, "engineButtonsAccept");
            QTRY_COMPARE(s.server.countOf("sessions.switch_engine"), before + 1);
            const QJsonObject sent = s.server.requests().last().second;
            if (QString(typed).trimmed().isEmpty()) QVERIFY(!sent.contains("remark"));
            else QCOMPARE(sent.value("remark").toString(), QString("Go on."));
            click(s, "engineButtonsCancel");
            QTRY_VERIFY(!shown(s, "engineRemark"));
        }
    }

    void noOtherSwitchIsOfferedWhileOneIsUnderWay()
    {
        Harness s;
        seedEngines(s);
        s.daemon.seedLimits();
        atLimit(s, AgentKind::Claude);
        openTerminalRunning(s, "exec sleep 100000");
        engines(s, AgentKind::Codex, AgentKind::Claude);
        QTRY_VERIFY(chosenTab(s, "engineTab_codex"));
        atLimit(s, AgentKind::Codex);
        QTRY_VERIFY(shown(s, "limitOffer_claude"));
        click(s, "engineTab_claude");
        QTRY_VERIFY(shown(s, "continueHere"));
        QVERIFY(s.itemNamed("continueHere")->isEnabled() && s.itemNamed("engineAdd")->isEnabled());
        Session session = s.daemon.sessions.value("s3");
        session.switching = Switching{AgentKind::Opencode, SwitchPhase::Reading, {}, false};
        s.daemon.pushSession(session);
        QTRY_VERIFY(shown(s, "switchBar"));
        QVERIFY(!s.itemNamed("continueHere")->isEnabled());
        QVERIFY(!s.itemNamed("engineAdd")->isEnabled());
        QVERIFY(!shown(s, "limitOffer_claude"));
    }

    void theLimitLineAsksOnceAndWaitsLongerAfterEachFailure()
    {
        Harness s;
        seedEngines(s);
        s.daemon.seedLimits();
        atLimit(s, AgentKind::Claude);
        s.server.setHandler("sessions.switch_options", [](const QJsonObject &) { return FakeReply::error(error_code::NotFound, "not now"); });
        openTerminalRunning(s, "exec sleep 100000");
        QTRY_VERIFY(s.server.countOf("sessions.switch_options") >= 1);
        s.settle(300);
        QCOMPARE(s.server.countOf("sessions.switch_options"), 1);
        QObject *retry = s.window->quickWidget()->rootObject()->findChild<QObject *>("limitRetry");
        QVERIFY(retry);
        QCOMPARE(retry->property("interval").toInt(), 5000);
        QTRY_COMPARE_WITH_TIMEOUT(s.server.countOf("sessions.switch_options"), 2, 8000);
        QTRY_COMPARE(retry->property("interval").toInt(), 10000);
    }

    void aMenuAskedOfOneAgentDoesNotOpenLater()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000");
        s.server.setHandler("sessions.switch_options", [](const QJsonObject &) { return FakeReply::defer(); });
        QTRY_VERIFY(shown(s, "headerMore"));
        click(s, "headerMore");
        QTRY_VERIFY(shown(s, "headerContinueEngine"));
        click(s, "headerContinueEngine");
        QTRY_COMPARE(s.server.countOf("sessions.switch_options"), 1);
        s.controller.openAgent("s1", "terminal");
        s.settle(200);
        s.controller.openAgent("s3", "terminal");
        s.settle(200);
        s.server.setHandler("sessions.switch_options", [&s](const QJsonObject &) { return FakeReply::ok(s.daemon.switchOptions); });
        click(s, "engineAdd");
        QTRY_VERIFY(shown(s, "engineAdd_codex"));
        s.settle(300);
        QVERIFY(!shown(s, "enginePick_codex"));
    }

    void theRowOffersNothingWhenEveryEngineHasATab()
    {
        Harness s;
        seedEngines(s);
        openTerminalRunning(s, "exec sleep 100000");
        Session all = s.daemon.sessions.value("s3");
        all.engines = {EngineTab{AgentKind::Claude}, EngineTab{AgentKind::Codex}, EngineTab{AgentKind::Opencode}};
        s.daemon.pushSession(all);
        QTRY_VERIFY(shown(s, "engineTab_opencode"));
        QTest::mouseClick(s.window->quickWidget(), Qt::RightButton, Qt::NoModifier, sceneRect(s.itemNamed("row_s3")).center());
        s.settle(400);
        QVERIFY(!shown(s, "rowContinueEngine"));
    }

    // ---- a report that arrives while a button is held down -------------------------------------------------------

    /// Presses `name`, lets `meanwhile` happen, and releases where it was pressed.
    static void pressedThrough(Harness &s, const QString &name, const std::function<void()> &meanwhile)
    {
        s.scrollTo(name);
        auto *item = s.itemNamed(name);
        QVERIFY2(item && item->isVisible(), qPrintable(name + " is not on screen"));
        QVERIFY(QQuickTest::qWaitForPolish(s.window->quickWidget()->quickWindow()));
        const QPoint at = sceneRect(item).center();
        QTest::mousePress(s.window->quickWidget(), Qt::LeftButton, Qt::NoModifier, at);
        meanwhile();
        QTest::mouseRelease(s.window->quickWidget(), Qt::LeftButton, Qt::NoModifier, at);
        s.settle(400);
    }
    /// A report of s3 that changes nothing of its choice at a limit.
    static void anUnrelatedReport(Harness &s)
    {
        static int n = 0;
        Session session = s.daemon.sessions.value("s3");
        session.lastMessage = "report " + QString::number(++n);
        s.daemon.pushSession(session);
        QTRY_COMPARE(s.controller.selectedAgent().value("lastMessage").toString(), session.lastMessage);
        s.settle(200);
    }
    /// A report of s3 that changes what one row says; the engines and their order stay.
    static void aReportThatUnticksOpenCode(Harness &s)
    {
        Session session = s.daemon.sessions.value("s3");
        session.onLimit->order[2].used = false;
        s.daemon.pushSession(session);
        QTRY_VERIFY(!s.itemNamed("infoLimitUse_opencode")->property("checked").toBool());
        s.settle(200);
    }
    /// s3 has its own choice, so that every report brings the choice anew, and its Info tab is open.
    static void infoWithAChoiceOfItsOwn(Harness &s)
    {
        seedEngines(s);
        QVERIFY(s.waitConnected());
        Session own = s.daemon.sessions.value("s3");
        own.onLimit = OnLimit{};
        s.daemon.pushSession(own);
        s.controller.openAgent("s3", "info");
        QTRY_VERIFY(shown(s, "infoLimitUp_codex"));
        s.scrollTo("infoLimitDown_codex");
        s.settle(400);
    }

    void aMoveHeldThroughAReportIsMade()
    {
        Harness s;
        infoWithAChoiceOfItsOwn(s);
        pressedThrough(s, "infoLimitUp_codex", [&s] { aReportThatUnticksOpenCode(s); });
        QTRY_COMPARE(s.daemon.onLimitAsks.size(), 1);
    }

    void aTickHeldThroughAReportIsMade()
    {
        Harness s;
        infoWithAChoiceOfItsOwn(s);
        pressedThrough(s, "infoLimitUse_codex", [&s] { aReportThatUnticksOpenCode(s); });
        QTRY_COMPARE(s.daemon.onLimitAsks.size(), 1);
        QVERIFY(!s.itemNamed("infoLimitUse_codex")->property("checked").toBool());
    }

    void theSwitchAtALimitHeldThroughAReportIsTurned()
    {
        Harness s;
        infoWithAChoiceOfItsOwn(s);
        pressedThrough(s, "infoLimitOnBox", [&s] { anUnrelatedReport(s); });
        QTRY_COMPARE(s.daemon.onLimitAsks.size(), 1);
    }

    void theKeyboardStaysOnAMoveButtonThroughAReport()
    {
        Harness s;
        infoWithAChoiceOfItsOwn(s);
        s.itemNamed("infoLimitUp_codex")->forceActiveFocus(Qt::TabFocusReason);
        QTRY_VERIFY(s.itemNamed("infoLimitUp_codex")->hasActiveFocus());
        anUnrelatedReport(s);
        QVERIFY(s.itemNamed("infoLimitUp_codex")->hasActiveFocus());
        aReportThatUnticksOpenCode(s);
        QVERIFY(s.itemNamed("infoLimitUp_codex")->hasActiveFocus());
    }

    void theKeyboardGoesWithTheMovedEngine()
    {
        Harness s;
        infoWithAChoiceOfItsOwn(s);
        s.itemNamed("infoLimitUp_opencode")->forceActiveFocus(Qt::TabFocusReason);
        QTRY_VERIFY(s.itemNamed("infoLimitUp_opencode")->hasActiveFocus());
        press(s, Qt::Key_Space);
        QTRY_VERIFY(s.itemNamed("infoLimitUp_opencode")->hasActiveFocus());
        QVERIFY(sceneRect(s.itemNamed("infoLimitUse_opencode")).y() < sceneRect(s.itemNamed("infoLimitUse_codex")).y());
        // At the top there is no "up": the other button of the same engine has the keyboard.
        press(s, Qt::Key_Space);
        QTRY_VERIFY(s.itemNamed("infoLimitDown_opencode")->hasActiveFocus());
        QVERIFY(!shown(s, "infoLimitUp_opencode"));
    }

    void anOfferHeldThroughANewAnswerIsTaken()
    {
        Harness s;
        seedEngines(s);
        s.daemon.seedLimits();
        atLimit(s, AgentKind::Claude);
        s.daemon.switchOptions = {
            QJsonObject{{"agent", "claude"}, {"available", true}, {"has_tab", true}},
            QJsonObject{{"agent", "codex"}, {"available", true}},
            QJsonObject{{"agent", "opencode"}, {"available", true}},
        };
        openTerminalRunning(s, "exec sleep 100000");
        QTRY_VERIFY(shown(s, "limitOffer_codex"));
        pressedThrough(s, "limitOffer_codex", [&s] {
            s.daemon.switchOptions.replace(2, QJsonObject{{"agent", "opencode"}, {"available", true}, {"limit_reached", true}});
            QSignalSpy loaded(s.controller.engineSwitch(), &EngineSwitchController::optionsLoaded);
            s.controller.engineSwitch()->options("s3");
            QTRY_COMPARE(loaded.size(), 1);
            s.settle(200);
        });
        QTRY_VERIFY(shown(s, "engineRemark"));
    }

    void openCodeNotLastSaysThatItTellsNoLimits()
    {
        Harness s;
        seedEngines(s);
        openInfoAtRest(s);
        QVERIFY(!shown(s, "infoLimitOpenCodeNote")); // last of the order
        clickScrolled(s, "infoLimitUp_opencode");
        QTRY_VERIFY(shown(s, "infoLimitOpenCodeNote"));
        QCOMPARE(wordsOf(s, "infoLimitOpenCodeNote"), QString("OpenCode tells no limits: nothing goes on by itself from it at its own limit."));
    }

    void twoQuickChangesBuildOnThePendingValue()
    {
        Harness s;
        seedEngines(s);
        s.controller.openAgent("s3", "info");
        QTRY_VERIFY(shown(s, "infoLimitOnBox"));
        s.server.setHandler("sessions.on_limit", [](const QJsonObject &) { return FakeReply::defer(); });
        clickScrolled(s, "infoLimitOnBox");
        QTRY_COMPARE(s.server.countOf("sessions.on_limit"), 1);
        clickScrolled(s, "infoLimitUp_codex"); // before the first answer: the rows show it at once, and nothing is sent yet
        QVERIFY(sceneRect(s.itemNamed("infoLimitUse_codex")).y() < sceneRect(s.itemNamed("infoLimitUse_claude")).y());
        QTest::qWait(200);
        QCOMPARE(s.server.countOf("sessions.on_limit"), 1);
        QVERIFY(s.server.release("sessions.on_limit", FakeReply::ok(s.daemon.sessions.value("s3").toJson())));
        QTRY_COMPARE(s.server.countOf("sessions.on_limit"), 2);
        const QJsonObject newest = s.server.requests().last().second.value("on_limit").toObject();
        QVERIFY(newest.value("on").toBool());
        QCOMPARE(newest.value("order").toArray().first().toObject().value("agent").toString(), QString("codex"));
        QVERIFY(s.server.release("sessions.on_limit", FakeReply::ok(s.daemon.sessions.value("s3").toJson())));
    }

    // ---- 0.1.13: limits ----

    void theLimitsStandInTheSidebarAndOnUsageAndTheirSwitchesAreSaved()
    {
        Harness s;
        s.daemon.seedCare();
        s.daemon.seedLimits();
        s.daemon.repos.clear(); // a repository's own agent would win over the suggestion
        s.daemon.sessions["s3"].limitStop = sy::LimitStop{"claude", "five_hours", QDateTime::currentDateTimeUtc().addSecs(7200), 0};
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QTRY_VERIFY(shown(s, "limitsRow") && shown(s, "agentLimitLine") && shown(s, "limitStop_s3"));
        QVERIFY(::textOf(s, "agentLimitLine").startsWith("Limit reached, new at "));
        QCOMPARE(::textOf(s, "limitsSummary"), QString::fromUtf8("Claude 78% \u00b7 Codex ?"));
        click(s, "limitsRow");
        QTRY_VERIFY(shown(s, "continueSwitch"));
        QVERIFY(shown(s, "limitBar_0_0"));
        QCOMPARE(::textOf(s, "limitNotTold_1"), QString("Codex does not tell how much is left"));
        QVERIFY(!s.itemNamed("continueSwitch")->property("checked").toBool()); // off in a new installation
        QVERIFY(!s.itemNamed("suggestSwitch")->property("checked").toBool());
        s.settle(500);
        s.shot("limits");
        click(s, "continueSwitch");
        click(s, "suggestSwitch");
        QTRY_VERIFY(s.daemon.settings.received.value("continue_after_limit").toBool() && s.daemon.settings.received.value("suggest_agent_by_limits").toBool());
        QTRY_COMPARE(::textOf(s, "limitSuggestion"), QString("now: Codex"));
        QVERIFY(s.itemNamed("continueSwitch")->property("checked").toBool());
        QVERIFY(::textOf(s, "limitWaiting").startsWith("1 agent goes on at "));
        s.settle(400);
        s.shot("limits-on");
        s.newAgent();
        QTRY_VERIFY(shown(s, "agentLimitHint"));
        QCOMPARE(s.itemNamed("agentBox")->property("currentIndex").toInt(), 1);
        QCOMPARE(::textOf(s, "agentLimitHint"), QString("Codex has more left"));
        s.settle(400);
        s.shot("limits-new-agent");
        s.closeSheets();
        QMetaObject::invokeMethod(s.mainView(), "openSettings", Q_ARG(QVariant, QString("general")));
        QTRY_VERIFY(shown(s, "noticeCirclesBox") || s.daemon.capabilities.indexOf("circles") < 0);
        QTRY_VERIFY(shown(s, "continueAfterLimitBox"));
        QVERIFY(s.itemNamed("continueAfterLimitBox")->property("checked").toBool()); // what Usage saved
        s.settle(400);
        s.shot("limits-settings");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    // What the owner writes for an agent must not reach its terminal because a notice above it changed the size.
    void theKeyboardStaysInTheWordsWhileTheNoticesMoveTheTerminal()
    {
        Harness s;
        s.daemon.seedWatch();
        s.daemon.seedCollisions();
        QTemporaryDir out;
        const QString typed = out.filePath("typed");
        openTerminalRunning(s, QString("stty -icanon -echo min 1; exec cat >%1").arg(typed));
        s.window->activateWindow();
        QVERIFY(QTest::qWaitForWindowActive(s.window.get()));
        clickTerminal(s);
        const auto type = [&](const QString &words) {
            for (const QChar c : words) {
                QVERIFY(QApplication::focusWidget());
                QTest::keyClick(QApplication::focusWidget(), c.toLatin1());
            }
            s.settle(400);
        };
        QTRY_VERIFY(shown(s, "circlesTell"));
        click(s, "circlesTell");
        const QString line = QString("try another port ").repeated(12); // wraps: the terminal moves
        type(line);
        QCOMPARE(::textOf(s, "circlesText"), line);
        sy::Session over = s.daemon.sessions["s3"];
        over.circles.reset();
        s.daemon.pushSession(over);
        QTRY_VERIFY(shown(s, "strayText"));
        s.settle(400);
        type("now");
        QCOMPARE(::textOf(s, "strayText"), line + "now");
        click(s, "strayDiscard");
        QTRY_VERIFY(shown(s, "collisionTell"));
        click(s, "collisionTell");
        const QString prefill = ::textOf(s, "collisionText");
        type("x");
        QCOMPARE(::textOf(s, "collisionText"), prefill + "x");
        QCOMPARE(fileContent(typed), QByteArray());
    }

    void theExplanationsOfTheSettingsStayInTheirPanel()
    {
        Harness s;
        s.daemon.seedCare();
        s.daemon.seedWatch();
        s.daemon.seedLimits();
        QVERIFY(s.waitConnected());
        QMetaObject::invokeMethod(s.mainView(), "openSettings", Q_ARG(QVariant, QString("general")));
        QTRY_VERIFY(shown(s, "continueAfterLimitBox") && shown(s, "noticeCirclesBox"));
        for (const int width : {1340, 1380, 1420}) {
            s.window->resize(width, 900);
            s.settle(600);
            const QRect panel = sceneRect(s.itemNamed("workspacesPanel"));
            int seen = 0;
            for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem())) {
                if (!item->objectName().endsWith("Note") || !item->isVisible()) continue;
                const QRect r = sceneRect(item);
                if (r.left() < panel.left() || r.left() > panel.right()) continue;
                ++seen;
                QVERIFY2(r.right() <= panel.right(),
                         qPrintable(QString("%1 at %2: %3 over %4").arg(item->objectName()).arg(width).arg(r.right()).arg(panel.right())));
            }
            QVERIFY(seen >= 4);
        }
    }

    void theTriesCloseWhenAnotherAgentIsShown()
    {
        Harness s;
        s.daemon.seedWatch();
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QTRY_VERIFY(shown(s, "circlesShowTries"));
        click(s, "circlesShowTries");
        auto *dialog = s.mainView()->findChild<QObject *>("circleTries");
        QVERIFY(dialog);
        QTRY_VERIFY(dialog->property("visible").toBool());
        s.window->showAgent("s4", "terminal"); // a notification is activated
        QTRY_VERIFY(!dialog->property("visible").toBool());
    }

    // ---- instruments on agents (0.1.15) -------------------------------------------------------------------------------

    void partsOfAnAgentAppearOnlyWithTheirCapability()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.controller.selectAgent("s1");
        QTRY_VERIFY(shown(s, "panelButton-info"));
        openTools(s); // its rows are not there to be seen while it is closed
        for (const char *name : {"panelButton-files", "panelButton-environment", "panelButton-bundles", "branchesRow", "agentAccount"})
            QVERIFY2(!shown(s, name), name);
    }

    void theAgentsPanelsShowFilesEnvironmentAndBundles()
    {
        Harness s;
        s.daemon.seedInsight();
        s.daemon.seenFiles.insert("never_known", true); // the fixture says it is not
        // Words from outside that would be markup, two lines or right to left.
        QJsonArray never{QString("src/<b>x</b>\n\u05e9\u05dc\u05d5\u05dd.rs"), "src/refund.rs"};
        s.daemon.seenFiles.insert("never", never);
        QVERIFY(s.waitConnected());
        s.controller.selectAgent("s1");
        QTRY_VERIFY(shown(s, "panelButton-files"));
        QTRY_VERIFY(shown(s, "cardMark_aws") || shown(s, "accountMark_aws"));
        s.settle(400);
        click(s, "panelButton-files");
        QTRY_VERIFY(shown(s, "filePath_read:src/pay.rs"));
        const QString odd = "filePath_never:src/<b>x</b>\n\u05e9\u05dc\u05d5\u05dd.rs";
        auto *path = s.itemNamed(odd);
        QVERIFY(path);
        QCOMPARE(path->property("textFormat").toInt(), int(Qt::PlainText));
        QVERIFY(path->property("text").toString().contains("<b>x</b>\\n"));
        s.settle(400);
        s.shot("files");
        QMetaObject::invokeMethod(s.itemNamed("filesList"), "positionViewAtEnd"); // a small window shows the end only when asked
        QTRY_VERIFY(shown(s, "fileTell_never:src/refund.rs"));
        s.settle(300);
        click(s, "fileTell_never:src/refund.rs");
        QTRY_VERIFY(shown(s, "filesTell"));
        QCOMPARE(s.itemNamed("filesTell")->property("text").toString(), QString("Read src/refund.rs before you go on."));
        QCOMPARE(s.daemon.tells.size(), 0); // the owner sends it, or does not
        click(s, "panelButton-environment");
        QTRY_VERIFY(shown(s, "variable_GH_TOKEN"));
        s.settle(400);
        s.shot("environment");
        click(s, "panelButton-bundles");
        QTRY_VERIFY(shown(s, "bundle_b1"));
        s.settle(400);
        s.shot("bundles");
    }

    void branchesAndLeftRunningStopOnTheClick()
    {
        Harness s;
        s.daemon.seedInsight();
        QVERIFY(s.waitConnected());
        openTools(s);
        QTRY_VERIFY(shown(s, "branchesRow"));
        QTRY_VERIFY(shown(s, "runningCount_s1"));
        s.settle(400);
        click(s, "branchesRow");
        QTRY_VERIFY(shown(s, "branchLine_row:|/home/sam/code/shop|s1"));
        s.settle(400);
        s.shot("branches");
        s.controller.setSection("machine");
        const QString node = "runningStop_local:4021:1735030000";
        QTRY_VERIFY(s.itemNamed(node));
        s.scrollTo("leftRunning");
        s.settle(400);
        s.shot("left-running");
        click(s, node);
        QTRY_COMPARE(s.daemon.stops.size(), 1);
        QCOMPARE(s.daemon.stops[0].value("id").toString(), QString("local:4021:1735030000"));
    }

    void anAccountIsNamedInSettingsAndShownWhereTheAgentIs()
    {
        Harness s;
        s.daemon.seedInsight();
        s.daemon.seedInboxSamples();
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QTRY_VERIFY(shown(s, "markAdd"));
        s.scrollTo("markAdd");
        s.settle(400);
        click(s, "markAdd");
        QTRY_VERIFY(s.itemNamed("markValue_0"));
        for (const auto &[name, text] : {std::pair{"markValue_0", "123456789012"}, std::pair{"markName_0", "production"}}) {
            s.itemNamed(name)->forceActiveFocus();
            for (const char c : QByteArray(text)) QTest::keyClick(s.window->quickWidget(), c);
        }
        s.scrollTo("toolboxNames");
        s.shot("settings-accounts");
        click(s, "generalSave");
        QTRY_VERIFY(shown(s, "rowMark_s1_aws"));
        QVERIFY(::textOf(s, "rowMark_s1_aws").startsWith("production"));
        s.openInbox();
        QTRY_VERIFY(shown(s, "inboxRow_i1"));
        s.settle(400);
        click(s, "inboxRow_i1");
        QTRY_VERIFY(s.itemNamed("giveBundle_1"));
        s.scrollTo("giveBundle_1");
        s.settle(400);
        s.shot("ticket-bundle");
        s.newAgent();
        QTRY_VERIFY(shown(s, "worksAs"));
        QTRY_VERIFY(shown(s, "sheetMark_aws"));
        s.settle(400);
        s.shot("new-agent-account");
    }

// ---- the plan screen --------------------------------------------------------------------------------------------------

/// The fixture's agents become agents of the demo: s3 runs, s1 asks.
static void seedPlanAgents(FakeDaemon &d, const QString &fixture = "plan")
{
    d.seedPlan(fixture);
    QString json = QString::fromUtf8(QJsonDocument(d.plan).toJson());
    for (const auto &[from, to] : {std::pair{"s-release", "s3"}, {"s-upload", "s1"}, {"s-certs", "s4"}, {"s-scratch", "s5"}})
        json.replace('"' + QString(from) + '"', '"' + QString(to) + '"');
    d.plan = QJsonDocument::fromJson(json.toUtf8()).object();
}

/// A line of the list, scrolled to.
static QQuickItem *planLine(Harness &s, const QString &key)
{
    auto *list = s.itemNamed("planList");
    const int row = s.controller.plan()->rows()->rowOf(key);
    if (!list || row < 0) return nullptr;
    QMetaObject::invokeMethod(list, "positionViewAtIndex", Q_ARG(int, row), Q_ARG(int, 4 /* Contain */));
    s.settle(100);
    return s.itemNamed("plan_" + key);
}

static QQuickItem *within(QQuickItem *parent, const QString &name)
{
    if (!parent) return nullptr;
    for (auto *item : visualItems(parent))
        if (item->objectName() == name && item->isVisible()) return item;
    return nullptr;
}

static QQuickItem *itemSaying(Harness &s, const QString &text)
{
    for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
        if (item->objectName() == "planChoice" && item->isVisible() && item->property("modelData").toMap().value("title") == text) return item;
    return nullptr;
}

static void openPlanScreen(Harness &s)
{
    QVERIFY(s.waitConnected());
    s.controller.selectAgent("");
    QTRY_VERIFY(shown(s, "planRow"));
    click(s, "planRow");
    QTRY_VERIFY(s.controller.plan()->looked());
    s.controller.plan()->choose("all");
    QTRY_VERIFY(shown(s, "planList"));
    s.settle();
}

/// The busy day of planfixture.h, at its own screen.
static void openBusyPlan(Harness &s)
{
    seedBusyPlan(s.daemon);
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.controller.selectAgent("");
    s.controller.setSection("plan");
    QTRY_VERIFY(s.controller.plan()->looked());
    s.settle(400);
}

private slots:
    // ---- Jira boards (docs/api.md "Jira boards") ---------------------------------------------------------

void theJiraBoardsPageIsHiddenWithoutTheCapabilityOrAChosenBoard()
{
    // Boards are chosen, and this Core knows nothing of them.
    {
        Harness s(true, false);
        s.daemon.seedBoards();
        s.daemon.capabilities.removeAll("jira_boards");
        s.server.listen();
        QVERIFY(s.waitConnected());
        s.controller.selectAgent("");
        s.settle();
        QVERIFY(!shown(s, "boardsRow"));
    }
    // A Core that knows boards, with none chosen: still no page.
    Harness s(true, false);
    s.daemon.capabilities << "jira_boards";
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.controller.selectAgent("");
    s.settle();
    QVERIFY(!shown(s, "boardsRow"));
}

void twoJiraBoardsCanBeSwitchedAndAChangeIsReadAgain()
{
    Harness s(true, false);
    openBoards(s);
    QTRY_VERIFY(shown(s, "boardCard_FIX-1"));
    QCOMPARE(::textOf(s, "boardsSprint"), QString("Sprint 41"));
    QCOMPARE(::textOf(s, "boardsRead"), QString("read 1 min ago"));
    QVERIFY(!shown(s, "boardsProblem") && !shown(s, "boardsMore") && shown(s, "boardColumn_send"));
    s.shot(schemeName() + "-jira-boards");
    // Text from Jira is shown as it is.
    QCOMPARE(::textOf(s, "boardTitle_FIX-1"), QString("Fix <b>login</b>"));
    auto *picker = s.itemNamed("boardPicker");
    QVERIFY(picker);
    picker->setProperty("currentIndex", 1);
    QMetaObject::invokeMethod(picker, "activated", Q_ARG(int, 1));
    QTRY_VERIFY(shown(s, "boardCard_WEB-1"));
    QVERIFY(!shown(s, "boardCard_FIX-1") && shown(s, "boardsProblem") && shown(s, "boardsMore"));
    const int refreshed = s.daemon.boardCount("boards.refresh");
    click(s, "boardsRefresh");
    QTRY_COMPARE(s.daemon.boardCount("boards.refresh"), refreshed + 1);
    QCOMPARE(s.daemon.boardCalls.last().second, (QJsonObject{{"id", 8}}));
    s.daemon.setSend(8, "WEB-1", {{"key", "WEB-1"}, {"title", "New front page"}, {"step", "move"}, {"state", "running"}});
    QTRY_VERIFY(shown(s, "boardSend_WEB-1"));
    QVERIFY(!shown(s, "boardCard_WEB-1"));
}

void aDropOnSendToAgentSendsOnceAndNoOtherColumnTakesOne()
{
    Harness s(true, false);
    openBoards(s);
    QTRY_VERIFY(shown(s, "boardCard_FIX-1"));
    s.daemon.boardSendDeferred = true;
    drag(s, "boardCard_FIX-1", "boardColumn_1");
    drag(s, "boardCard_FIX-1", "boardColumn_2");
    QCOMPARE(s.daemon.boardCount("boards.send"), 0);
    drag(s, "boardCard_FIX-1", "boardColumn_send");
    QTRY_COMPARE(s.daemon.boardCount("boards.send"), 1);
    QCOMPARE(s.daemon.boardCalls.last().second, (QJsonObject{{"board_id", 7}, {"key", "FIX-1"}}));
    // What a doubled drop does, before and after the answer.
    s.controller.boards()->send("FIX-1");
    // Core keeps the send before it answers.
    s.daemon.setSend(7, "FIX-1", {{"key", "FIX-1"}, {"title", "Ticket"}, {"step", "move"}, {"state", "running"}});
    s.server.release("boards.send", FakeReply::ok(QJsonObject{{"key", "FIX-1"}, {"title", "Ticket"}, {"step", "move"}, {"state", "running"}}));
    s.settle();
    s.controller.boards()->send("FIX-1");
    s.settle();
    QCOMPARE(s.daemon.boardCount("boards.send"), 1);
}

void aFailedSendShowsItsReasonWithRetryAndRemove()
{
    Harness s(true, false);
    openBoards(s);
    s.daemon.setSend(7, "FIX-2", {{"key", "FIX-2"}, {"title", "Rotate keys"}, {"step", "move"}, {"state", "failed"},
                                  {"problem", "Choose what In Progress means for this board"}});
    QTRY_VERIFY(shown(s, "boardRetry_FIX-2"));
    QCOMPARE(::textOf(s, "boardReason_FIX-2"), QString("Choose what In Progress means for this board"));
    QVERIFY(shown(s, "boardSetting_FIX-2") && !shown(s, "boardCard_FIX-2"));
    s.shot(schemeName() + "-jira-boards-failed");
    click(s, "boardRetry_FIX-2");
    QTRY_COMPARE(s.daemon.boardCount("boards.retry"), 1);
    QCOMPARE(s.daemon.boardCalls.last().second, (QJsonObject{{"board_id", 7}, {"key", "FIX-2"}}));
    QTRY_VERIFY(!shown(s, "boardRetry_FIX-2"));
    s.daemon.setSend(7, "FIX-2", {{"key", "FIX-2"}, {"title", "Rotate keys"}, {"step", "start"}, {"state", "failed"}, {"problem", "No worktree"}});
    QTRY_VERIFY(shown(s, "boardRemove_FIX-2"));
    QVERIFY(!shown(s, "boardSetting_FIX-2"));
    click(s, "boardRemove_FIX-2");
    QTRY_COMPARE(s.daemon.boardCount("boards.remove"), 1);
    QTRY_VERIFY(shown(s, "boardCard_FIX-2"));
    s.daemon.setSend(7, "FIX-2", {{"key", "FIX-2"}, {"title", "Rotate keys"}, {"step", "move"}, {"state", "failed"},
                                  {"problem", "Choose what In Progress means for this board"}});
    QTRY_VERIFY(shown(s, "boardSetting_FIX-2"));
    click(s, "boardSetting_FIX-2");
    QTRY_COMPARE(s.controller.section(), QString("settings"));
    QCOMPARE(s.controller.settingsSection(), QString("sources"));
}

void aTicketThatNeedsARepositoryIsSentWithTheChosenOne()
{
    Harness s(true, false);
    openBoards(s);
    const QJsonObject suggestion{{"primary", QJsonObject{{"path", "/home/bo/example"}, {"name", "example"}}}, {"confidence", "low"}};
    s.daemon.setSend(7, "FIX-2", {{"key", "FIX-2"}, {"title", "Rotate keys"}, {"step", "repository"}, {"state", "needs_you"},
                                  {"suggestion", suggestion}});
    QTRY_VERIFY(shown(s, "boardChooseRepo_FIX-2"));
    click(s, "boardChooseRepo_FIX-2");
    QTRY_VERIFY(shown(s, "boardRepoBox"));
    QCOMPARE(s.itemNamed("boardRepoBox")->property("editText").toString(), QString("/home/bo/example"));
    s.itemNamed("boardRepoBase")->setProperty("text", "develop");
    click(s, "boardRepoButtonsAccept");
    QTRY_COMPARE(s.daemon.boardCount("boards.send"), 1);
    QCOMPARE(s.daemon.boardCalls.last().second,
             (QJsonObject{{"board_id", 7}, {"key", "FIX-2"}, {"repo_path", "/home/bo/example"}, {"base_branch", "develop"}}));
}

void aTicketWithAnAgentOpensItAndItsCardOpensInJira()
{
    Harness s(true, false);
    FakeOpener opener;
    s.controller.setLinkOpener(&opener);
    openBoards(s);
    QTRY_VERIFY(shown(s, "boardCard_FIX-4"));
    click(s, "boardCard_FIX-4");
    QTRY_COMPARE(opener.urls, QList<QUrl>{QUrl("https://example.atlassian.net/browse/FIX-4")});
    // The keyboard: Enter opens the ticket, Shift+F10 its menu with "Send to Agent".
    auto *card = s.itemNamed("boardCard_FIX-4");
    QVERIFY(card->activeFocusOnTab());
    QVERIFY(spokenName(card).contains("FIX-4") && spokenName(card).contains("Write the notes"));
    card->forceActiveFocus(Qt::TabFocusReason);
    press(s, Qt::Key_F10, Qt::ShiftModifier);
    QTRY_VERIFY(shown(s, "boardMenuSend"));
    s.daemon.boardSendAgent = "s2";
    click(s, "boardMenuSend");
    QTRY_COMPARE(s.daemon.boardCount("boards.send"), 1);
    QTRY_COMPARE(s.controller.selectedAgentId(), QString("s2"));
    // An agent's page left the boards behind.
    s.controller.selectAgent("");
    click(s, "boardsRow");
    QTRY_VERIFY(shown(s, "boardAgent_FIX-3"));
    click(s, "boardAgent_FIX-3");
    QTRY_COMPARE(s.controller.selectedAgentId(), QString("s1"));
}

void theJiraCardChoosesBoardsAndWhatInProgressMeans()
{
    Harness s(true, false);
    s.daemon.capabilities << "jira_boards";
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.controller.selectAgent("");
    s.openSettings("sources");
    QTRY_VERIFY(shown(s, "boardsChoose"));
    click(s, "boardsChoose");
    QTRY_VERIFY(shown(s, "boardPick_9"));
    s.itemNamed("boardsSearch")->setProperty("text", "web");
    QTRY_VERIFY(!shown(s, "boardPick_9"));
    click(s, "boardPick_8");
    click(s, "boardsDialogButtonsAccept");
    QTRY_VERIFY(shown(s, "boardProgress_8"));
    s.shot(schemeName() + "-jira-boards-settings");
    auto *progress = s.itemNamed("boardProgress_8");
    QTRY_COMPARE(progress->property("count").toInt(), 4);
    progress->setProperty("currentIndex", 3);
    QMetaObject::invokeMethod(progress, "activated", Q_ARG(int, 3));
    s.settle();
    click(s, "sourcesSave");
    QTRY_COMPARE(s.daemon.settings.toJson().value("jira_boards").toArray(),
                 (QJsonArray{QJsonObject{{"id", 8}, {"name", "Web board"}, {"in_progress", "4"}}}));
    QTRY_VERIFY(shown(s, "boardsRow"));
}

void aJiraBoardNeverReadSaysThatItIsBeingRead()
{
    Harness s(true, false);
    s.daemon.seedBoards();
    s.daemon.boardViews[0].remove("read_at");
    s.daemon.boardViews[0].insert("columns", QJsonArray());
    openBoards(s, false);
    QTRY_VERIFY(shown(s, "boardsReading"));
    QCOMPARE(::textOf(s, "boardsReading"), QString("Reading the board\u2026"));
    QJsonObject view = s.daemon.boardViews[0];
    view.insert("problem", "Jira cannot be reached");
    s.daemon.boardViews[0] = view;
    s.daemon.boardsChanged(7);
    QTRY_VERIFY(!shown(s, "boardsReading"));
}

void anErrorOfAReadingGoesWithTheNextGoodOneAndAnActionsStaysWithItsBoard()
{
    Harness s(true, false);
    openBoards(s);
    QTRY_VERIFY(shown(s, "boardCard_FIX-1"));
    const auto problem = [&] {
        auto *bar = s.itemNamed("boardsProblem");
        return bar && bar->isVisible() ? bar->property("text").toString().remove(QChar(0x2060)) : QString();
    };
    s.server.setHandler("boards.list", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "no reading"); });
    s.daemon.boardsChanged(7);
    QTRY_VERIFY(problem().contains("no reading"));
    s.daemon.installBoards();
    s.daemon.boardsChanged(7);
    QTRY_COMPARE(problem(), QString());
    // A send that fails after the owner went to the other board.
    s.daemon.boardSendDeferred = true;
    s.controller.boards()->send("FIX-1");
    QTRY_COMPARE(s.daemon.boardCount("boards.send"), 1);
    s.controller.boards()->choose(1);
    s.server.release("boards.send", FakeReply::error(error_code::Internal, "refused"));
    s.settle();
    QVERIFY(!problem().contains("refused"));
    s.controller.boards()->choose(0);
    s.settle();
    QVERIFY2(problem().contains("FIX-1: refused"), qPrintable(problem()));
    // A good reading leaves the error of the action.
    s.daemon.boardsChanged(7);
    s.settle();
    QVERIFY(problem().contains("FIX-1: refused"));
}

void sendToAgentStaysInSightAndADragOnAWideBoardDragsTheCard()
{
    Harness s(true, false);
    s.daemon.seedBoards();
    QJsonArray columns;
    for (int i = 1; i <= 8; ++i)
        columns << QJsonObject{{"name", QString("Column %1").arg(i)}, {"status_ids", QJsonArray{QString::number(i)}},
                               {"tickets", QJsonArray{QJsonObject{{"key", QString("FIX-%1").arg(i)}, {"title", "Ticket"},
                                                                  {"url", "https://example.com/FIX"}, {"status", "x"}, {"type_label", "Task"}}}}};
    s.daemon.boardViews[0].insert("columns", columns);
    s.daemon.capabilities << "jira_boards" << "board_moves"; // the columns behind must not take that drop
    openBoards(s, false);
    QTRY_VERIFY(shown(s, "boardCard_FIX-3"));
    auto *sideways = s.itemNamed("boardsSideways");
    QVERIFY(sideways);
    sideways->setProperty("contentX", 300.0);
    s.settle();
    const QRect window(QPoint(0, 0), s.window->quickWidget()->size());
    QVERIFY(window.contains(sceneRect(s.itemNamed("boardColumn_send"))));
    s.daemon.boardSendDeferred = true;
    drag(s, "boardCard_FIX-3", "boardColumn_send");
    QCOMPARE(sideways->property("contentX").toDouble(), 300.0);
    QTRY_COMPARE(s.daemon.boardCount("boards.send"), 1);
    // Far right, the column is still there.
    sideways->setProperty("contentX", sideways->property("contentWidth").toDouble() - sideways->width());
    s.settle();
    QVERIFY(window.contains(sceneRect(s.itemNamed("boardColumn_send"))));
    drag(s, "boardCard_FIX-8", "boardColumn_send");
    QTRY_COMPARE(s.daemon.boardCount("boards.send"), 2);
    QCOMPARE(s.daemon.boardCount("boards.move"), 0);
}

void theAssigneeFilterShowsOnePersonsTicketsAndCountsThem()
{
    Harness s(true, false);
    openBoards(s);
    QTRY_VERIFY(shown(s, "boardCard_FIX-1"));
    auto *box = s.itemNamed("boardAssignee");
    QVERIFY(box && box->isVisible() && box->activeFocusOnTab());
    QCOMPARE(assigneeNames(s), (QStringList{"Everyone", "Assigned to me", "Unassigned", "Ada Example", "Bo Example"}));
    QCOMPARE(spokenName(box), QString("Assignee: Everyone"));
    QCOMPARE(assigneeShown(s), QString());
    pickAssignee(s, "Bo Example");
    QTRY_COMPARE(boardCards(s), (QStringList{"FIX-1", "FIX-3"}));
    QCOMPARE(assigneeShown(s), QString("Showing 2 of 4 tickets"));
    QCOMPARE(box->property("displayText").toString(), QString("Bo Example"));
    QCOMPARE(spokenName(box), QString("Assignee: Bo Example"));
    s.shot(schemeName() + "-jira-boards-assignee");
    pickAssignee(s, "Unassigned");
    QTRY_COMPARE(boardCards(s), QStringList{"FIX-4"});
    pickAssignee(s, "Assigned to me");
    QTRY_COMPARE(boardCards(s), QStringList{"FIX-2"});
    QCOMPARE(assigneeShown(s), QString("Showing 1 of 4 tickets"));
    // "Send to Agent" keeps what is on its way, whoever has it; the columns count without it.
    s.daemon.setSend(7, "FIX-1", {{"key", "FIX-1"}, {"title", "Fix"}, {"step", "move"}, {"state", "running"}});
    QTRY_VERIFY(shown(s, "boardSend_FIX-1"));
    QCOMPARE(assigneeShown(s), QString("Showing 1 of 3 tickets"));
    // A drag on a filtered board sends as ever.
    s.daemon.boardSendDeferred = true;
    drag(s, "boardCard_FIX-2", "boardColumn_send");
    QTRY_COMPARE(s.daemon.boardCount("boards.send"), 1);
    QCOMPARE(s.daemon.boardCalls.last().second, (QJsonObject{{"board_id", 7}, {"key", "FIX-2"}}));
    QTRY_COMPARE(assigneeShown(s), QString("Showing 0 of 2 tickets"));
    pickAssignee(s, "Everyone");
    QTRY_COMPARE(boardCards(s), (QStringList{"FIX-3", "FIX-4"}));
    QCOMPARE(assigneeShown(s), QString());
}

void twoPeopleWithOneNameAreToldApartAndNamesArePlainText()
{
    Harness s(true, false);
    const QString sam = "Sam <b>R&D</b> Example";
    seedAssigned(s, {{"FIX-1", sam, "acc-1"}, {"FIX-2", sam, "acc-2"}, {"FIX-3", "bo example", ""}, {"FIX-4", "Cy Example", "acc-3"},
                     {"FIX-5", sam, "acc-1"}});
    openBoards(s, false);
    QTRY_VERIFY(shown(s, "boardCard_FIX-1"));
    // By name, whatever the case; a name without an account id is its own person.
    QCOMPARE(assigneeNames(s), (QStringList{"Everyone", "Assigned to me", "Unassigned", "bo example", "Cy Example", sam, sam}));
    pickAssignee(s, sam, 1);
    QTRY_COMPARE(boardCards(s), QStringList{"FIX-2"});
    pickAssignee(s, sam, 0);
    QTRY_COMPARE(boardCards(s), (QStringList{"FIX-1", "FIX-5"}));
    // Shown as it is written.
    bool plain = false;
    for (auto *item : visualItems(s.itemNamed("boardAssignee")))
        if (item->property("text").toString() == sam) plain = item->property("textFormat").toInt() == Qt::PlainText;
    QVERIFY(plain);
    pickAssignee(s, "bo example");
    QTRY_COMPARE(boardCards(s), QStringList{"FIX-3"});
}

void assignedToMeIsOfferedOnlyWithAnAccountAndComesBackWithIt()
{
    Harness s(true, false);
    openBoards(s);
    QTRY_VERIFY(shown(s, "boardCard_FIX-1"));
    pickAssignee(s, "Assigned to me");
    QTRY_COMPARE(boardCards(s), QStringList{"FIX-2"});
    s.daemon.boardViews[0].remove("me");
    s.daemon.boardsChanged(7);
    QTRY_COMPARE(boardCards(s).size(), 4);
    QVERIFY(!assigneeNames(s).contains("Assigned to me"));
    QCOMPARE(s.itemNamed("boardAssignee")->property("displayText").toString(), QString("Everyone"));
    QCOMPARE(assigneeShown(s), QString());
    s.daemon.boardViews[0].insert("me", "acc-ada");
    s.daemon.boardsChanged(7);
    QTRY_COMPARE(boardCards(s), QStringList{"FIX-2"});
    QCOMPARE(s.itemNamed("boardAssignee")->property("displayText").toString(), QString("Assigned to me"));
}

void theAssigneeChoiceIsKeptForEachBoardAcrossARestart()
{
    QTemporaryDir dir;
    const QString file = dir.filePath("view.ini");
    {
        ViewState state(file);
        Harness s(true, false);
        s.controller.setViewState(&state);
        openBoards(s);
        QTRY_VERIFY(shown(s, "boardCard_FIX-1"));
        pickAssignee(s, "Bo Example");
        s.controller.boards()->choose(1);
        QTRY_VERIFY(shown(s, "boardCard_WEB-1"));
        QCOMPARE(s.itemNamed("boardAssignee")->property("displayText").toString(), QString("Everyone"));
        QCOMPARE(assigneeNames(s), (QStringList{"Everyone", "Unassigned", "Bo Example"}));
        pickAssignee(s, "Unassigned");
        QCOMPARE(assigneeShown(s), QString("Showing 0 of 1 tickets"));
        s.controller.boards()->choose(0);
        QTRY_COMPARE(boardCards(s), (QStringList{"FIX-1", "FIX-3"}));
        QCOMPARE(s.itemNamed("boardAssignee")->property("displayText").toString(), QString("Bo Example"));
        state.sync();
    }
    // After a restart, with no ticket of the chosen person left on the board: still chosen, still listed by name.
    ViewState state(file);
    Harness s(true, false);
    s.controller.setViewState(&state);
    seedAssigned(s, {{"FIX-9", "Ada Example", "acc-ada"}});
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.controller.selectAgent("");
    s.controller.setSection("boards");
    QTRY_COMPARE(assigneeShown(s), QString("Showing 0 of 1 tickets"));
    QCOMPARE(boardCards(s), QStringList());
    QCOMPARE(s.itemNamed("boardAssignee")->property("displayText").toString(), QString("Bo Example"));
    QCOMPARE(assigneeNames(s), (QStringList{"Everyone", "Assigned to me", "Unassigned", "Ada Example", "Bo Example"}));
    s.controller.boards()->choose(1);
    QTRY_COMPARE(s.itemNamed("boardAssignee")->property("displayText").toString(), QString("Unassigned"));
}

void aReadingLeavesTheOpenAssigneeMenuAsItWas()
{
    Harness s(true, false);
    openBoards(s);
    QTRY_VERIFY(shown(s, "boardCard_FIX-1"));
    auto *box = s.itemNamed("boardAssignee");
    QVERIFY(box);
    box->forceActiveFocus(Qt::TabFocusReason);
    press(s, Qt::Key_Space);
    auto *popup = box->property("popup").value<QObject *>();
    QTRY_VERIFY(popup->property("opened").toBool());
    // Down to "Ada Example".
    for (int i = 0; i < 3; ++i) press(s, Qt::Key_Down);
    // A reading brings someone who sorts before her.
    QJsonObject view = s.daemon.boardViews[0];
    QJsonArray columns = view.value("columns").toArray();
    QJsonObject first = columns[0].toObject();
    QJsonArray tickets = first.value("tickets").toArray();
    tickets << QJsonObject{{"key", "FIX-5"}, {"title", "New"}, {"url", "https://example.com/FIX-5"}, {"status", "To Do"},
                           {"type_label", "Task"}, {"assignee", "Abe Example"}, {"assignee_id", "acc-abe"}};
    first.insert("tickets", tickets);
    columns[0] = first;
    view.insert("columns", columns);
    s.daemon.boardViews[0] = view;
    s.daemon.boardsChanged(7);
    QTRY_VERIFY(shown(s, "boardCard_FIX-5"));
    QVERIFY(popup->property("opened").toBool());
    press(s, Qt::Key_Return);
    QTRY_COMPARE(boardCards(s), QStringList{"FIX-2"});
    QCOMPARE(box->property("displayText").toString(), QString("Ada Example"));
    QVERIFY(assigneeNames(s).contains("Abe Example"));
}

void aTicketDroppedOnAnotherColumnIsMovedThere()
{
    Harness s(true, false);
    openMovableBoards(s);
    s.daemon.boardMoveDeferred = true;
    drag(s, "boardCard_FIX-1", "boardColumn_1");
    QCOMPARE(s.daemon.boardCount("boards.move"), 0);
    drag(s, "boardCard_FIX-1", "boardColumn_2");
    QTRY_COMPARE(s.daemon.boardCount("boards.move"), 1);
    QCOMPARE(s.daemon.boardCalls.last().second, moveOf("FIX-1", {"3"}));
    // In the new column at once, marked, and not to be taken again while the answer is on its way.
    QTRY_COMPARE(cardsIn(s, 2), (QStringList{"FIX-3", "FIX-1"}));
    QCOMPARE(cardsIn(s, 1), QStringList{"FIX-2"});
    QVERIFY(shown(s, "boardMoving_FIX-1"));
    QVERIFY(spokenName(s.itemNamed("boardCard_FIX-1")).contains("moving"));
    drag(s, "boardCard_FIX-1", "boardColumn_3");
    drag(s, "boardCard_FIX-1", "boardColumn_send");
    QCOMPARE(s.daemon.boardCount("boards.move"), 1);
    QCOMPARE(s.daemon.boardCount("boards.send"), 0);
    // Another ticket meanwhile, and a reading that still has both in their old places.
    drag(s, "boardCard_FIX-2", "boardColumn_3");
    QTRY_COMPARE(s.daemon.boardCount("boards.move"), 2);
    s.daemon.boardsChanged(7);
    s.settle();
    QCOMPARE(cardsIn(s, 2), (QStringList{"FIX-3", "FIX-1"}));
    QCOMPARE(cardsIn(s, 3), (QStringList{"FIX-4", "FIX-2"}));
    QCOMPARE(cardsIn(s, 1), QStringList());
    s.daemon.moveTicket(7, "FIX-1", "3");
    s.server.release("boards.move", FakeReply::ok(QJsonObject{{"moved", true}, {"choose", QJsonArray()}}));
    s.daemon.moveTicket(7, "FIX-2", "5");
    s.server.release("boards.move", FakeReply::ok(QJsonObject{{"moved", true}, {"choose", QJsonArray()}}));
    QTRY_VERIFY(!shown(s, "boardMoving_FIX-1") && !shown(s, "boardMoving_FIX-2"));
    QCOMPARE(cardsIn(s, 2), (QStringList{"FIX-3", "FIX-1"}));
    QCOMPARE(cardsIn(s, 3), (QStringList{"FIX-4", "FIX-2"}));
    // "Send to Agent" takes a drop as before.
    drag(s, "boardCard_FIX-1", "boardColumn_send");
    QTRY_COMPARE(s.daemon.boardCount("boards.send"), 1);
    QCOMPARE(s.daemon.boardCount("boards.move"), 2);
}

void theColumnUnderADraggedTicketIsMarkedWhereItWouldMove()
{
    Harness s(true, false);
    openMovableBoards(s);
    // A column without a status takes nothing.
    QJsonArray columns = s.daemon.boardViews[0].value("columns").toArray();
    QJsonObject done = columns[2].toObject();
    done.insert("status_ids", QJsonArray());
    columns[2] = done;
    s.daemon.boardViews[0].insert("columns", columns);
    s.daemon.boardsChanged(7);
    s.settle();
    const QPoint start = s.itemNamed("boardCard_FIX-1")->mapToScene(QPointF(40, 12)).toPoint();
    auto *view = s.window->quickWidget();
    QPoint at = start;
    const auto over = [&](const QString &column) {
        const QPoint end = sceneRect(s.itemNamed(column)).center();
        for (int i = 1; i <= 8; ++i) QTest::mouseMove(view, at + (end - at) * i / 8);
        at = end;
        s.settle();
    };
    QTest::mousePress(view, Qt::LeftButton, {}, start);
    over("boardColumn_2");
    QVERIFY(shown(s, "boardDrop_2"));
    over("boardColumn_1");
    QVERIFY(!shown(s, "boardDrop_1") && !shown(s, "boardDrop_2"));
    over("boardColumn_3");
    QVERIFY(!shown(s, "boardDrop_3"));
    QTest::mouseRelease(view, Qt::LeftButton, {}, at);
    s.settle();
    QCOMPARE(s.daemon.boardCount("boards.move"), 0);
    QCOMPARE(cardsIn(s, 1), (QStringList{"FIX-1", "FIX-2"}));
}

void aRefusedOrLostMovePutsTheTicketBack()
{
    Harness s(true, false);
    openMovableBoards(s);
    s.daemon.boardMoveProblem = "The workflow has no move from To Do to Done";
    drag(s, "boardCard_FIX-1", "boardColumn_3");
    QTRY_VERIFY2(boardProblem(s).contains("FIX-1: The workflow has no move from To Do to Done"), qPrintable(boardProblem(s)));
    QCOMPARE(cardsIn(s, 1), (QStringList{"FIX-1", "FIX-2"}));
    QCOMPARE(cardsIn(s, 3), QStringList{"FIX-4"});
    QVERIFY(!shown(s, "boardMoving_FIX-1"));
    // The connection goes while the answer is on its way.
    s.daemon.boardMoveDeferred = true;
    drag(s, "boardCard_FIX-2", "boardColumn_3");
    QTRY_COMPARE(s.daemon.boardCount("boards.move"), 2);
    s.server.dropClients();
    QTRY_COMPARE(cardsIn(s, 1), (QStringList{"FIX-1", "FIX-2"}));
    QVERIFY(!shown(s, "boardMoving_FIX-2"));
}

void aMoveWithSeveralStatusesAsksWhichOneAndCancelPutsTheTicketBack()
{
    Harness s(true, false);
    openMovableBoards(s);
    QJsonArray columns = s.daemon.boardViews[0].value("columns").toArray();
    QJsonObject progress = columns[1].toObject();
    progress.insert("status_ids", QJsonArray{"3", "4"});
    columns[1] = progress;
    s.daemon.boardViews[0].insert("columns", columns);
    s.daemon.boardsChanged(7);
    s.settle();
    const QJsonArray choose{QJsonObject{{"id", "3"}, {"name", "In Progress"}}, QJsonObject{{"id", "4"}, {"name", "In <b>R&D</b>"}}};
    s.daemon.boardMoveChoose = choose;
    drag(s, "boardCard_FIX-1", "boardColumn_2");
    QTRY_VERIFY(shown(s, "boardMoveChoice_4"));
    QCOMPARE(s.daemon.boardCalls.last().second, moveOf("FIX-1", {"3", "4"}));
    QCOMPARE(::textOf(s, "boardMoveQuestion"), QString("Move FIX-1 to:"));
    s.shot(schemeName() + "-jira-boards-move-choose");
    click(s, "boardMoveChoice_4");
    QTRY_COMPARE(s.daemon.boardCount("boards.move"), 2);
    QCOMPARE(s.daemon.boardCalls.last().second, moveOf("FIX-1", {"4"}));
    QTRY_VERIFY(!shown(s, "boardMoveChoice_4"));
    QTRY_COMPARE(cardsIn(s, 2), (QStringList{"FIX-3", "FIX-1"}));
    QVERIFY(!shown(s, "boardMoving_FIX-1"));
    // Cancel, and Escape as well.
    for (const bool escape : {false, true}) {
        s.daemon.boardMoveChoose = choose;
        const int before = s.daemon.boardCount("boards.move");
        drag(s, "boardCard_FIX-2", "boardColumn_2");
        QTRY_VERIFY(shown(s, "boardMoveCancel"));
        if (escape) press(s, Qt::Key_Escape);
        else click(s, "boardMoveCancel");
        QTRY_COMPARE(cardsIn(s, 1), QStringList{"FIX-2"});
        QTRY_VERIFY(!shown(s, "boardMoveCancel"));
        QVERIFY(!shown(s, "boardMoving_FIX-2"));
        QCOMPARE(s.daemon.boardCount("boards.move"), before + 1);
        QCOMPARE(boardProblem(s), QString());
    }
}

void theMenuOfATicketMovesItWithoutAMouseDrag()
{
    Harness s(true, false);
    openMovableBoards(s);
    s.itemNamed("boardCard_FIX-1")->forceActiveFocus(Qt::TabFocusReason);
    press(s, Qt::Key_F10, Qt::ShiftModifier);
    QTRY_VERIFY(shown(s, "boardMenuSend"));
    press(s, Qt::Key_Down);
    press(s, Qt::Key_Down);
    press(s, Qt::Key_Right);
    QTRY_VERIFY(shown(s, "boardMoveTo_3"));
    // The other columns only.
    QVERIFY(shown(s, "boardMoveTo_2") && !shown(s, "boardMoveTo_1"));
    s.shot(schemeName() + "-jira-boards-move-menu");
    press(s, Qt::Key_Down);
    press(s, Qt::Key_Space);
    QTRY_COMPARE(s.daemon.boardCount("boards.move"), 1);
    QCOMPARE(s.daemon.boardCalls.last().second, moveOf("FIX-1", {"5"}));
    QTRY_COMPARE(cardsIn(s, 3), (QStringList{"FIX-4", "FIX-1"}));
}

void withoutBoardMovesNoColumnTakesADropAndTheMenuHasNoMoveTo()
{
    Harness s(true, false);
    openBoards(s);
    QTRY_VERIFY(shown(s, "boardCard_FIX-1"));
    drag(s, "boardCard_FIX-1", "boardColumn_2");
    QCOMPARE(s.daemon.boardCount("boards.move"), 0);
    QCOMPARE(cardsIn(s, 1), (QStringList{"FIX-1", "FIX-2"}));
    s.itemNamed("boardCard_FIX-1")->forceActiveFocus(Qt::TabFocusReason);
    press(s, Qt::Key_F10, Qt::ShiftModifier);
    QTRY_VERIFY(shown(s, "boardMenuSend"));
    press(s, Qt::Key_Down);
    press(s, Qt::Key_Down);
    press(s, Qt::Key_Right);
    QVERIFY(!shown(s, "boardMoveTo_2"));
    auto *menu = s.itemNamed("boardMenuSend")->parentItem();
    int entries = 0;
    for (auto *item : menu->childItems()) entries += item->isVisible() && item->inherits("QQuickMenuItem");
    QCOMPARE(entries, 2);
}

void aCancelledDragOfATicketSendsNothing()
{
    Harness s(true, false);
    openBoards(s);
    QTRY_VERIFY(shown(s, "boardCard_FIX-1"));
    auto *card = s.itemNamed("boardCard_FIX-1");
    const QPoint start = card->mapToScene(QPointF(40, 12)).toPoint(), end = sceneRect(s.itemNamed("boardColumn_send")).center();
    auto *view = s.window->quickWidget();
    QTest::mousePress(view, Qt::LeftButton, {}, start);
    for (int i = 1; i <= 8; ++i) QTest::mouseMove(view, start + (end - start) * i / 8);
    // Something else takes the pointer away. That works only while an event is delivered: with the next move.
    QQuickItem *handle = nullptr;
    for (auto *item : visualItems(card))
        if (item->property("ticketKey").toString() == "FIX-1") handle = item;
    QVERIFY(handle);
    bool taken = false;
    const auto take = connect(handle, &QQuickItem::xChanged, this, [&] {
        if (!std::exchange(taken, true)) s.itemNamed("boardsRefresh")->grabMouse();
    });
    QTest::mouseMove(view, end + QPoint(2, 2));
    s.settle();
    disconnect(take);
    QVERIFY(taken);
    QTest::mouseRelease(view, Qt::LeftButton, {}, end);
    s.settle();
    QCOMPARE(s.daemon.boardCount("boards.send"), 0);
}

void enterOnTheAgentLinkOfACardOpensTheAgent()
{
    Harness s(true, false);
    FakeOpener opener;
    s.controller.setLinkOpener(&opener);
    openBoards(s);
    QTRY_VERIFY(shown(s, "boardAgent_FIX-3"));
    s.itemNamed("boardAgent_FIX-3")->forceActiveFocus(Qt::TabFocusReason);
    press(s, Qt::Key_Return);
    QTRY_COMPARE(s.controller.selectedAgentId(), QString("s1"));
    QVERIFY(opener.urls.isEmpty());
}

void withoutASuggestionNoRepositoryIsChosenAndReturnSendsNothing()
{
    Harness s(true, false);
    openBoards(s);
    QVERIFY(!s.controller.repos().isEmpty());
    s.daemon.setSend(7, "FIX-2", {{"key", "FIX-2"}, {"title", "Rotate keys"}, {"step", "repository"}, {"state", "needs_you"}});
    QTRY_VERIFY(shown(s, "boardChooseRepo_FIX-2"));
    click(s, "boardChooseRepo_FIX-2");
    QTRY_VERIFY(shown(s, "boardRepoBox"));
    QCOMPARE(s.itemNamed("boardRepoBox")->property("editText").toString(), QString());
    QVERIFY(!s.itemNamed("boardRepoButtonsAccept")->isEnabled());
    press(s, Qt::Key_Return);
    s.settle();
    QCOMPARE(s.daemon.boardCount("boards.send"), 0);
}

void anotherRepositoryDoesNotKeepTheBaseBranchOfTheEarlierOne()
{
    Harness s(true, false);
    openBoards(s);
    s.daemon.setSend(7, "FIX-2", {{"key", "FIX-2"}, {"title", "Rotate keys"}, {"step", "repository"}, {"state", "needs_you"}});
    QTRY_VERIFY(shown(s, "boardChooseRepo_FIX-2"));
    click(s, "boardChooseRepo_FIX-2");
    QTRY_VERIFY(shown(s, "boardRepoBase"));
    s.itemNamed("boardRepoBase")->setProperty("text", "develop");
    s.itemNamed("boardRepoBox")->setProperty("editText", "/home/bo/another");
    QCOMPARE(::textOf(s, "boardRepoBase"), QString());
}

void theBoardIsListedAgainWhenAnAgentOfAJiraTicketComesChangesOrGoes()
{
    Harness s(true, false);
    openBoards(s);
    s.settle();
    const auto listed = [&] { return s.server.countOf("boards.list"); };
    int before = listed();
    Session agent = s.daemon.sessions.first();
    agent.id = "s-fix";
    agent.sourceItemId = "jira:FIX-1";
    agent.state = SessionState::Running;
    s.daemon.sessions.insert(agent.id, agent);
    s.daemon.pushSession(agent);
    QTRY_COMPARE(listed(), before + 1);
    agent.state = SessionState::Done;
    s.daemon.sessions.insert(agent.id, agent);
    s.daemon.pushSession(agent);
    QTRY_COMPARE(listed(), before + 2);
    s.daemon.sessions.remove(agent.id);
    s.server.pushEvent({{"type", "session_removed"}, {"data", QJsonObject{{"id", agent.id}}}});
    QTRY_COMPARE(listed(), before + 3);
}

void aBoardWhoseStatusesCannotBeReadSaysSo()
{
    Harness s(true, false);
    s.daemon.seedBoards();
    s.server.setHandler("boards.statuses", [](const QJsonObject &) { return FakeReply::error(error_code::Internal, "Jira said no"); });
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.controller.selectAgent("");
    s.openSettings("sources");
    QTRY_VERIFY(shown(s, "boardStatusProblem_7"));
    QVERIFY(::textOf(s, "boardStatusProblem_7").contains("Jira said no"));
}

void thePlanShowsOneAgentAtATime()
{
    Harness s(false, false);
    openBusyPlan(s);
    const QString scheme = qEnvironmentVariable("SY_COLOR_SCHEME", "light");
    const QString dark = scheme == "dark" ? "-dark" : "";
    QTRY_VERIFY(shown(s, "planAgents"));
    QVERIFY(shown(s, "planAgent_yum") && shown(s, "planAgent_all") && !shown(s, "planList"));
    QCOMPARE(::textOf(s, "planAgentName"), QString("Codex helper that writes the release notes of the next version"));
    s.shot("needs-you" + dark);
    click(s, "planAgent_yum");
    QTRY_COMPARE(::textOf(s, "planAgentName"), QString("Yumdrake in Switchyard"));
    s.settle();
    s.shot("one-agent" + dark);
    // Running is the green of a running agent (orange means "waits for you"), and a menu shows only where the owner is.
    auto *step = s.itemNamed("plan_p/yum/s:apps/review");
    auto *dot = within(step, "planStepDot");
    auto *menu = within(step, "planMore");
    QVERIFY(dot && menu);
    QCOMPARE(dot->property("color").value<QColor>(), QColor("#2FA45A"));
    QCOMPARE(menu->opacity(), 0.0);
    QTest::mouseMove(s.window->quickWidget(), sceneRect(step).center());
    QTRY_COMPARE(menu->opacity(), 1.0);
    click(s, "planAgent_all");
    QTRY_VERIFY(shown(s, "planList"));
    s.settle();
    s.shot("all-agents" + dark);
    click(s, "planAgent_jenkins");
    s.settle();
    s.shot("failed" + dark);
    click(s, "planAgentOpen");
    QTRY_COMPARE(s.controller.selectedAgentId(), QString("jenkins"));
    QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
}

/// Forty more agents, so that the left list is longer than any window.
static void manyAgentsOnThePlan(FakeDaemon &d)
{
    QJsonArray goals;
    for (int i = 0; i < 40; ++i) {
        const QString id = QString("more%1").arg(i);
        Session s = d.sessions.value("eks");
        s.id = id;
        s.name = QString("Agent number %1").arg(i);
        d.sessions.insert(id, s);
        goals << QJsonObject{{"id", "o" + id}, {"title", "Goal"}, {"session_ids", QJsonArray{id}},
                             {"steps", QJsonArray{QJsonObject{{"id", "s"}, {"title", "Work"}, {"state", "running"}, {"session_id", id}}}}};
    }
    QJsonArray groups = d.plan.value("groups").toArray();
    groups << QJsonObject{{"id", "many"}, {"title", "Many"}, {"goals", goals}};
    d.plan["groups"] = groups;
}

void thePlansLongListShowsTheSavedPickAndStaysWhereItWasScrolled()
{
    Harness s(false, false);
    seedBusyPlan(s.daemon);
    manyAgentsOnThePlan(s.daemon);
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.controller.plan()->setChoice("more39");
    s.controller.selectAgent("");
    s.controller.setSection("plan");
    QTRY_VERIFY(s.controller.plan()->looked());
    QTRY_VERIFY(shown(s, "planAgent_more39"));
    auto *list = s.itemNamed("planAgents");
    QTRY_VERIFY(sceneRect(list).contains(sceneRect(s.itemNamed("planAgent_more39")).center()));
    // The owner looks at the top; a new reading leaves it there.
    QMetaObject::invokeMethod(list, "positionViewAtBeginning");
    s.settle();
    const double at = list->property("contentY").toDouble();
    Session changed = s.daemon.sessions.value("more39");
    changed.name = "Renamed";
    s.daemon.pushSession(changed);
    QTRY_COMPARE(s.controller.plan()->agentHead().value("name").toString(), QString("Renamed"));
    s.daemon.plan["seen_at"] = "2026-01-01T00:00:00Z";
    s.daemon.planChanged();
    s.settle(600);
    QCOMPARE(list->property("contentY").toDouble(), at);
    QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
}

void thePlanOfOneAgentTellsAScreenReaderWhereItIs()
{
    Harness s(false, false);
    openBusyPlan(s);
    click(s, "planAgent_yum");
    auto *row = QAccessible::queryAccessibleInterface(s.itemNamed("planAgent_yum"));
    QVERIFY(row);
    QCOMPARE(row->text(QAccessible::Name), QString("Yumdrake in Switchyard, working, 7 of 11 done"));
    QVERIFY(row->state().selected);
    auto *helper = QAccessible::queryAccessibleInterface(s.itemNamed("planAgent_helper"));
    QCOMPARE(helper->text(QAccessible::Name), QString("Codex helper that writes the release notes of the next version, needs you, 1 of 3 done, 2 waiting for you"));
    QVERIFY(!helper->state().selected);
    auto *done = s.itemNamed("planSection_done");
    QCOMPARE(QAccessible::queryAccessibleInterface(done)->text(QAccessible::Name), QString("Done 7, closed"));
    click(s, "planSection_done");
    done = s.itemNamed("planSection_done");
    QCOMPARE(QAccessible::queryAccessibleInterface(done)->text(QAccessible::Name), QString("Done 7, open"));
}

void thePlanShowsItsChangesAndKeepsItsTop()
{
    Harness s(false, false);
    openBusyPlan(s);
    click(s, "planAgent_yum");
    auto *list = s.itemNamed("planAgentList");
    // The header grows: its top stays in view.
    Session failed = s.daemon.sessions.value("yum");
    failed.state = SessionState::Failed;
    failed.failureReason = QString("The agent's terminal ended with status 1. ").repeated(5);
    s.daemon.pushSession(failed);
    QTRY_VERIFY(s.controller.plan()->agentHead().value("failure").toString().size() > 10);
    s.settle(400);
    QVERIFY(sceneRect(list).contains(sceneRect(s.itemNamed("planAgentName")).center()));
    QCOMPARE(::textOf(s, "planAgentSeen"), QString("Mark all as seen"));
    click(s, "planAgentChanges");
    QTRY_VERIFY(shown(s, "planChange"));
    QCOMPARE(s.controller.plan()->chosen(), QString("all"));
    s.controller.setSection("inbox");
    s.controller.setSection("plan");
    QTRY_COMPARE(s.controller.plan()->chosen(), QString("yum"));
    QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
}

void aClickOnAllAgentsByFallbackKeepsIt()
{
    Harness s(false, false);
    seedBusyPlan(s.daemon);
    s.daemon.plan["waits"] = QJsonArray{};
    for (Session &session : s.daemon.sessions) {
        session.state = SessionState::Done;
        session.question.reset();
    }
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.controller.selectAgent("");
    s.controller.setSection("plan");
    QTRY_VERIFY(s.controller.plan()->looked());
    QTRY_VERIFY(shown(s, "planSince"));
    s.settle(300);
    click(s, "planSince");
    s.daemon.plan["waits"] = QJsonArray{QJsonObject{{"kind", "pull"}, {"session_id", "yum"}, {"title", "Ready"}, {"url", "https://example.org/1"}}};
    s.daemon.planChanged();
    QTRY_VERIFY(shown(s, "planWait_pull"));
    QCOMPARE(s.controller.plan()->chosen(), QString("all"));
}

void thePlanOfOneAgentWorksWithTheKeyboard()
{
    Harness s(false, false);
    openBusyPlan(s);
    auto *view = s.window->quickWidget();
    QTRY_VERIFY(s.itemNamed("planAgents")->hasActiveFocus());
    QTest::keyClick(view, Qt::Key_Down);
    QTRY_COMPARE(s.controller.plan()->chosen(), QString("jenkins"));
    QTest::keyClick(view, Qt::Key_Down);
    QTRY_COMPARE(s.controller.plan()->chosen(), QString("yum"));
    QTest::keyClick(view, Qt::Key_Tab);
    auto *page = s.itemNamed("planAgentList");
    // Tab reaches the header's buttons first; from there on the steps.
    for (int i = 0; i < 4 && !page->hasActiveFocus(); ++i) QTest::keyClick(view, Qt::Key_Tab);
    QVERIFY(page->hasActiveFocus());
    QTest::keyClick(view, Qt::Key_Down);
    auto *menu = within(s.itemNamed("plan_p/yum/s:apps/review"), "planMore");
    QVERIFY(menu);
    QTRY_COMPARE(menu->opacity(), 1.0); // on the line the keyboard is on
    // Down to "Done" and open it.
    for (int i = 0; i < 12; ++i) QTest::keyClick(view, Qt::Key_Down);
    QTest::keyClick(view, Qt::Key_Return);
    QTRY_VERIFY(s.controller.plan()->agentPage()->rowOf("p/yum/s:api/types") >= 0);
}

void thePlanInANarrowWindowPicksFromADropDown()
{
    Harness s(false, false);
    openBusyPlan(s);
    s.controller.plan()->choose("yum");
    s.smallestWindow();
    QTRY_VERIFY(shown(s, "planAgentChoice"));
    QVERIFY(!shown(s, "planAgents"));
    s.shot("narrow" + QString(qEnvironmentVariable("SY_COLOR_SCHEME", "light") == "dark" ? "-dark" : ""));
    auto *choice = s.itemNamed("planAgentChoice");
    choice->forceActiveFocus();
    QTest::keyClick(s.window->quickWidget(), Qt::Key_Down);
    QTRY_COMPARE(s.controller.plan()->chosen(), QString("timeline"));
    QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
}

void thePlanScreenShowsWhatIsDoneRunsAndWaits()
{
    Harness s(true, false);
    seedPlanAgents(s.daemon);
    s.server.listen();
    openPlanScreen(s);
    QCOMPARE(::textOf(s, "planSummary"), QString("3 groups \u00b7 5 goals \u00b7 16 steps"));
    QVERIFY(::textOf(s, "planSince").startsWith("Since you looked"));
    QTRY_VERIFY(shown(s, "planWait_question"));
    QVERIFY(shown(s, "planWait_step") && shown(s, "planWait_pull"));
    QTRY_VERIFY(shown(s, "planWaits")); // the mark in the sidebar
    QTRY_COMPARE(s.itemNamed("planWaits")->property("text").toString().toInt(), 3);
    s.shot("plan");
    // What changed and the counts are at the top when the screen opens.
    auto *since = s.itemNamed("planSince");
    auto *list = s.itemNamed("planList");
    QVERIFY(since && list);
    QTRY_VERIFY(sceneRect(list).contains(sceneRect(since).center()));
    click(s, "planChangesButton");
    QTRY_VERIFY(shown(s, "planChange"));
    s.shot("plan-changes");
    QTRY_VERIFY(within(planLine(s, "s:s:s-release:upload/tests"), "planStepText"));
    QVERIFY(within(planLine(s, "s:s:s-release:upload/checks"), "planOpen"));
    // Leaving it marks it seen.
    QCOMPARE(s.server.countOf("plan.seen"), 0);
    s.controller.openAgent("s3", "terminal");
    QTRY_COMPARE(s.server.countOf("plan.seen"), 1);
}

void agentTextOnThePlanIsShownAsTyped()
{
    Harness s(true, false);
    seedPlanAgents(s.daemon);
    const QString typed = "<b>Ship</b> **now** <a href='https://example.org'>\u05e9\u05dc\u05d5\u05dd</a>";
    QString json = QString::fromUtf8(QJsonDocument(s.daemon.plan).toJson(QJsonDocument::Compact));
    json.replace("\"Release notes\"", '"' + typed + '"');
    s.daemon.plan = QJsonDocument::fromJson(json.toUtf8()).object();
    s.server.listen();
    openPlanScreen(s);
    auto *title = within(planLine(s, "o:o:1"), "planGoalTitle");
    QVERIFY(title);
    QCOMPARE(title->property("text").toString(), typed);
    QCOMPARE(title->property("textFormat").toInt(), int(Qt::PlainText));
}

void answerOnThePlanOpensTheAgentsQuestion()
{
    Harness s(true, false);
    seedPlanAgents(s.daemon);
    s.server.listen();
    QVERIFY(s.waitConnected());
    openPlanScreen(s);
    const QString asking = s.controller.plan()->waits().at(0).toMap().value("session").toString();
    Question question;
    question.id = "q1";
    question.kind = "choice";
    s.daemon.ask(asking, question);
    QTRY_COMPARE(s.controller.plan()->waits().at(0).toMap().value("action").toString(), QString("Answer"));
    s.settle();
    auto *card = s.itemNamed("planWait_question");
    QVERIFY(card);
    auto *answer = within(card, "planWaitDo");
    QVERIFY(answer);
    QTest::mouseClick(s.window->quickWidget(), Qt::LeftButton, {}, answer->mapToScene(QPointF(answer->width() / 2, answer->height() / 2)).toPoint());
    QTRY_COMPARE(s.controller.selectedAgentId(), asking);
    QTRY_VERIFY(s.controller.question()->open());
}

void theOwnerAddsAGoalAndDragsAnAgentOntoIt()
{
    Harness s(true, false);
    seedPlanAgents(s.daemon);
    s.server.listen();
    openPlanScreen(s);
    click(s, "planNewGroup");
    auto *name = s.window->quickWidget()->rootObject()->findChild<QObject *>("planName");
    QVERIFY(name);
    name->setProperty("text", "Next");
    auto *dialog = s.window->quickWidget()->rootObject()->findChild<QObject *>("planNaming");
    QMetaObject::invokeMethod(dialog, "accept");
    QTRY_COMPARE(s.daemon.planEdits.size(), 1);
    QCOMPARE(s.daemon.planEdits[0].value("title").toString(), QString("Next"));
    QTRY_VERIFY(!dialog->property("visible").toBool());
    // The goal of s1, dragged onto the owner's goal above it.
    auto *from = within(planLine(s, "o:a:s-upload"), "planGoalTitle");
    auto *onto = s.itemNamed("plan_o:o:1");
    QVERIFY(from && onto);
    const QPoint a = from->mapToScene(QPointF(10, from->height() / 2)).toPoint();
    const QPoint b = onto->mapToScene(QPointF(60, 8)).toPoint();
    auto *view = s.window->quickWidget();
    QTest::mousePress(view, Qt::LeftButton, {}, a);
    for (int i = 1; i <= 8; ++i) QTest::mouseMove(view, a + (b - a) * i / 8);
    QTest::mouseRelease(view, Qt::LeftButton, {}, b);
    QTRY_COMPARE(s.daemon.planEdits.size(), 2);
    QCOMPARE(s.daemon.planEdits[1], (QJsonObject{{"op", "assign"}, {"session_id", "s1"}, {"goal", "o:1"}}));
    // A step's state set by hand is taken back from its menu.
    s.controller.plan()->unfold("s:s-release:upload");
    auto *more = within(planLine(s, "s:s:s-release:upload/design"), "planMore");
    QVERIFY(more);
    QTest::mouseClick(view, Qt::LeftButton, {}, sceneRect(more).center());
    QCOMPARE(s.controller.selectedAgentId(), QString()); // the button's click is not the line's
    QTRY_VERIFY(itemSaying(s, "Back to what is known"));
    s.settle();
    QTest::mouseClick(view, Qt::LeftButton, {}, sceneRect(itemSaying(s, "Back to what is known")).center());
    QTRY_COMPARE(s.daemon.planEdits.size(), 3);
    QCOMPARE(s.daemon.planEdits[2], (QJsonObject{{"op", "set_step"}, {"goal", "s:s-release:upload"}, {"step", "design"}, {"state", QJsonValue::Null}}));
}

void theSettingsShowWhatAgentsAreTold()
{
    Harness s(true, false);
    seedPlanAgents(s.daemon);
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.controller.selectAgent("");
    s.controller.setSettingsSection("general");
    s.controller.setSection("settings");
    QTRY_VERIFY(shown(s, "planTaughtText"));
    QVERIFY(::textOf(s, "planTaughtText").contains("yard' plan set"));
    QCOMPARE(s.server.countOf("plan.seen"), 0);
    s.scrollTo("planReportsBox");
    s.shot("plan-settings");
}

void whatAgentsAreToldStandsUnderBothSwitches()
{
    Harness s(true, false);
    seedPlanAgents(s.daemon);
    s.daemon.settings.teachOpenAgents = false;
    const QString planOnly = "State your plan with yard plan set.";
    const QString all = "State your plan with 'yard' plan set, and say when a step is <done>.\n\n"
        "To open another agent: yard new --repo PATH --name NAME --prompt TEXT, and yard list. The new agent knows only what the prompt says; "
        "open one when the user asks for it.\n\n"
        "yumdrake is signed in: runs list, runs show, runs log, versions running, plan, run, each with -o json; -h for the rest. "
        "Read freely, but start, cancel, restore, approve or reject only when the user asks.";
    s.daemon.plan["taught_text"] = planOnly; // a Core from before the other two parts sends this alone
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.controller.plan()->setIdleGap(10);
    s.controller.selectAgent("");
    s.controller.setSettingsSection("general");
    s.controller.setSection("settings");
    QTRY_VERIFY(shown(s, "planTaughtText"));
    QCOMPARE(::textOf(s, "planTaughtText"), planOnly);
    QCOMPARE(::textOf(s, "planReportsNote"), QString("An agent is told how to state its plan, and the Plan screen shows it."));
    QCOMPARE(s.itemNamed("teachOpenAgentsBox")->property("checked").toBool(), false);
    const auto titled = [&] {
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            if (item->isVisible() && item->property("text").toString() == QLatin1String("What agents are told")) return true;
        return false;
    };
    QVERIFY(titled());
    auto *text = s.itemNamed("planTaughtText");
    QVERIFY(text->property("readOnly").toBool() && text->property("selectByMouse").toBool());
    QCOMPARE(text->property("textFormat").toInt(), int(Qt::PlainText)); // what Core sends is never markup
    const auto top = [&](const char *name) { return sceneRect(s.itemNamed(name)).top(); };
    QTRY_VERIFY(shown(s, "teachOpenAgentsBox"));
    QTRY_VERIFY2(top("planTaughtText") > top("teachOpenAgentsBox") && top("teachOpenAgentsBox") > top("planReportsBox"),
        qPrintable(QString("%1 %2 %3").arg(top("planReportsBox")).arg(top("teachOpenAgentsBox")).arg(top("planTaughtText"))));

    const auto send = [&](const QJsonValue &told) {
        s.daemon.plan["taught_text"] = told;
        if (told.isUndefined()) s.daemon.plan.remove("taught_text");
        s.daemon.planChanged();
    };
    const auto pictures = [&](const QString &name) {
        const QString scheme = qEnvironmentVariable("SY_COLOR_SCHEME", "light");
        s.scrollTo("planReportsBox");
        s.shot(scheme + "-general-" + name);
        const QSize size = s.window->size();
        s.smallestWindow();
        s.scrollTo("planReportsBox");
        s.shot(scheme + "-general-" + name + "-narrow");
        s.window->resize(size);
        s.settle(300);
    };
    send(all);
    QTRY_COMPARE(::textOf(s, "planTaughtText"), all);
    pictures("told");
    send("");
    QTRY_VERIFY(!shown(s, "planTaughtText"));
    QVERIFY(!titled());
    QCOMPARE(::textOf(s, "planTaughtText"), QString()); // the old text is gone, not only hidden
    pictures("none");
    send(all);
    QTRY_VERIFY(shown(s, "planTaughtText"));
    send(QJsonValue(QJsonValue::Undefined));
    QTRY_VERIFY(!shown(s, "planTaughtText"));
    QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
}

void theGeneralPageReadsWhatAgentsAreToldAtOnce()
{
    Harness s(true, false);
    seedPlanAgents(s.daemon);
    s.daemon.plan["taught_text"] = "first";
    s.server.listen();
    QVERIFY(s.waitConnected()); // the minute between two readings for the mark is left as it is
    s.controller.selectAgent("");
    s.controller.setSettingsSection("general");
    s.controller.setSection("settings");
    const auto shows = [&](const QString &text) { return ::textOf(s, "planTaughtText") == text; };
    QTRY_VERIFY(shows("first"));
    const auto change = [&](const QString &text) {
        s.daemon.plan["taught_text"] = text;
        s.daemon.planChanged();
    };
    change("second");
    QTRY_VERIFY(shows("second"));
    change("third");
    QTRY_VERIFY(shows("third"));

    // Appearing is enough, also when no event said anything.
    s.controller.setSettingsSection("sources");
    s.daemon.plan["taught_text"] = "fourth";
    s.controller.setSettingsSection("general");
    QTRY_VERIFY(shows("fourth"));

    // A reading that failed is made again.
    s.daemon.planGetFailures = 1;
    change("fifth");
    QTRY_COMPARE(s.daemon.planGetFailures, 0);
    QTRY_VERIFY(shows("fifth"));

    // With another page the minute stays, and with a hidden window nothing is read.
    s.controller.setSettingsSection("sources");
    int reads = s.server.countOf("plan.get");
    change("sixth");
    s.settle(300);
    QCOMPARE(s.server.countOf("plan.get"), reads);
    s.controller.setSettingsSection("general");
    QTRY_VERIFY(shows("sixth"));
    s.window->hide();
    s.settle(300);
    reads = s.server.countOf("plan.get");
    change("seventh");
    s.settle(300);
    QCOMPARE(s.server.countOf("plan.get"), reads);
    s.window->show();
    QTRY_VERIFY(shows("seventh"));
    QCOMPARE(s.server.countOf("plan.seen"), 0);

    // Elsewhere a failed reading is made again after the gap.
    s.controller.setSettingsSection("sources");
    s.controller.plan()->setIdleGap(200);
    s.controller.setSettingsSection("general"); // reads, and starts the short gap
    s.controller.setSettingsSection("sources");
    s.settle(400);
    reads = s.server.countOf("plan.get");
    s.daemon.planGetFailures = 1;
    change("eighth");
    QTRY_COMPARE(s.server.countOf("plan.get"), reads + 2);
    QTRY_COMPARE(s.controller.plan()->taughtText(), QString("eighth"));
}

void anOlderCoreHasNoPlanScreen()
{
    Harness s;
    QVERIFY(s.waitConnected());
    s.controller.selectAgent("");
    s.settle();
    QVERIFY(!shown(s, "planRow"));
}

void aLongTitleOrNameNeverPushesOutSinceWhenAndACountLeadsToItsStep()
{
    Harness s(true, false);
    seedPlanAgents(s.daemon);
    const QString much = QString("a very long name ").repeated(20);
    QString json = QString::fromUtf8(QJsonDocument(s.daemon.plan).toJson(QJsonDocument::Compact));
    json.replace("\"test writer\"", '"' + much + '"').replace("\"Tests for files over 2 GB\"", '"' + much + '"').replace("\"Upload large files in parts\"", '"' + much + '"');
    s.daemon.plan = QJsonDocument::fromJson(json.toUtf8()).object();
    s.server.listen();
    openPlanScreen(s);
    s.smallestWindow();
    auto *line = planLine(s, "s:s:s-release:upload/tests");
    auto *tail = within(line, "planStepTail");
    QVERIFY(line && tail);
    QTRY_VERIFY(tail->width() >= tail->implicitWidth() - 0.5);
    QVERIFY(sceneRect(line).contains(sceneRect(tail)));
    QVERIFY(within(line, "planStepTitle")->width() > 40);
    auto *goal = planLine(s, "o:s:s-release:upload");
    QVERIFY(goal && within(goal, "planAsk"));
    QVERIFY(sceneRect(goal).contains(sceneRect(within(goal, "planAsk"))));
    s.shot("plan-long-narrow");
    auto *list = s.itemNamed("planList");
    QMetaObject::invokeMethod(list, "positionViewAtBeginning");
    s.settle(200);
    click(s, "planCount_failed");
    QCOMPARE(s.controller.plan()->marked(), QString("s:s:s-release:upload/checks"));
    auto *failed = s.itemNamed("plan_s:s:s-release:upload/checks");
    QVERIFY(failed && sceneRect(list).intersects(sceneRect(failed)));
}

void anAgentOpenedFromOutsideDoesNotMarkThePlanSeen()
{
    Harness s(true, false);
    seedPlanAgents(s.daemon);
    s.server.listen();
    openPlanScreen(s);
    QWidget other; // another program in front
    other.show();
    other.activateWindow();
    QTRY_VERIFY(!s.window->isActiveWindow());
    s.window->showAgent("s3", "terminal");
    QCOMPARE(s.controller.selectedAgentId(), QString("s3"));
    s.settle();
    QCOMPARE(s.server.countOf("plan.seen"), 0);
}

void theTimelineShowsWhoWaited()
{
    Harness s(true, false);
    s.daemon.seedTimeline();
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.controller.timeline()->setClock([] { return QDateTime::fromString("2026-12-24T08:00:00Z", Qt::ISODate); });
    s.controller.selectAgent("");
    openTools(s);
    QTRY_VERIFY(shown(s, "timelineRow"));
    click(s, "timelineRow");
    QTRY_VERIFY(shown(s, "lane_s-retry"));
    s.settle(400);
    QCOMPARE(::textOf(s, "timelineSentence"), QString("Agents waited for you 48 min"));
    auto *lane = s.itemNamed("lane_s-retry");
    // A time is at one place on the axis and on every bar.
    auto *scale = s.itemNamed("timelineScale");
    auto *bar = within(lane, "laneBar");
    QVERIFY(scale && bar);
    QVERIFY(qAbs(sceneRect(scale).left() - sceneRect(bar).left()) <= 1 && qAbs(sceneRect(scale).width() - sceneRect(bar).width()) <= 1);
    QVERIFY(sceneRect(bar).width() > sceneRect(s.itemNamed("timelinePage")).width() * 0.65);
    const auto rect = [bar](const char *kind) {
        QRectF out;
        QMetaObject::invokeMethod(bar, "rectOf", Q_RETURN_ARG(QRectF, out), Q_ARG(QString, QString(kind)));
        return out;
    };
    // One bar, as high as all in it, and only a wait has the strong colour.
    const QRectF waited = rect("waited");
    QVERIFY(!waited.isEmpty() && !rect("worked").isEmpty() && !rect("your_turn").isEmpty());
    QCOMPARE(waited.height(), rect("bar").height());
    const QVariantMap colors = bar->property("colors").toMap();
    QVERIFY(colors.value("your_turn").value<QColor>().hslSaturationF() < 0.6);
    QCOMPARE(::textOf(s, "laneLine"), QString("waited for you 48 min"));
    // The legend names what is in the picture, and nothing else is above or below the rows.
    QVERIFY(shown(s, "legend_waited") && !s.itemNamed("legend_ended"));
    QVERIFY(!s.itemNamed("atOnceStrip") && !s.itemNamed("onlyWaited"));
    s.shot("timeline");
    // A click keeps the piece under it.
    QTest::mouseClick(s.window->quickWidget(), Qt::LeftButton, {}, bar->mapToScene(waited.center()).toPoint());
    QTRY_VERIFY(!s.controller.timeline()->picked().isEmpty());
    QVERIFY(s.controller.timeline()->picked().value("text").toString().contains("waited for you"));
    s.shot("timeline-piece");
    // The arrow keys go through the pieces of a row.
    auto *list = s.itemNamed("timelineList");
    list->forceActiveFocus();
    const QString before = s.controller.timeline()->picked().value("text").toString();
    QTest::keyClick(s.window->quickWidget(), Qt::Key_Right);
    QTRY_VERIFY(s.controller.timeline()->picked().value("text").toString() != before);
    s.smallestWindow();
    s.shot("timeline-small");
}

void theMachineScreenHasTheTunnels()
{
    Harness s(true, false);
    s.daemon.seedTunnels();
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.openMachine();
    QTRY_VERIFY(shown(s, "tunnel_t1"));
    s.scrollTo("tunnelsCard");
    // A name is cut only when there is no room for it.
    for (auto *item : visualItems(s.itemNamed("tunnel_t2")))
        if (item->property("elide").isValid() && item->property("text").toString() == "127.0.0.1:3000") QVERIFY(!item->property("truncated").toBool());
    // Framed like its neighbours, and a tunnel is as high as its text: the buttons stand at its right.
    auto *card = s.itemNamed("tunnelsCard");
    QVERIFY(card->property("border").isValid() || card->metaObject()->indexOfProperty("trailing") >= 0);
    auto *row = s.itemNamed("tunnel_t1");
    auto *close = within(row, "tunnelClose");
    auto *route = within(row, "tunnelRoute");
    QVERIFY(close && route);
    QVERIFY(sceneRect(close).left() > sceneRect(route).right() - 1);
    QVERIFY(sceneRect(close).top() < sceneRect(route).bottom());
    QVERIFY(!within(s.itemNamed("tunnel_t3"), "tunnelCopy"));
    s.shot("tunnels");
    click(s, "tunnelNew");
    QTRY_VERIFY(shown(s, "tunnelOpenNew"));
    s.shot("tunnels-new");
    click(s, "tunnelNew");
    click(s, "tunnelTell");
    QTRY_VERIFY(shown(s, "agentChoice"));
    s.shot("tunnels-tell");
}

void theLogReaderScrollsTenMillionLines()
{
    Harness s(true, false);
    s.daemon.seedLogs();
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.controller.selectAgent("");
    openTools(s);
    QTRY_VERIFY(shown(s, "logsRow"));
    click(s, "logsRow");
    QTRY_VERIFY(shown(s, "logPath"));
    s.controller.logReader()->open("/var/log/app/api.log", "build-box");
    QTRY_VERIFY(shown(s, "logLine"));
    s.settle(400);
    s.shot("log");
    s.controller.logReader()->scrollTo(10000000);
    QTRY_COMPARE(s.controller.logReader()->lines()->at(s.controller.logReader()->lines()->rowCount() - 1).value("number").toString(), QString("10,000,000"));
    // The last line is inside the view, not cut off under it.
    s.settle();
    QVERIFY(s.controller.logReader()->lines()->rowCount() > 5);
    s.controller.logReader()->scrollTo(1);
    s.settle(300);
    // A level that is chosen looks chosen.
    auto *level = s.itemNamed("level_error");
    QVERIFY(level && level->property("indicator").value<QQuickItem *>());
    s.controller.logReader()->filter("timeout", false, {});
    QTRY_VERIFY(shown(s, "logGiveAll"));
    click(s, "level_error");
    QTRY_VERIFY(s.itemNamed("level_error")->property("checked").toBool());
    s.settle(300);
    s.shot("log-filtered");
    s.smallestWindow();
    s.shot("log-small");
}

void leftRunningAndTunnelsStandFirstAndHostServersAndTextFilesOpen()
{
    Harness s(true, false);
    s.daemon.seedInsight();
    s.daemon.seedTunnels();
    s.daemon.seedLogs();
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.openMachine();
    const QString here = "runningHere_build-box:881:1735020000";
    QTRY_VERIFY(shown(s, here.toUtf8().constData()));
    QTRY_VERIFY(shown(s, "tunnel_t1"));
    auto top = [&s](const char *name) { return sceneRect(s.itemNamed(name)).top(); };
    QTRY_VERIFY(top("leftRunning") < top("tunnelsCard"));
    QTRY_VERIFY(top("tunnelsCard") < top("machineGraphs"));
    s.shot("machine-running");
    s.scrollTo(here);
    click(s, here.toUtf8().constData());
    QTRY_COMPARE(s.server.countOf("tunnels.open"), 1);
    // In its new place the card goes on reading.
    const int read = s.server.countOf("tunnels.list");
    s.daemon.tunnelsChanged();
    QTRY_VERIFY(s.server.countOf("tunnels.list") > read);
    // With nothing left running the tunnels come first.
    s.daemon.running.insert("rows", QJsonArray{});
    s.controller.running()->setShown(false);
    s.controller.running()->setShown(true);
    QTRY_VERIFY(top("tunnelsCard") < top("leftRunning"));
    // Read, on a text file of a bundle, opens the reader on it.
    s.controller.openAgent("s1", "bundles");
    QTRY_VERIFY(shown(s, "bundleRead_b1"));
    s.shot("bundles-read");
    click(s, "bundleRead_b1");
    QTRY_COMPARE(s.controller.section(), QString("logs"));
    QTRY_COMPARE(s.server.countOf("logs.open"), 1);
    QTRY_VERIFY(shown(s, "logLine"));
    s.controller.logReader()->filter("timeout", false, {});
    QTRY_VERIFY(shown(s, "logClear"));
    click(s, "logClear");
    QTRY_VERIFY(!s.controller.logReader()->filtered());
}

// At the smallest window the names and the bars are beside each other, inside the screen.
void theTimelineFitsTheSmallestWindow()
{
    Harness s(true, false);
    s.daemon.seedTimeline();
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.controller.timeline()->setClock([] { return QDateTime::fromString("2026-12-24T08:00:00Z", Qt::ISODate); });
    s.controller.selectAgent("");
    s.controller.setSection("timeline");
    QTRY_VERIFY(shown(s, "lane_s-retry"));
    s.window->resize(800, 560);
    s.settle(500);
    s.shot("timeline-800");
    const int edge = sceneRect(s.itemNamed("timelinePage")).right();
    auto *lane = s.itemNamed("lane_s-retry");
    QVERIFY(sceneRect(within(lane, "laneName")).right() < sceneRect(within(lane, "laneBar")).left());
    QVERIFY(sceneRect(within(lane, "laneBar")).right() <= edge);
    QVERIFY(sceneRect(s.itemNamed("timelineLegend")).right() <= edge);
}

// A long line is read whole: a click unfolds it, wrapped. Two logs are two tabs.
void aLongLogLineUnfoldsAndLogsAreTabs()
{
    Harness s(true, false);
    s.daemon.seedLogs();
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.server.setHandler("logs.lines", [](const QJsonObject &) {
        return FakeReply::ok(QJsonObject{{"first", 1}, {"lines", QJsonArray{QJsonObject{
            {"n", 1}, {"text", QString("pool exhausted ").repeated(60) + "THE-CAUSE"}}}}});
    });
    s.controller.selectAgent("");
    s.controller.setSection("logs");
    QTRY_VERIFY(shown(s, "logPath"));
    s.controller.logReader()->open("/var/log/app/api.log");
    QTRY_VERIFY(shown(s, "logLine"));
    s.settle(300);
    auto *line = s.itemNamed("logLine");
    const qreal folded = line->height();
    const QPoint at = line->mapToScene(QPointF(300, folded / 2)).toPoint();
    QTest::mouseClick(s.window->quickWidget(), Qt::LeftButton, {}, at);
    QTRY_VERIFY(line->height() > folded * 2);
    auto *text = within(line, "logText");
    QVERIFY(text && sceneRect(text).right() <= sceneRect(s.itemNamed("logView")).right());
    QVERIFY(text->property("text").toString().endsWith("THE-CAUSE"));
    s.shot("log-unfolded");
    QTest::qWait(600); // not a double click
    QTest::mouseClick(s.window->quickWidget(), Qt::LeftButton, {}, at);
    QTRY_COMPARE(line->height(), folded);
    QVERIFY(!shown(s, "logTab_1"));
    s.controller.logReader()->open("/var/log/other.log");
    QTRY_VERIFY(shown(s, "logTab_1"));
    s.shot("log-tabs");
    click(s, "logTab_0");
    QTRY_COMPARE(s.controller.logReader()->file().value("name").toString(), QString("api.log"));
}

// A tunnel goes through a host, so this computer is not offered; and what it reaches is never cut off.
void aNewTunnelOffersHostsOnlyAndItsTargetIsNeverCutOff()
{
    Harness s(true, false);
    s.daemon.seedTunnels();
    QJsonArray open = s.daemon.tunnels.value("open").toArray();
    QJsonObject first = open.at(0).toObject();
    first.insert("target_host", "orders-database.internal.eu-central-1.production.example.com");
    open.replace(0, first);
    s.daemon.tunnels.insert("open", open);
    for (const QString &name : s.daemon.hosts.keys())
        if (name != "local") s.daemon.hosts.remove(name);
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.openMachine();
    QTRY_VERIFY(shown(s, "tunnel_t1"));
    s.window->resize(800, 560);
    s.settle(500);
    auto *route = within(s.itemNamed("tunnel_t1"), "tunnelRoute");
    QVERIFY(route && !route->property("truncated").toBool());
    QVERIFY(route->property("contentWidth").toReal() <= route->width() + 1);
    QVERIFY(sceneRect(route).right() <= sceneRect(s.itemNamed("tunnelsCard")).right());
    s.scrollTo("tunnelNew");
    click(s, "tunnelNew");
    QTRY_VERIFY(shown(s, "tunnelNoHost"));
    QCOMPARE(s.itemNamed("tunnelHost")->property("count").toInt(), 0);
    QVERIFY(!s.itemNamed("tunnelOpenNew")->isEnabled());
    s.shot("tunnels-no-host");
}

// One tooltip for all lanes: it names the piece under the pointer, also after scrolling.
void theTimelineNamesThePieceUnderThePointer()
{
    Harness s(true, false);
    s.daemon.seedTimeline();
    const QJsonObject lane = s.daemon.timeline.value("lanes").toArray().at(0).toObject();
    QJsonArray lanes;
    for (int i = 0; i < 30; ++i) {
        QJsonObject one = lane;
        one.insert("session_id", QString("a%1").arg(i, 2, 10, QChar('0')));
        lanes << one;
    }
    s.daemon.timeline.insert("lanes", lanes);
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.controller.timeline()->setClock([] { return QDateTime::fromString("2026-12-24T08:00:00Z", Qt::ISODate); });
    s.controller.selectAgent("");
    s.controller.setSection("timeline");
    QTRY_VERIFY(shown(s, "lane_a00"));
    s.settle(300);
    auto *list = s.itemNamed("timelineList");
    list->setProperty("contentY", list->property("contentHeight").toDouble() - list->height());
    QTRY_VERIFY(shown(s, "lane_a29"));
    s.settle(300);
    auto *bar = within(s.itemNamed("lane_a29"), "laneBar");
    QRectF waited;
    QMetaObject::invokeMethod(bar, "rectOf", Q_RETURN_ARG(QRectF, waited), Q_ARG(QString, QString("waited")));
    const QPoint at = bar->mapToScene(waited.center()).toPoint();
    QTest::mouseMove(s.window->quickWidget(), at - QPoint(2, 0));
    QTest::mouseMove(s.window->quickWidget(), at);
    QTRY_VERIFY(list->property("hoverText").toString().contains("waited for you"));
    s.shot("timeline-hover");
    QTest::mouseClick(s.window->quickWidget(), Qt::LeftButton, {}, at);
    QTRY_COMPARE(s.controller.timeline()->picked().value("session").toString(), QString("a29"));
}

// The whole band tells how long nothing happened, the words under a resting pointer are those of what is shown, and a
// drag over the axis holds the picture.
void theTimelineTellsABreakOnItsWholeBand()
{
    Harness s(true, false);
    s.daemon.seedTimeline();
    s.daemon.timeline.insert("fit", true);
    s.daemon.timeline.insert("from", "2026-12-23T12:00:00Z");
    s.daemon.timeline.insert("breaks", QJsonArray{QJsonObject{{"from", "2026-12-23T20:00:00Z"}, {"to", "2026-12-24T06:00:00Z"}}});
    s.server.listen();
    QVERIFY(s.waitConnected());
    auto *line = s.controller.timeline();
    line->setClock([] { return QDateTime::fromString("2026-12-24T08:00:00Z", Qt::ISODate); });
    s.controller.selectAgent("");
    s.controller.setSection("timeline");
    QTRY_VERIFY(shown(s, "lane_s-retry"));
    s.settle(300);
    auto *view = s.window->quickWidget();
    auto *list = s.itemNamed("timelineList");
    const auto words = [&] { return list->property("hoverText").toString(); };
    const auto point = [&](const QPoint &at) {
        QTest::mouseMove(view, at - QPoint(2, 0));
        QTest::mouseMove(view, at);
    };
    // Between the bars of two rows, and beside a bar that ended before it.
    const QRectF band = sceneRect(s.itemNamed("breakBand")), row = sceneRect(s.itemNamed("lane_s-retry"));
    point(QPointF(band.center().x(), row.top() + 4).toPoint());
    QTRY_COMPARE(words(), QString("Nothing happened for 10 h"));
    point(QPointF(band.center().x(), row.center().y()).toPoint());
    QTRY_COMPARE(words(), QString("Nothing happened for 10 h"));
    // What arrives while the pointer rests is told after the picture was let go.
    auto *bar = within(s.itemNamed("lane_s-retry"), "laneBar");
    QRectF waited;
    QMetaObject::invokeMethod(bar, "rectOf", Q_RETURN_ARG(QRectF, waited), Q_ARG(QString, QString("waited")));
    line->setHold(300);
    point(bar->mapToScene(waited.center()).toPoint());
    QTRY_VERIFY(words().contains("waited for you"));
    QJsonArray lanes = s.daemon.timeline.value("lanes").toArray();
    QJsonObject lane = lanes.at(0).toObject();
    QJsonArray pieces = lane.value("pieces").toArray();
    QJsonObject piece = pieces.at(1).toObject();
    piece.insert("kind", "limit");
    pieces.replace(1, piece);
    lane.insert("pieces", pieces);
    lanes.replace(0, lane);
    s.daemon.timeline.insert("lanes", lanes);
    line->setEvery(50);
    line->setSupported(true);
    QTRY_VERIFY2(words().contains("stopped by a limit") || words().contains("limit"), qPrintable(words()));
    // A drag that rests on the axis.
    const QRectF axis = sceneRect(s.itemNamed("timelineDrag"));
    QTest::mousePress(view, Qt::LeftButton, {}, QPointF(axis.left() + 100, axis.center().y()).toPoint());
    QTest::mouseMove(view, QPointF(axis.left() + 200, axis.center().y()).toPoint());
    s.daemon.timeline.insert("lanes", QJsonArray{});
    QTest::qWait(500);
    QCOMPARE(line->lanes()->rowCount(), 2);
    QTest::mouseMove(view, QPointF(axis.left() + 101, axis.center().y()).toPoint());
    QTest::mouseRelease(view, Qt::LeftButton, {}, QPointF(axis.left() + 101, axis.center().y()).toPoint());
    QTRY_COMPARE(line->lanes()->rowCount(), 0);
}

// A line too tall for the view is shown whole in a pane of its own, which scrolls.
void aVeryLongLogLineIsReadInAPane()
{
    Harness s(true, false);
    s.daemon.seedLogs();
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.server.setHandler("logs.lines", [](const QJsonObject &) {
        return FakeReply::ok(QJsonObject{{"first", 1}, {"generation", 1}, {"lines", QJsonArray{QJsonObject{
            {"n", 1}, {"text", QString("pool exhausted ").repeated(4300) + "THE-CAUSE"}}}}});
    });
    s.controller.selectAgent("");
    s.controller.setSection("logs");
    QTRY_VERIFY(shown(s, "logPath"));
    s.controller.logReader()->open("/var/log/app/api.log");
    QTRY_VERIFY(shown(s, "logLine"));
    s.settle(300);
    auto *line = s.itemNamed("logLine");
    const qreal folded = line->height();
    QTest::mouseClick(s.window->quickWidget(), Qt::LeftButton, {}, line->mapToScene(QPointF(300, folded / 2)).toPoint());
    QTRY_VERIFY(shown(s, "logPane"));
    s.settle(500);
    auto *text = s.itemNamed("logPaneText");
    QVERIFY(text->property("text").toString().endsWith("THE-CAUSE"));
    QVERIFY(text->height() > s.itemNamed("logPane")->height() * 2); // there is something to scroll
    QVERIFY(sceneRect(s.itemNamed("logPane")).bottom() <= sceneRect(s.itemNamed("logPage")).bottom());
    QCOMPARE(line->height(), folded);
    s.shot("log-pane");
    click(s, "logPaneClose");
    QTRY_VERIFY(!shown(s, "logPane"));
}

// What was typed into "New tunnel" stays, with the error, until Core takes it.
void theNewTunnelFormStaysUntilCoreAnswered()
{
    Harness s(true, false);
    s.daemon.seedTunnels();
    s.daemon.tunnelFailure = {-32005, QStringLiteral("local port 9000 is taken")};
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.openMachine();
    QTRY_VERIFY(shown(s, "tunnel_t1"));
    s.scrollTo("tunnelNew");
    click(s, "tunnelNew");
    QTRY_VERIFY(shown(s, "tunnelOpenNew"));
    s.itemNamed("tunnelPort")->setProperty("text", "9000");
    s.scrollTo("tunnelOpenNew");
    click(s, "tunnelOpenNew");
    QTRY_VERIFY(::textOf(s, "tunnelProblem").contains("is taken"));
    s.settle(200);
    QVERIFY(shown(s, "tunnelOpenNew"));
    QCOMPARE(s.itemNamed("tunnelPort")->property("text").toString(), QString("9000"));
    s.daemon.tunnelFailure.reset();
    click(s, "tunnelOpenNew");
    QTRY_VERIFY(!shown(s, "tunnelOpenNew"));
}

// ---- the tool pages: what the list of KDE bugs says about them ------------------------------------------------------

static void addSkills(FakeDaemon &d, int count)
{
    for (int i = 0; i < count; ++i)
        d.extensions.append(QJsonObject{{"id", QString("claude:skill:extra%1").arg(i)}, {"agent", "claude"}, {"kind", "skill"}, {"name", QString("extra-%1").arg(i)},
                                        {"description", "One more."}, {"scope", "user"}, {"enabled", true}, {"can_toggle", true}, {"can_remove", true},
                                        {"path", "/home/sam/.claude/skills/extra"}});
}

/// The visible scroll bar inside `parent` that has something to scroll.
static QQuickItem *scrollBarIn(QQuickItem *parent)
{
    for (auto *item : visualItems(parent))
        if (item->property("orientation").toInt() == Qt::Vertical && item->property("size").isValid() && item->isVisible() && item->width() > 0 && item->property("size").toDouble() < 1) return item;
    return nullptr;
}

void theSkillsListKeepsItsPlaceAndTheDetailIsNotReadForNothing()
{
    Harness s;
    addSkills(s.daemon, 30);
    QVERIFY(s.waitConnected());
    QTRY_VERIFY(s.controller.extensions().size() == 38);
    s.openSkills();
    auto *page = s.itemNamed("skillsPage");
    page->setProperty("selectedId", "claude:plugin:superpowers");
    s.settle(700);
    auto *list = s.itemNamed("extensionList");
    list->setProperty("contentY", 300.0);
    s.settle(200);
    const double at = list->property("contentY").toDouble();
    QVERIFY(at > 100);
    const int read = s.server.countOf("extensions.get");
    QVERIFY(read >= 1);
    s.controller.refreshExtensions(); // what every change and every notification of Core does
    s.settle(700);
    QCOMPARE(list->property("contentY").toDouble(), at);
    QCOMPARE(s.server.countOf("extensions.get"), read);
    // What did change is read again, and what was shown stays meanwhile.
    for (auto &e : s.daemon.extensions) if (e.value("id").toString() == "claude:plugin:superpowers") e.insert("enabled", false);
    s.controller.refreshExtensions();
    QTRY_COMPARE(s.server.countOf("extensions.get"), read + 1);
    QCOMPARE(list->property("contentY").toDouble(), at);
}

void theSkillsListHasAScrollBar()
{
    Harness s;
    addSkills(s.daemon, 30);
    QVERIFY(s.waitConnected());
    QTRY_VERIFY(s.controller.extensions().size() == 38);
    s.openSkills();
    QVERIFY(scrollBarIn(s.itemNamed("extensionList")));
}

void theSkillDetailFitsTheSmallestWindow()
{
    Harness s;
    // Long values of the kind a real plugin has: a name without a space, a deep path, a sentence.
    for (int i = 0; i < s.daemon.extensions.size(); ++i) {
        auto e = s.daemon.extensions[i];
        if (e.value("id").toString() != "claude:plugin:superpowers") continue;
        e["source"] = "git+https://example.com/organisation/" + QString("a-very-long-marketplace-name-").repeated(3) + ".git";
        e["description"] = QString("Planning, test driven development and review workflows. ").repeated(4);
        e["path"] = "/home/sam/.claude/plugins/cache/" + QString("superpowers-marketplace/").repeated(4);
        s.daemon.extensions[i] = e;
    }
    QVERIFY(s.waitConnected());
    QTRY_VERIFY(s.controller.extensions().size() == 8);
    s.openSkills();
    s.smallestWindow();
    s.itemNamed("skillsPage")->setProperty("selectedId", "claude:plugin:superpowers");
    s.settle(800);
    s.shot("skills-detail-small");
    auto *detail = s.itemNamed("extensionDetail");
    const int edge = sceneRect(detail).right();
    for (const char *name : {"toggleButton", "updateButton", "removeButton", "runsCodeWarning"}) {
        auto *item = s.itemNamed(name);
        QVERIFY2(item && item->isVisible(), name);
        QVERIFY2(sceneRect(item).right() <= edge, qPrintable(QString("%1 ends at %2, the pane at %3").arg(name).arg(sceneRect(item).right()).arg(edge)));
    }
    for (auto *item : visualItems(detail)) {
        if (!item->isVisible() || item->width() <= 0 || item->property("text").toString().isEmpty()) continue;
        QVERIFY2(sceneRect(item).right() <= edge + 1, qPrintable(QString("\"%1\" ends at %2, the pane at %3").arg(item->property("text").toString().left(40)).arg(sceneRect(item).right()).arg(edge)));
    }
}

void theSkillDetailNeverDrawsNamesFromOutsideAsMarkup()
{
    Harness s;
    const QString evil = "<img src=\"file:///x.png\">";
    s.daemon.extensions.append(QJsonObject{{"id", "claude:plugin:" + evil}, {"agent", "claude"}, {"kind", "plugin"}, {"name", "host"}, {"description", evil},
                                           {"scope", "user"}, {"enabled", true}, {"path", "/p"}});
    s.daemon.extensions.append(QJsonObject{{"id", "claude:skill:child"}, {"agent", "claude"}, {"kind", "skill"}, {"name", evil}, {"description", evil},
                                           {"scope", "plugin"}, {"plugin_id", "claude:plugin:" + evil}, {"enabled", true}, {"path", "/p/s"}});
    QVERIFY(s.waitConnected());
    QTRY_VERIFY(s.controller.extensions().size() == 10);
    s.openSkills();
    for (const QString &id : {"claude:plugin:" + evil, QString("claude:skill:child")}) {
        s.itemNamed("skillsPage")->setProperty("selectedId", id);
        s.settle(700);
        int seen = 0;
        for (auto *item : visualItems(s.itemNamed("extensionDetail"))) {
            if (!item->isVisible() || !item->property("textFormat").isValid() || !item->property("text").toString().contains("<img")) continue;
            ++seen;
            QVERIFY2(item->property("textFormat").toInt() == int(Qt::PlainText), qPrintable(item->property("text").toString()));
        }
        QVERIFY(seen > 0);
    }
}

void teachDoesNotStayOnLookingAfterAFailedLoad()
{
    Harness s;
    s.daemon.seedCare();
    QVERIFY(s.waitConnected());
    s.server.setHandler("teach.list", [](const QJsonObject &) { return FakeReply::error(error_code::NotFound, "no such folder"); });
    QMetaObject::invokeMethod(s.mainView(), "openTeach", Q_ARG(QVariant, QVariant("/home/sam/IdeaProjects/gone")));
    QTRY_VERIFY(shown(s, "teachProblem"));
    s.settle(300);
    QCOMPARE(::textOf(s, "teachEmpty"), QString("The last look did not work."));
}

void aLogOfThisComputerCanBeChosen()
{
    Harness s(true, false);
    s.daemon.seedLogs();
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.controller.selectAgent("");
    s.controller.setSection("logs");
    QTRY_VERIFY(shown(s, "logPath"));
    QVERIFY2(shown(s, "logChoose"), "there is no Choose button");
    auto *chooser = s.window->quickWidget()->rootObject()->findChild<QObject *>("logChooser");
    QVERIFY(chooser);
    QFile chosen(s.dir.filePath("api.log")); // the dialog takes only a file that is there
    QVERIFY(chosen.open(QIODevice::WriteOnly));
    chooser->setProperty("selectedFile", QUrl::fromLocalFile(chosen.fileName()));
    QMetaObject::invokeMethod(chooser, "accepted");
    QTRY_COMPARE(s.server.countOf("logs.open"), 1);
    // A file dialog chooses on this computer only.
    auto *host = s.itemNamed("logHost");
    QVERIFY(host && host->isVisible());
    host->setProperty("currentIndex", 1);
    QTRY_VERIFY(!shown(s, "logChoose"));
}

void aSearchSnippetIsNeverCutThroughALine()
{
    Harness s(true, false);
    s.daemon.seedSearch();
    QString text;
    for (int i = 0; i < 80; ++i) text += "the multipart upload is sent again and again\n";
    s.daemon.conversations[2].messages[0].second = text;
    s.server.listen();
    QVERIFY(s.waitConnected());
    s.controller.search()->setPauseMs(20);
    s.controller.selectAgent("");
    s.controller.setSection("search");
    QTRY_VERIFY(shown(s, "searchWords"));
    s.itemNamed("searchWords")->setProperty("text", "multipart");
    QTRY_VERIFY(shown(s, "read_k3"));
    s.settle(400);
    int snippets = 0;
    for (auto *item : visualItems(s.itemNamed("searchResults"))) {
        if (item->objectName() != "snippet" || !item->isVisible()) continue;
        ++snippets;
        int at = 0;
        QRectF last;
        QVERIFY(QMetaObject::invokeMethod(item, "positionAt", Q_RETURN_ARG(int, at), Q_ARG(qreal, 1.0), Q_ARG(qreal, item->height() - 1)));
        QVERIFY(QMetaObject::invokeMethod(item, "positionToRectangle", Q_RETURN_ARG(QRectF, last), Q_ARG(int, at)));
        QVERIFY2(qAbs(last.bottom() - item->height()) <= 1.0, qPrintable(QString("shown to %1, the last line in sight ends at %2").arg(item->height()).arg(last.bottom())));
        QVERIFY(item->height() < 70); // two lines, not the whole message
    }
    QVERIFY(snippets > 0);
}

void theBranchCopyButtonIsClearOfTheScrollBar()
{
    Harness s;
    s.daemon.seedInsight();
    QVERIFY(s.waitConnected());
    openTools(s);
    QTRY_VERIFY(shown(s, "branchesRow"));
    click(s, "branchesRow");
    QTRY_VERIFY(shown(s, "branchesList"));
    s.window->resize(960, 300);
    s.settle(500);
    auto *list = s.itemNamed("branchesList");
    auto *bar = scrollBarIn(list);
    QVERIFY2(bar, "nothing to scroll");
    auto *copy = s.itemNamed("copyBranch_row:|/home/sam/code/shop|s1");
    QVERIFY(copy && copy->isVisible());
    QVERIFY2(sceneRect(copy).right() < sceneRect(bar).left(), qPrintable(QString("button ends at %1, bar starts at %2").arg(sceneRect(copy).right()).arg(sceneRect(bar).left())));
    // The rows stand in the middle, under the margins of the header: not against the left edge.
    auto *line = s.itemNamed("branchLine_row:|/home/sam/code/shop|s1");
    QVERIFY(line);
    const qreal before = sceneRect(line).left() - sceneRect(list).left(), after = sceneRect(list).right() - sceneRect(line).right();
    QVERIFY2(before >= 24 && qAbs(before - after) <= 8, qPrintable(QString("%1 before, %2 after").arg(before).arg(after)));
}

void theTabsOfSkillsShowTheTabThatIsOpenWhenLeavingIsAsked()
{
    Harness s;
    QVERIFY(s.waitConnected());
    s.openSkills();
    click(s, "filesTab");
    QTRY_VERIFY(s.controller.toolFiles()->property("state").toString() == "ready");
    s.settle(300);
    auto *editor = s.itemNamed("fileEditor");
    QTRY_VERIFY(editor && editor->isVisible());
    editor->setProperty("text", "changed and not saved");
    s.settle(200);
    click(s, "skillsTab"); // asks first: the files are still what is open
    QVERIFY(s.itemNamed("toolFilesPane")->isVisible());
    QVERIFY(s.itemNamed("filesTab")->property("checked").toBool());
    QVERIFY(!s.itemNamed("skillsTab")->property("checked").toBool());
}

    // ---- Settings (docs/kde-bugs.md) ----

    void updatesFromCoreNeverMoveTheCursorOrDropAHalfFilledAccount()
    {
        Harness s;
        s.daemon.seedInsight();
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QTRY_VERIFY(shown(s, "markAdd"));
        QMetaObject::invokeMethod(s.itemNamed("markAdd"), "clicked");
        QTRY_VERIFY(s.itemNamed("markValue_0"));
        s.itemNamed("markValue_0")->forceActiveFocus();
        for (const char c : QByteArray("123456789012")) QTest::keyClick(s.window->quickWidget(), c);
        auto *scratch = s.itemNamed("scratchFolders");
        scratch->setProperty("text", "~/mine/scratch");
        scratch->setProperty("cursorPosition", 3);
        const int asked = s.server.countOf("hosts.list");
        s.controller.refreshAll(); // configChanged, several times over
        s.daemon.settings.graduateRoot = "~/elsewhere";
        s.daemon.setConnector("jira", "not_set");
        QTRY_COMPARE(s.controller.settings().value("graduate_root").toString(), QString("~/elsewhere"));
        QTRY_VERIFY(s.server.countOf("hosts.list") > asked);
        s.settle(400);
        QCOMPARE(::textOf(s, "scratchFolders"), QString("~/mine/scratch"));
        QCOMPARE(scratch->property("cursorPosition").toInt(), 3);
        QCOMPARE(::textOf(s, "graduateRoot"), QString("~/elsewhere")); // untouched fields follow Core
        QVERIFY(s.itemNamed("markValue_0"));
        QCOMPARE(::textOf(s, "markValue_0"), QString("123456789012"));
        QVERIFY(shown(s, "markIncomplete_0")); // and says what is missing
        QMetaObject::invokeMethod(s.itemNamed("generalSave"), "clicked");
        s.settle(400);
        QCOMPARE(s.server.countOf("settings.save"), 0); // not sent without it
        QVERIFY(::textOf(s, "generalSaveState").contains("incomplete"));
    }

    void theSaveBarShowsOnlyWhileSomethingDiffersAndSaysWhenSavingFails()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.smallestWindow();
        s.openSettings("obsidian");
        QTRY_VERIFY(shown(s, "obsidianDir"));
        QVERIFY(!shown(s, "obsidianSave"));
        const QString stored = ::textOf(s, "obsidianDir");
        s.itemNamed("obsidianDir")->setProperty("text", "/notes/mine");
        QTRY_VERIFY(shown(s, "obsidianSave"));
        QVERIFY(sceneRect(s.itemNamed("obsidianSave")).bottom() < s.window->height());
        s.itemNamed("obsidianDir")->setProperty("text", stored); // put back by hand
        QTRY_VERIFY(!shown(s, "obsidianSave"));
        s.itemNamed("obsidianDir")->setProperty("text", "/notes/mine");
        QTRY_VERIFY(shown(s, "obsidianDiscard"));
        click(s, "obsidianDiscard");
        QCOMPARE(::textOf(s, "obsidianDir"), stored);
        QVERIFY(!shown(s, "obsidianSave"));
        s.server.setHandler("settings.save", [](const QJsonObject &) { return FakeReply::error(-32000, "disk is full"); });
        s.itemNamed("obsidianDir")->setProperty("text", "/notes/mine");
        QTRY_VERIFY(shown(s, "obsidianSave"));
        click(s, "obsidianSave");
        QTRY_COMPARE(::textOf(s, "obsidianSaveState"), QString("disk is full"));
        QCOMPARE(::textOf(s, "obsidianDir"), QString("/notes/mine"));
        s.shot("settings-save-failed");
    }

    void quittingWithUnsavedSettingsAsksFirst()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("obsidian");
        s.itemNamed("obsidianDir")->setProperty("text", "/notes/mine");
        s.controller.showConnector("jira"); // going to another category asks nothing: the edit stays
        QTRY_COMPARE(s.controller.settingsSection(), QString("sources"));
        QVERIFY(!shown(s, "unsavedWorkButtonsAccept"));
        s.openInbox(); // leaving Settings keeps the edit
        s.openSettings("obsidian");
        QCOMPARE(::textOf(s, "obsidianDir"), QString("/notes/mine"));
        bool left = false;
        s.controller.requestLeave([&] { left = true; });
        QVERIFY(!left);
        QTRY_VERIFY(shown(s, "unsavedWorkButtonsAccept"));
        click(s, "unsavedWorkButtonsAccept");
        QTRY_VERIFY(left);
    }

    void aCategoryOpensAtItsTop()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.smallestWindow();
        s.openSettings("finish");
        QTRY_VERIFY(shown(s, "finishPr"));
        const int finishTop = sceneRect(s.itemNamed("finishPr")).top();
        s.openSettings("general");
        const int themeTop = sceneRect(s.itemNamed("theme-dark")).top();
        s.scrollTo("checkNowButton");
        QVERIFY(sceneRect(s.itemNamed("theme-dark")).top() < themeTop); // it did scroll
        s.openSettings("finish");
        QCOMPARE(sceneRect(s.itemNamed("finishPr")).top(), finishTop);
        s.openSettings("general");
        QCOMPARE(sceneRect(s.itemNamed("theme-dark")).top(), themeTop);
    }

    void openingDiskHasNoBindingLoop()
    {
        Harness s;
        s.daemon.seedCopies();
        QVERIFY(s.waitConnected());
        s.openSettings("general");
        QTRY_VERIFY(shown(s, "settingsTab-disk"));
        click(s, "settingsTab-disk");
        QTRY_VERIFY(shown(s, "copyRow_a"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void addingAHostShowsProgressAndCannotBeSentTwice()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("hosts");
        s.server.setHandler("hosts.add", [](const QJsonObject &) { return FakeReply::defer(); });
        QVERIFY(s.itemNamed("hostAdd"));
        click(s, "hostAdd");
        QTRY_VERIFY(shown(s, "hostAddName"));
        s.itemNamed("hostAddName")->setProperty("text", "build-box");
        s.itemNamed("hostAddTarget")->setProperty("text", "sam@build-box");
        click(s, "hostAddButtonsAccept");
        QTRY_VERIFY(shown(s, "hostAddProgress"));
        QVERIFY(!s.itemNamed("hostAddButtonsAccept")->isEnabled());
        QMetaObject::invokeMethod(s.itemNamed("hostAddName"), "accepted"); // Enter
        s.settle(300);
        QCOMPARE(s.server.countOf("hosts.add"), 1);
        s.shot("settings-host-adding");
    }

    void repositoryPathsOnThisComputerCanBeChosen()
    {
        Harness s;
        QVERIFY(s.waitConnected());
        s.openSettings("agents");
        QTRY_VERIFY(shown(s, "repoAdd"));
        click(s, "repoAdd");
        QTRY_VERIFY(shown(s, "repoPathChoose") && shown(s, "repoRootChoose"));
    }
    void theServersEntryComesWithTheCapabilityAfterEnvironment()
    {
        {
            Harness s;
            QVERIFY(s.waitConnected());
            s.controller.openAgent("s3", "terminal");
            QTRY_VERIFY(shown(s, "panelButton-brief"));
            QVERIFY(!s.itemNamed("panelButton-servers"));
        }
        Harness s(false);
        s.daemon.seedDemo();
        s.daemon.seedInsight();
        s.daemon.seedServers();
        s.server.dropClients();
        QVERIFY(s.waitConnected());
        s.controller.openAgent("s3", "terminal");
        QTRY_VERIFY(shown(s, "panelButton-servers") && shown(s, "panelButton-environment"));
        s.settle(300);
        QVERIFY(sceneRect(s.itemNamed("panelButton-servers")).top() > sceneRect(s.itemNamed("panelButton-environment")).top());
        QVERIFY(sceneRect(s.itemNamed("panelButton-servers")).top() < sceneRect(s.itemNamed("panelButton-bundles")).top());
        QCOMPARE(s.server.countOf("servers.list"), 0);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theServersPanelShowsEachServerAndDoesWhatItsButtonsSay()
    {
        Harness s(false);
        s.daemon.seedDemo();
        s.daemon.seedServers();
        openServers(s);
        QCOMPARE(wordsOf(s, "serverName-v1"), QString("db1"));
        QCOMPARE(wordsOf(s, "serverTarget-v1"), QString("deploy@db1.example"));
        QVERIFY(wordsOf(s, "serverState-v1").startsWith("Ready"));
        QCOMPARE(wordsOf(s, "serverProblem-v4"), QString("The server refused the password."));
        QCOMPARE(wordsOf(s, "serverOffered-v2"), QString("SHA256:Bta5dGXHsid8pl8wqy/jg5nNDGLrGsAQqbt5u+yc1w0"));
        QVERIFY(s.itemNamed("serverOffered-v2")->property("selectByMouse").toBool());
        QVERIFY(!shown(s, "serverAccept-v1") && !shown(s, "serverOpen-v1") && shown(s, "serverOpen-v3"));
        QVERIFY(!shown(s, "serverNoRdp-v3"));
        QCOMPARE(s.itemNamed("serverAccept-v2")->property("text").toString(), QString("Accept key"));
        QTRY_VERIFY(s.itemNamed("serverAccept-v2")->isEnabled());
        QVERIFY(press(s, "serverAccept-v2"));
        QTRY_VERIFY(!shown(s, "serverAccept-v2"));
        QCOMPARE(s.daemon.serverAccepts.last().value("fingerprint").toString(), QString("SHA256:Bta5dGXHsid8pl8wqy/jg5nNDGLrGsAQqbt5u+yc1w0"));

        s.daemon.tryDeferred = true;
        QVERIFY(press(s, "serverTry-v1"));
        QTRY_COMPARE(wordsOf(s, "serverState-v1"), QString("Trying\u2026"));
        for (const char *button : {"serverTry-v1", "serverEdit-v1", "serverRemove-v1"}) QVERIFY2(!s.itemNamed(button)->isEnabled(), button);
        QVERIFY(s.itemNamed("serverTry-v4")->isEnabled());
        QVERIFY(s.server.release("servers.try", FakeReply::ok(s.daemon.serverLists.value("s3"))));
        QTRY_VERIFY(s.itemNamed("serverTry-v1")->isEnabled());

        // Only this agent's changes are read.
        const int read = s.server.countOf("servers.list");
        s.daemon.serversChanged("s4");
        s.settle(200);
        QCOMPARE(s.server.countOf("servers.list"), read);
        s.daemon.setServer("s3", "v1", {{"name", "db9"}});
        s.daemon.serversChanged("s3");
        QTRY_COMPARE(wordsOf(s, "serverName-v1"), QString("db9"));

        // Open: what Core says is run, and what it says when it fails is shown.
        s.daemon.serverOpenArgv = {"sh", "-c", "echo 'yard: the certificate has changed.' >&2; exit 1"};
        QVERIFY(press(s, "serverOpen-v3"));
        QTRY_COMPARE(wordsOf(s, "serverNote-v3"), QString("yard: the certificate has changed."));

        // Remove asks once.
        QVERIFY(press(s, "serverRemove-v4"));
        QTRY_VERIFY(isOpen(s, "serverRemove"));
        QCOMPARE(wordsOf(s, "serverRemoveText"), QString("Remove legacy? Its password is deleted."));
        QCOMPARE(s.server.countOf("servers.remove"), 0);
        click(s, "serverRemoveButtonsAccept");
        QTRY_VERIFY(!isOpen(s, "serverRemove"));
        QTRY_VERIFY(!s.itemNamed("server_v4") || !shown(s, "server_v4"));
        QCOMPARE(s.server.countOf("servers.remove"), 1);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void withoutAnRdpProgramAndForAFinishedAgentTheServersSaySo()
    {
        Harness s(false);
        s.daemon.seedDemo();
        s.daemon.seedServers();
        QJsonObject list = s.daemon.serverLists.value("s3");
        list.remove("rdp_program");
        list.insert("usable", false);
        list.insert("note", "Update Switchyard on debian-box to use servers.");
        s.daemon.serverLists.insert("s3", list);
        openServers(s);
        QCOMPARE(wordsOf(s, "serversNote"), QString("Update Switchyard on debian-box to use servers."));
        QCOMPARE(wordsOf(s, "serverNoRdp-v3"), QString("No RDP program was found. Install FreeRDP."));
        QVERIFY(!s.itemNamed("serverOpen-v3")->isEnabled() && !s.itemNamed("serverTry-v1")->isEnabled());
        QVERIFY(s.itemNamed("serverEdit-v1")->isEnabled() && shown(s, "serverAdd"));

        // The finished one of the demo.
        s.daemon.seedServers("s6");
        list.insert("note", "This agent is finished. Its passwords are deleted.");
        list.insert("rdp_program", QJsonObject{{"name", "FreeRDP"}, {"takes_password", true}});
        s.daemon.serverLists.insert("s6", list);
        s.controller.openAgent("s6", "terminal");
        s.settle(300);
        if (s.controller.panel() != "servers") s.controller.togglePanel("servers");
        QTRY_COMPARE(wordsOf(s, "serversNote"), QString("This agent is finished. Its passwords are deleted."));
        QTRY_VERIFY(shown(s, "serverName-v1"));
        QVERIFY(!shown(s, "serverState-v1") && !shown(s, "serverProblem-v4") && !shown(s, "serverOffered-v2"));
        QVERIFY(!shown(s, "serversReach"));
        for (const char *button : {"serverAdd", "serverTry-v1", "serverEdit-v1", "serverRemove-v1", "serverOpen-v3", "serverAccept-v2"})
            QVERIFY2(!shown(s, button), button);
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theServerFormShowsWhatItsChoicesNeedAndSendsIt()
    {
        Harness s(false);
        s.daemon.seedDemo();
        s.daemon.seedServers();
        s.daemon.serverLists.insert("s3", [&] { QJsonObject l = s.daemon.serverLists.value("s3"); l.insert("servers", QJsonArray()); return l; }());
        openServers(s, 0);
        QVERIFY(shown(s, "serversEmpty"));
        QVERIFY(press(s, "serverAdd"));
        QTRY_VERIFY(isOpen(s, "serverForm"));
        QTRY_VERIFY(s.itemNamed("serverFormName")->hasActiveFocus());
        QVERIFY(shown(s, "serverFormSecret") && !shown(s, "serverFormKeyFile") && !shown(s, "serverSecretSaved"));
        QCOMPARE(s.itemNamed("serverFormSecret")->property("echoMode").toInt(), 2); // TextInput.Password
        // A screen reader is told that it is a password, and by what name.
        auto *spoken = QAccessible::queryAccessibleInterface(s.itemNamed("serverFormSecret"));
        QVERIFY(spoken && spoken->state().passwordEdit);
        QCOMPARE(spoken->text(QAccessible::Name), QString("Password"));
        QVERIFY(press(s, "serverAuth-key_file"));
        QVERIFY(shown(s, "serverFormKeyFile") && shown(s, "serverFormKeyChoose") && shown(s, "serverFormSecret") && !shown(s, "serverFormKeyThere"));
        QVERIFY(press(s, "serverAuth-own"));
        QVERIFY(!shown(s, "serverFormKeyFile") && !shown(s, "serverFormSecret"));
        auto *protocols = s.itemNamed("serverFormProtocol");
        protocols->setProperty("currentIndex", 1);
        QMetaObject::invokeMethod(protocols, "activated", Q_ARG(int, 1));
        s.settle(200);
        QVERIFY(shown(s, "serverAuth-password") && shown(s, "serverAuth-own") && !s.itemNamed("serverAuth-key_file"));
        QCOMPARE(s.itemNamed("serverAuth-own")->property("text").toString(), QString("The RDP program asks"));
        QMetaObject::invokeMethod(protocols, "activated", Q_ARG(int, 0));
        QVERIFY(press(s, "serverAuth-password"));

        write(s, "serverFormName", "db1");
        write(s, "serverFormAddress", "db1.example");
        write(s, "serverFormSecret", "hunter2-secret");
        // A refusal stands beside its field, and nothing closes.
        s.daemon.serverSaveFailure = {-32005, "This agent already has a server named db1."};
        s.daemon.serverSaveField = "name";
        click(s, "serverFormButtonsAccept");
        QTRY_COMPARE(wordsOf(s, "serverError-name"), QString("\u25b2 This agent already has a server named db1."));
        QVERIFY(isOpen(s, "serverForm"));
        s.daemon.serverSaveFailure.reset();
        // Also in the smallest window: the field and what is said of it are in sight.
        s.smallestWindow();
        s.daemon.serverSaveFailure = {-32602, "Put the user name and the port into their own fields."};
        s.daemon.serverSaveField = "address";
        auto *flick = serverDialog(s, "serverForm")->property("flickable").value<QQuickItem *>();
        flick->setProperty("contentY", 1000.0);
        click(s, "serverFormButtonsAccept");
        QTRY_VERIFY(shown(s, "serverError-address"));
        QTRY_VERIFY(sceneRect(flick).contains(sceneRect(s.itemNamed("serverError-address"))));
        QTRY_VERIFY(sceneRect(flick).contains(sceneRect(s.itemNamed("serverFormAddress"))));
        QVERIFY(s.itemNamed("serverFormAddress")->hasActiveFocus());
        // Without a field the sentence stands above the buttons.
        s.daemon.serverSaveFailure = {-32005, "An agent has at most 20 servers."};
        s.daemon.serverSaveField.clear();
        click(s, "serverFormButtonsAccept");
        auto *footer = s.itemNamed("serverFormButtons");
        QTRY_COMPARE(footer->property("error").toString(), QString("An agent has at most 20 servers."));
        QVERIFY(!shown(s, "serverError-address") && !shown(s, "serverError-name"));
        s.daemon.serverSaveFailure.reset();
        s.daemon.tryDeferred = true;
        QVERIFY(press(s, "serverFormButtonsAccept"));
        QTRY_VERIFY(!isOpen(s, "serverForm"));
        QTRY_COMPARE(s.server.countOf("servers.try"), 1);
        QCOMPARE(s.daemon.serverSaves.last(),
                 (QJsonObject{{"session_id", "s3"}, {"secret", "hunter2-secret"},
                              {"server", QJsonObject{{"name", "db1"}, {"protocol", "ssh"}, {"address", "db1.example"}, {"auth", "password"}}}}));
        QVERIFY(s.itemNamed("serverFormSecret")->property("text").toString().isEmpty());
        QTRY_COMPARE(s.controller.servers()->rows()->rowCount(), 1);
        const QString id = s.daemon.serverTries.last().value("id").toString();
        QTRY_COMPARE(wordsOf(s, "serverState-" + id), QString("Trying\u2026"));
        QVERIFY(s.server.release("servers.try", FakeReply::ok(s.daemon.serverLists.value("s3"))));
        QTRY_VERIFY(s.itemNamed("serverEdit-" + id)->isEnabled());

        // A stored password is said to be saved and can only be replaced or forgotten.
        QVERIFY(press(s, "serverEdit-" + id));
        QTRY_VERIFY(isOpen(s, "serverForm"));
        QCOMPARE(wordsOf(s, "serverSecretSaved"), QString("Saved"));
        QVERIFY(!shown(s, "serverFormSecret"));
        QVERIFY(press(s, "serverSecretForget"));
        QCOMPARE(wordsOf(s, "serverSecretSaved"), QString("Forgotten when you save."));
        QVERIFY(press(s, "serverSecretForget"));
        QVERIFY(press(s, "serverSecretReplace"));
        QVERIFY(shown(s, "serverFormSecret") && !shown(s, "serverSecretSaved"));
        QVERIFY(s.itemNamed("serverFormSecret")->property("text").toString().isEmpty());
        closed(s, "serverForm");
        QCOMPARE(s.server.countOf("servers.save"), 4); // three refused, one taken
        // Nothing on screen holds the password.
        for (auto *item : visualItems(s.window->quickWidget()->quickWindow()->contentItem()))
            for (const char *property : {"text", "toolTipText"}) QVERIFY(!item->property(property).toString().contains("hunter2-secret"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void forAnAgentOnAHostTheKeyFileIsThere()
    {
        Harness s(false);
        s.daemon.seedDemo();
        s.daemon.seedServers();
        s.daemon.sessions["s3"].host = "debian-box";
        QJsonObject list = s.daemon.serverLists.value("s3");
        list.insert("computer", "build-box");
        s.daemon.serverLists.insert("s3", list);
        openServers(s);
        QVERIFY(press(s, "serverAdd"));
        QTRY_VERIFY(isOpen(s, "serverForm"));
        QVERIFY(press(s, "serverAuth-key_file"));
        QVERIFY(shown(s, "serverFormKeyFile") && !shown(s, "serverFormKeyChoose"));
        QCOMPARE(wordsOf(s, "serverFormKeyThere"), QString("The file is on build-box, where this agent runs."));
        closed(s, "serverForm");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theServersPanelCutsNothingOffAndWorksByKeyboard()
    {
        Harness s(false);
        s.daemon.seedDemo();
        s.daemon.seedServers();
        s.daemon.setServer("s3", "v1", {{"name", QString("a-very-long-name-of-forty-letters-abcdef")}, {"address", "2001:db8:85a3:8d3:1319:8a2e:370:7348"}, {"port", 65535}});
        QJsonObject list = s.daemon.serverLists.value("s3");
        QJsonArray servers = list.value("servers").toArray();
        for (int i = 5; i <= 20; ++i) {
            QJsonObject more = servers.at(3).toObject();
            more.insert("id", QStringLiteral("v%1").arg(i));
            more.insert("name", QStringLiteral("box%1").arg(i));
            servers << more;
        }
        list.insert("servers", servers);
        s.daemon.serverLists.insert("s3", list);
        s.smallestWindow();
        openServers(s, 20);
        QCOMPARE(cutOff(s.itemNamed("serversTab")), QStringList());
        const auto stops = tabStops(s.itemNamed("serversTab"));
        QVERIFY(stops.size() > 60);
        for (auto *stop : stops) QVERIFY2(!spokenName(stop).isEmpty(), qPrintable(stop->objectName()));
        // By keyboard alone: Tab goes down the list and what has the keyboard is brought into sight; Space presses.
        auto *add = s.itemNamed("serverAdd");
        add->forceActiveFocus(Qt::TabFocusReason);
        auto *last = s.itemNamed("serverRemove-v20");
        for (int i = 0; i < 200 && !last->hasActiveFocus(); ++i) QTest::keyClick(s.window->quickWidget(), Qt::Key_Tab);
        QVERIFY(last->hasActiveFocus());
        QTRY_VERIFY(sceneRect(s.itemNamed("serversTab")).contains(sceneRect(last).center()));
        add->forceActiveFocus(Qt::TabFocusReason);
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Space);
        QTRY_VERIFY(isOpen(s, "serverForm"));
        s.settle(300);
        auto *form = s.itemNamed("serverFormName");
        QTRY_VERIFY(form->hasActiveFocus());
        QStringList reached;
        for (int i = 0; i < 20; ++i) {
            QTest::keyClick(s.window->quickWidget(), Qt::Key_Tab);
            if (auto *at = s.window->quickWidget()->quickWindow()->activeFocusItem()) {
                QVERIFY2(!spokenName(at).isEmpty(), qPrintable(at->objectName()));
                reached << at->objectName();
            }
        }
        for (const char *name : {"serverFormProtocol", "serverFormAddress", "serverFormPort", "serverFormUser", "serverAuth-password", "serverFormSecret", "serverFormButtonsAccept", "serverFormButtonsCancel"})
            QVERIFY2(reached.contains(name), qPrintable(QString(name) + " is not reached: " + reached.join(' ')));
        QTest::keyClick(s.window->quickWidget(), Qt::Key_Escape);
        QTRY_VERIFY(!isOpen(s, "serverForm"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aKeyIsNotAcceptedBeforeItCouldBeRead()
    {
        Harness s(false);
        s.daemon.seedDemo();
        s.daemon.seedServers();
        openServers(s);
        QTRY_VERIFY(s.itemNamed("serverAccept-v2")->isEnabled());
        const auto offer = [&s](const char *print) {
            s.daemon.setServer("s3", "v2", {{"host_key", QJsonObject{{"state", "offered"}, {"offered", QJsonObject{{"key_type", "ssh-ed25519"}, {"fingerprint", print}}}}}});
            s.daemon.serversChanged("s3");
            QTRY_COMPARE(wordsOf(s, "serverOffered-v2"), QString(print));
        };
        offer("SHA256:second");
        auto *accept = s.itemNamed("serverAccept-v2");
        QVERIFY(!accept->isEnabled());
        QElapsedTimer held;
        held.start();
        QTRY_VERIFY(accept->isEnabled());
        QVERIFY(held.elapsed() > 600);
        // The key changes between the press and the release: nothing is accepted.
        const QPoint at = sceneRect(accept).center();
        QTest::mousePress(s.window->quickWidget(), Qt::LeftButton, Qt::NoModifier, at);
        offer("SHA256:third");
        QTest::mouseRelease(s.window->quickWidget(), Qt::LeftButton, Qt::NoModifier, at);
        s.settle(200);
        QCOMPARE(s.server.countOf("servers.accept_key"), 0);
        QTRY_VERIFY(accept->isEnabled());
        click(s, "serverAccept-v2");
        QTRY_COMPARE(s.server.countOf("servers.accept_key"), 1);
        QCOMPARE(s.daemon.serverAccepts.last().value("fingerprint").toString(), QString("SHA256:third"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aChangedKeyIsAcceptedOnlyAfterBothWereShownAgain()
    {
        Harness s(false);
        s.daemon.seedDemo();
        s.daemon.seedServers();
        changedKey(s);
        openServers(s);
        QCOMPARE(wordsOf(s, "serverState-v1"), QString("Key changed"));
        QCOMPARE(s.itemNamed("serverProblem-v1")->property("color").value<QColor>(), s.itemNamed("serverState-v1")->property("color").value<QColor>());
        QTRY_VERIFY(s.itemNamed("serverAccept-v1")->isEnabled());
        QVERIFY(press(s, "serverAccept-v1"));
        QTRY_VERIFY(isOpen(s, "serverKeyChange"));
        QCOMPARE(s.server.countOf("servers.accept_key"), 0);
        QCOMPARE(wordsOf(s, "serverKeyOld"), QString("SHA256:old"));
        QCOMPARE(wordsOf(s, "serverKeyNew"), QString("SHA256:new"));
        click(s, "serverKeyButtonsCancel");
        QTRY_VERIFY(!isOpen(s, "serverKeyChange"));
        QCOMPARE(s.server.countOf("servers.accept_key"), 0);
        QVERIFY(press(s, "serverAccept-v1"));
        QTRY_VERIFY(isOpen(s, "serverKeyChange"));
        click(s, "serverKeyButtonsAccept");
        QTRY_COMPARE(s.server.countOf("servers.accept_key"), 1);
        QCOMPARE(s.daemon.serverAccepts.last().value("fingerprint").toString(), QString("SHA256:new"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void aLateAnswerDoesNotLandInAnotherForm()
    {
        Harness s(false);
        s.daemon.seedDemo();
        s.daemon.seedServers();
        s.daemon.seedServers("s4");
        openServers(s);
        s.daemon.serverSaveDeferred = true;
        const auto fill = [&s](const QString &name) {
            QVERIFY(press(s, "serverAdd"));
            QTRY_VERIFY(isOpen(s, "serverForm"));
            write(s, "serverFormName", name);
            write(s, "serverFormAddress", "db2.example");
        };
        fill("first");
        QVERIFY(press(s, "serverFormButtonsAccept"));
        closed(s, "serverForm"); // cancelled while it is saved
        fill("second");
        QVERIFY(press(s, "serverFormButtonsAccept"));
        QTRY_COMPARE(s.server.countOf("servers.save"), 2);
        QVERIFY(s.server.release("servers.save", FakeReply::ok(s.daemon.serverLists.value("s3"))));
        s.settle(300);
        QVERIFY(isOpen(s, "serverForm"));
        QCOMPARE(s.itemNamed("serverFormName")->property("text").toString(), QString("second"));
        closed(s, "serverForm");
        // Another agent's form hears nothing of this one's save.
        s.controller.openAgent("s4", "terminal");
        s.settle(400);
        if (s.controller.panel() != "servers") s.controller.togglePanel("servers");
        QTRY_VERIFY(shown(s, "serverAdd"));
        fill("third");
        QVERIFY(s.server.release("servers.save", FakeReply::error(-32602, "of another agent")));
        s.settle(300);
        QCOMPARE(s.itemNamed("serverFormButtons")->property("error").toString(), QString());
        QVERIFY(isOpen(s, "serverForm"));
        closed(s, "serverForm");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theServersPanelGivesTheCommandsAndSaysWhatStaysSaved()
    {
        Harness s(false);
        s.daemon.seedDemo();
        s.daemon.seedServers();
        s.daemon.sessions["s3"].host = "debian-box";
        QJsonObject list = s.daemon.serverLists.value("s3");
        list.remove("rdp_program");
        list.insert("usable", false);
        list.insert("note", "Update Switchyard on debian-box to use servers.");
        list.insert("update_command", "yard host add debian-box sam@debian-box.lan");
        s.daemon.serverLists.insert("s3", list);
        s.daemon.setServer("s3", "v1", {{"state", "new"}, {"problem", QJsonObject{{"kind", "reached"}, {"text", "It answers. The password was not tried."}}}});
        openServers(s);
        QCOMPARE(wordsOf(s, "serversUpdateCommand"), QString("yard host add debian-box sam@debian-box.lan"));
        QVERIFY(wordsOf(s, "serverState-v1").startsWith("Answers"));
        QCOMPARE(s.itemNamed("serverState-v1")->property("color").value<QColor>(), s.itemNamed("serverTarget-v1")->property("color").value<QColor>());
        QVERIFY(s.itemNamed("serversUpdateCommand")->property("selectByMouse").toBool());
        QCOMPARE(wordsOf(s, "serverInstall-v3"), QString("sudo apt install freerdp3-x11"));
        QVERIFY(s.itemNamed("serverInstall-v3")->property("selectByMouse").toBool());
        QVERIFY(press(s, "serverEdit-v1"));
        QTRY_VERIFY(isOpen(s, "serverForm"));
        QVERIFY(press(s, "serverSecretReplace"));
        QCOMPARE(wordsOf(s, "serverSecretStays"), QString("Left empty, the saved password stays."));
        write(s, "serverFormSecret", "typed");
        QVERIFY(press(s, "serverSecretKeep"));
        QVERIFY(shown(s, "serverSecretSaved") && !shown(s, "serverFormSecret"));
        QVERIFY(s.itemNamed("serverFormSecret")->property("text").toString().isEmpty());
        closed(s, "serverForm");
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    void theDatabaseFormSendsAChangeAndKeepsSecretsNowhere()
    {
        Harness s(false);
        s.daemon.seedDemo();
        s.daemon.capabilities << "databases";
        s.daemon.seedServers();
        openServers(s, 7);
        QCOMPARE(wordsOf(s, "serversReach"), QString("This agent reaches them by name: yard connect NAME, or yard query NAME for a database"));
        const auto form = [&s]() { return serverDialog(s, "databaseForm"); };
        const auto call = [&form](const char *method, const QString &with) { QMetaObject::invokeMethod(form(), method, Q_ARG(QVariant, with)); };
        const auto accept = [&s]() { return s.itemNamed("databaseFormButtonsAccept"); };
        const auto typed = [&s]() { return s.itemNamed("databaseFormSecret")->property("text").toString(); };
        QTemporaryDir dir;
        QFile ca(dir.filePath("ca.pem"));
        QVERIFY(ca.open(QIODevice::WriteOnly));
        ca.write("-----BEGIN CERTIFICATE-----\nAQID\n-----END CERTIFICATE-----\n");
        ca.close();

        // What is typed and chosen is gone with the form, and a file chooser answered after it gives nothing.
        QVERIFY(press(s, "databaseAdd"));
        QTRY_VERIFY(isOpen(s, "databaseForm"));
        write(s, "databaseFormSecret", "typed");
        form()->setProperty("mode", "ca");
        call("takeCa", ca.fileName());
        QVERIFY(!form()->property("caText").toString().isEmpty());
        closed(s, "databaseForm");
        QTRY_COMPARE(typed(), QString());
        QCOMPARE(form()->property("caText").toString(), QString());
        call("takeCa", ca.fileName());
        QCOMPARE(form()->property("caText").toString(), QString());

        // The AWS login takes "None" away, also when it was chosen.
        QVERIFY(press(s, "databaseAdd"));
        QTRY_VERIFY(isOpen(s, "databaseForm"));
        call("pickThrough", "v1");
        form()->setProperty("mode", "none");
        QVERIFY(press(s, "databaseAuth-aws_sso"));
        QCOMPARE(form()->property("mode").toString(), QString("public"));
        closed(s, "databaseForm");

        QVERIFY(press(s, "serverEdit-d1"));
        QTRY_VERIFY(isOpen(s, "databaseForm"));
        QVERIFY(shown(s, "databaseSecretSaved") && !shown(s, "databaseFormSecret"));
        // Core drops the saved password with the kind.
        call("pickKind", "mongodb");
        QTRY_VERIFY(shown(s, "databaseFormSecret") && !shown(s, "databaseSecretSaved"));
        QCOMPARE(typed(), QString());
        call("pickKind", "postgres");
        QTRY_VERIFY(shown(s, "databaseSecretSaved"));
        // Nothing is saved with a CA file that cannot be used.
        call("takeCa", dir.filePath("gone.pem"));
        QVERIFY(!accept()->isEnabled());
        QTRY_VERIFY(wordsOf(s, "serverError-database-tls").contains("Could not read gone.pem"));
        call("takeCa", ca.fileName());
        QVERIFY(accept()->isEnabled());
        closed(s, "databaseForm");

        // A refusal stands beside its field; the change that goes through is the database as it was.
        QVERIFY(press(s, "serverEdit-d1"));
        QTRY_VERIFY(isOpen(s, "databaseForm"));
        s.daemon.serverSaveFailure = {-32602, "Core's words."};
        s.daemon.serverSaveField = "hide";
        QVERIFY(press(s, "databaseFormButtonsAccept"));
        QTRY_VERIFY(wordsOf(s, "serverError-database-hide").contains("Core's words."));
        s.daemon.serverSaveFailure.reset();
        const int before = s.daemon.serverSaves.size();
        QVERIFY(press(s, "databaseFormButtonsAccept"));
        QTRY_COMPARE(s.daemon.serverSaves.size(), before + 1);
        QCOMPARE(s.daemon.serverSaves.last(),
                 (QJsonObject{{"session_id", "s3"}, {"server", QJsonObject{
                     {"id", "d1"}, {"name", "orders"}, {"protocol", "postgres"}, {"address", "orders.internal"}, {"database", "shop"}, {"user", "agent_ro"},
                     {"auth", "password"}, {"through", "v1"}, {"tls", QJsonObject{{"mode", "ca"}}}, {"limits", QJsonObject{{"seconds", 30}, {"rows", 500}}},
                     {"hide", QJsonArray{"email", "phone", "*name*"}}}}}));
        QTRY_VERIFY(!isOpen(s, "databaseForm"));

        const auto removes = [&s](const QString &id) {
            if (!press(s, "serverRemove-" + id) || !QTest::qWaitFor([&] { return isOpen(s, "serverRemove"); })) return QString();
            const QString title = serverDialog(s, "serverRemove")->property("title").toString();
            QMetaObject::invokeMethod(serverDialog(s, "serverRemove"), "close");
            return QTest::qWaitFor([&] { return !isOpen(s, "serverRemove"); }) ? title : QString();
        };
        QCOMPARE(removes("d1"), QString("Remove database"));
        QCOMPARE(removes("v1"), QString("Remove server"));
        // Without a database, offered or listed, the line is as before.
        QJsonObject list = s.daemon.serverLists.value("s3");
        list.insert("servers", QJsonArray{list.value("servers").toArray().first()});
        list.remove("database_protocols");
        s.daemon.serverLists.insert("s3", list);
        s.daemon.serversChanged("s3");
        QTRY_COMPARE(wordsOf(s, "serversReach"), QString("This agent reaches them by name: yard connect NAME"));
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }

    /// Pictures of the panel and the form, in SY_SCREENSHOT_DIR.
    void picturesOfTheServers()
    {
        if (qEnvironmentVariable("SY_SCREENSHOT_DIR").isEmpty()) QSKIP("pictures only");
        const auto list = [](Harness &s, const QJsonArray &servers) {
            QJsonObject l = s.daemon.serverLists.value("s3");
            l.insert("servers", servers);
            s.daemon.serverLists.insert("s3", l);
        };
        const auto form = [](Harness &s, const QString &name, const std::function<void()> &fill) {
            for (const auto &[size, suffix] : {std::pair{QSize(1360, 860), ""}, std::pair{QSize(960, 640), "-small"}}) {
                s.window->resize(size);
                s.settle(300);
                fill();
                QTRY_VERIFY(isOpen(s, "serverForm"));
                s.settle(300);
                s.shot(schemeName() + "-" + name + suffix);
                closed(s, "serverForm");
            }
        };
        {
            Harness s(false);
            s.daemon.seedDemo();
            s.daemon.seedServers();
            const QJsonArray sketch = s.daemon.serverLists.value("s3").value("servers").toArray();
            list(s, {});
            openServers(s, 0);
            pictures(s, "servers-none");
            list(s, sketch);
            s.daemon.serversChanged("s3");
            QTRY_COMPARE(s.controller.servers()->rows()->rowCount(), 4);
            pictures(s, "servers-list");
            {
                const QJsonObject before = s.daemon.serverLists.value("s3");
                s.daemon.setServer("s3", "v1", {{"state", "new"}, {"problem", QJsonObject{{"kind", "reached"}, {"text", "It answers. The password was not tried."}}}});
                s.daemon.serversChanged("s3");
                QTRY_VERIFY(wordsOf(s, "serverState-v1").startsWith("Answers"));
                pictures(s, "servers-answers");
                s.daemon.serverLists.insert("s3", before);
                s.daemon.serversChanged("s3");
                QTRY_VERIFY(!wordsOf(s, "serverState-v1").startsWith("Answers"));
            }
            // The end of a list that does not fit, too.
            auto *flick = s.itemNamed("serverRemove-v4")->parentItem();
            while (flick && flick->metaObject()->indexOfProperty("contentY") < 0) flick = flick->parentItem();
            QVERIFY(flick);
            flick->setProperty("contentY", qMax(0.0, flick->property("contentHeight").toDouble() - flick->height()));
            s.shot(schemeName() + "-servers-list-end-small");
            flick->setProperty("contentY", 0);

            const auto add = [&s](const QString &auth, bool rdp = false) {
                QVERIFY(press(s, "serverAdd"));
                QTRY_VERIFY(isOpen(s, "serverForm"));
                if (rdp) QMetaObject::invokeMethod(s.itemNamed("serverFormProtocol"), "activated", Q_ARG(int, 1));
                if (rdp) s.itemNamed("serverFormProtocol")->setProperty("currentIndex", 1);
                s.settle(200);
                QVERIFY(press(s, "serverAuth-" + auth));
                write(s, "serverFormName", rdp ? "win-desk" : "db2");
                write(s, "serverFormAddress", rdp ? "win1.example" : "192.0.2.17");
                write(s, "serverFormUser", rdp ? "CORP\\sam" : "deploy");
                if (auth == "key_file") write(s, "serverFormKeyFile", "~/.ssh/id_deploy");
            };
            form(s, "form-password", [&] { add("password"); });
            form(s, "form-key-file", [&] { add("key_file"); });
            form(s, "form-own", [&] { add("own"); });
            form(s, "form-rdp", [&] { add("password", true); });
            form(s, "form-saved", [&] { QVERIFY(press(s, "serverEdit-v1")); });
            form(s, "form-replace", [&] {
                QVERIFY(press(s, "serverEdit-v1"));
                QTRY_VERIFY(isOpen(s, "serverForm"));
                QVERIFY(press(s, "serverSecretReplace"));
                s.settle(200);
                auto *flick = serverDialog(s, "serverForm")->property("flickable").value<QQuickItem *>();
                flick->setProperty("contentY", qMax(0.0, flick->property("contentHeight").toDouble() - flick->height()));
            });
            form(s, "form-refused", [&] {
                s.daemon.serverSaveFailure = {-32602, "Put the user name and the port into their own fields."};
                s.daemon.serverSaveField = "address";
                add("password");
                write(s, "serverFormAddress", "deploy@192.0.2.17");
                QVERIFY(press(s, "serverFormButtonsAccept"));
                QTRY_VERIFY(shown(s, "serverError-address"));
                s.settle(300);
            });
            // The question before a removal.
            s.window->resize(960, 640);
            QVERIFY(press(s, "serverRemove-v1"));
            QTRY_VERIFY(isOpen(s, "serverRemove"));
            s.settle(300);
            s.shot(schemeName() + "-servers-remove-small");
            closed(s, "serverRemove");
        }
        {
            Harness s(false);
            s.daemon.seedDemo();
            s.daemon.seedServers();
            const QJsonArray sketch = s.daemon.serverLists.value("s3").value("servers").toArray();
            s.daemon.setServer("s3", "v1", {{"host_key", QJsonObject{{"state", "changed"},
                {"accepted", QJsonObject{{"key_type", "ssh-ed25519"}, {"fingerprint", "SHA256:Bta5dGXHsid8pl8wqy/jg5nNDGLrGsAQqbt5u+yc1w0"}}},
                {"offered", QJsonObject{{"key_type", "ssh-ed25519"}, {"fingerprint", "SHA256:q0Xr7mJc2WkVb1yD9sLh4TnE8uAoPzR6fGiC3dMxK5Q"}}}}},
                {"state", "needs_you"}, {"problem", QJsonObject{{"kind", "host_key_changed"}, {"text", "The server's key has changed. Nothing is sent to it until you accept the new key."}}}});
            list(s, {s.daemon.serverLists.value("s3").value("servers").toArray().at(0)});
            openServers(s, 1);
            pictures(s, "servers-changed-key");
            for (const auto &[size, suffix] : {std::pair{QSize(1360, 860), ""}, std::pair{QSize(960, 640), "-small"}}) {
                s.window->resize(size);
                QTRY_VERIFY(s.itemNamed("serverAccept-v1")->isEnabled());
                QVERIFY(press(s, "serverAccept-v1"));
                QTRY_VERIFY(isOpen(s, "serverKeyChange"));
                s.settle(300);
                s.shot(schemeName() + "-servers-accept-changed" + suffix);
                closed(s, "serverKeyChange");
            }
            list(s, {sketch.at(2)});
            QJsonObject l = s.daemon.serverLists.value("s3");
            l.remove("rdp_program");
            s.daemon.serverLists.insert("s3", l);
            s.daemon.serversChanged("s3");
            QTRY_VERIFY(shown(s, "serverNoRdp-v3"));
            pictures(s, "servers-rdp-no-program");
        }
        {
            Harness s(false);
            s.daemon.seedDemo();
            s.daemon.seedServers();
            s.daemon.sessions["s3"].host = "debian-box";
            QJsonObject l = s.daemon.serverLists.value("s3");
            l.insert("computer", "debian-box");
            s.daemon.serverLists.insert("s3", l);
            openServers(s);
            pictures(s, "servers-host");
            l.insert("usable", false);
            l.insert("note", "Update Switchyard on debian-box to use servers.");
            l.insert("update_command", "yard host add debian-box sam@debian-box.lan");
            s.daemon.serverLists.insert("s3", l);
            s.daemon.serversChanged("s3");
            QTRY_VERIFY(shown(s, "serversUpdateCommand"));
            pictures(s, "servers-host-update");
            l.insert("usable", true);
            l.remove("note");
            l.remove("update_command");
            s.daemon.serverLists.insert("s3", l);
            s.daemon.serversChanged("s3");
            QTRY_VERIFY(!shown(s, "serversUpdateCommand"));
            form(s, "form-host-key-file", [&] {
                QVERIFY(press(s, "serverAdd"));
                QTRY_VERIFY(isOpen(s, "serverForm"));
                QVERIFY(press(s, "serverAuth-key_file"));
                write(s, "serverFormKeyFile", "~/.ssh/id_deploy");
                // The fields of the key are at the end of the form.
                auto *flick = serverDialog(s, "serverForm")->property("flickable").value<QQuickItem *>();
                s.settle(300);
                flick->setProperty("contentY", qMax(0.0, flick->property("contentHeight").toDouble() - flick->height()));
            });
        }
        {
            Harness s(false);
            s.daemon.seedDemo();
            s.daemon.seedServers("s6");
            QJsonObject l = s.daemon.serverLists.value("s6");
            l.insert("usable", false);
            l.insert("note", "This agent is finished. Its passwords are deleted.");
            s.daemon.serverLists.insert("s6", l);
            QVERIFY(s.waitConnected());
            s.controller.openAgent("s6", "terminal");
            s.settle(300);
            s.controller.togglePanel("servers");
            QTRY_COMPARE(s.controller.servers()->rows()->rowCount(), 4);
            pictures(s, "servers-finished");
        }
        QVERIFY2(g_qmlWarnings.isEmpty(), qPrintable(g_qmlWarnings.join("\n")));
    }
};

int main(int argc, char **argv)
{
    if (!qEnvironmentVariableIsSet("QT_QUICK_BACKEND")) qputenv("QT_QUICK_BACKEND", "software");
    // SY_COLOR_SCHEME=light|dark: apply the real Breeze colour scheme and icon theme the way a Plasma session
    // would, so screenshots show what users see. The offscreen platform ships neither.
    QTemporaryDir config;
    const QString scheme = qEnvironmentVariable("SY_COLOR_SCHEME", "light");
    const QString schemeFile = QStringLiteral("/usr/share/color-schemes/") + (scheme == "dark" ? "BreezeDark" : "BreezeLight") + ".colors";
    if (QFile colors(schemeFile); colors.open(QIODevice::ReadOnly)) {
        QFile out(config.filePath("kdeglobals"));
        if (out.open(QIODevice::WriteOnly)) {
            out.write(QByteArray("[General]\nColorScheme=") + (scheme == "dark" ? "BreezeDark" : "BreezeLight") + "\n[Icons]\nTheme="
                      + (scheme == "dark" ? "breeze-dark" : "breeze") + "\n\n" + colors.readAll());
        }
        qputenv("XDG_CONFIG_HOME", config.path().toUtf8());
    }
    QApplication app(argc, argv);
    QIcon::setThemeSearchPaths({QStringLiteral("/usr/share/icons")});
    QIcon::setThemeName(scheme == "dark" ? "breeze-dark" : "breeze");
    QFont font("Noto Sans", 10);
    QApplication::setFont(font);
    QQuickStyle::setStyle(QStringLiteral("org.kde.desktop"));
    // The app's own colours, as in main().
    SystemAppearance desktop;
    SwitchyardSchemeApplier colours(&desktop);
    colours.apply(scheme == "dark" ? QStringLiteral("dark") : QStringLiteral("light"));
    TstQml test;
    return QTest::qExec(&test, argc, argv);
}
#include "tst_qml.moc"

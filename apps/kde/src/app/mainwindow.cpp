#include "mainwindow.h"

#include <KNotification>
#include <KNotificationReplyAction>
#include <KWindowSystem>
#include "models/noticeplan.h"
#include "models/question.h"
#include "terminalslot.h"
#include <QAction>
#include <QCloseEvent>
#include <QElapsedTimer>
#include <QMouseEvent>
#include <QEventLoop>
#include <QGuiApplication>
#include <QKeyEvent>
#include <utility>
#include <algorithm>
#include <QMenu>
#include <QQmlContext>
#include <QQuickItem>
#include <QQuickWindow>
#include <QTimer>
#include <QApplication>
#include <QFileInfo>
#include <QProcess>
#include <QDBusConnection>
#include <QDBusConnectionInterface>

MainWindow::MainWindow(AppController *controller, QWidget *parent)
    : QMainWindow(parent), m_controller(controller), m_arguments(QCoreApplication::arguments().mid(1))
{
    m_launcher = [](const QString &exe, const QStringList &arguments) { return QProcess::startDetached(exe, arguments); };
    m_quitter = [] { QApplication::quit(); };
    m_sessionEnding = [] { return qGuiApp && qGuiApp->isSavingSession(); };
    // A tray exists when something answers for org.kde.StatusNotifierWatcher on the session bus (Plasma does).
    m_trayAvailable = [] {
        const auto bus = QDBusConnection::sessionBus();
        return bus.isConnected() && bus.interface() && bus.interface()->isServiceRegistered(QStringLiteral("org.kde.StatusNotifierWatcher"));
    };
    setWindowTitle(QStringLiteral("Switchyard"));
    setWindowIcon(QIcon::fromTheme(QStringLiteral("com.rcsslabs.switchyard"), QIcon(QStringLiteral(":/icons/switchyard.svg"))));
    resize(1360, 860);
    if (const auto *view = controller->viewState(); view && !view->windowGeometry().isEmpty()) restoreGeometry(view->windowGeometry());
    m_geometryTimer.setSingleShot(true);
    m_geometryTimer.setInterval(500);
    connect(&m_geometryTimer, &QTimer::timeout, this, &MainWindow::saveGeometryNow);

    m_central = new QWidget(this);
    setCentralWidget(m_central);
    m_quick = new QQuickWidget(m_central);
    m_quick->setResizeMode(QQuickWidget::SizeRootObjectToView);
    m_host = new TerminalHost(m_central);
    m_host->hide();
    m_bridge = new TerminalBridge(controller, m_host, this);
    m_bridge->setScene(m_quick);
    TerminalSlot::setBridge(m_bridge);

    // A question asked in a window hidden in the tray is never seen. Connected before the screens are loaded,
    // so the window is up when the dialog opens.
    connect(controller, &AppController::leaveAsked, this, &MainWindow::showMainWindow);
    connect(controller, &AppController::quitAsked, this, &MainWindow::showMainWindow);
    m_quick->rootContext()->setContextProperty(QStringLiteral("app"), controller);
    m_quick->rootContext()->setContextProperty(QStringLiteral("terminals"), m_bridge);
    m_quick->setSource(QUrl(QStringLiteral("qrc:/qt/qml/Switchyard/Main.qml")));
    m_quick->setClearColor(palette().window().color());

    qApp->installEventFilter(this);
    // A popup that opens, moves or goes draws a frame. Queued: the frame is finished first.
    connect(m_quick->quickWindow(), &QQuickWindow::beforeSynchronizing, this, &MainWindow::uncoverPopups, Qt::QueuedConnection);
    connect(m_bridge, &TerminalBridge::slotChanged, this, [this](const QRect &rect, bool visible, int covered, int coveredTop) {
        m_slotRect = rect;
        m_slotVisible = visible;
        m_slotCovered = covered;
        m_slotCoveredTop = coveredTop;
        placeTerminal();
    });

    m_tray = new KStatusNotifierItem(QStringLiteral("switchyard"), this);
    m_tray->setCategory(KStatusNotifierItem::ApplicationStatus);
    m_tray->setIconByName(QStringLiteral("com.rcsslabs.switchyard"));
    m_tray->setTitle(QStringLiteral("Switchyard"));
    m_trayMenu = new QMenu(this);
    m_tray->setContextMenu(m_trayMenu);
    // Without this the item adds its own Quit when the menu opens, which skips asking and stopping the agents.
    m_tray->setStandardActionsEnabled(false);
    // What a click does is decided here. Left to itself the item would also act, on a window it may have taken over.
    m_tray->setAssociatedWindow(nullptr);
    connect(m_tray, &KStatusNotifierItem::activateRequested, this, &MainWindow::toggleFromTray);
    connect(controller, &AppController::countsChanged, this, &MainWindow::updateTray);
    connect(controller, &AppController::connectionStateChanged, this, &MainWindow::updateTray);
    connect(controller, &AppController::notify, this, &MainWindow::showNotification);
    connect(controller, &AppController::countsChanged, this, &MainWindow::withdrawNotices);
    connect(controller, &AppController::agentRemoved, this, &MainWindow::withdrawNotices);
    m_noticeClock.start();
    connect(controller, &AppController::selectedAgentChanged, this, [this] {
        // Also said for news about the open agent: only opening it counts, and only where the owner sees it.
        const QString now = m_controller->selectedAgentId();
        if (std::exchange(m_selectedBefore, now) != now && isActiveWindow()) withdrawSeen(now);
    });
    connect(controller, &AppController::updateChanged, this, &MainWindow::rebuildTrayMenu);
    connect(controller, &AppController::relaunchRequested, this, &MainWindow::relaunch);
    connect(controller->hold(), &sy::Hold::changed, this, &MainWindow::rebuildTrayMenu);
    m_restoreJump.setSingleShot(true);
    m_restoreJump.setInterval(50); // after the terminal is on screen again: it hides while the field is open
    connect(&m_restoreJump, &QTimer::timeout, this, [this] {
        const QPointer<QWidget> before = std::exchange(m_beforeJump, nullptr);
        if (before && before->isVisible()) before->setFocus();
    });
    // The dropdown takes the keyboard in QML; opened without a click (a notification, the Plan page), Konsole still has it.
    connect(controller->question(), &sy::QuestionsController::openChanged, this, [this] {
        if (m_controller->question()->open()) m_quick->setFocus();
    });
    connect(controller, &AppController::jumpRequested, this, [this] {
        m_restoreJump.stop(); // the keyboard stays with the field; where it was before is still to be given back
        QWidget *focus = QApplication::focusWidget();
        if (focus && focus != m_quick) m_beforeJump = focus;
        m_quick->setFocus();
    });
    connect(controller, &AppController::jumpFinished, this, [this](bool restore) {
        if (restore && m_beforeJump) m_restoreJump.start();
        else m_beforeJump = nullptr;
    });
    connect(controller->pulls(), &sy::PullsController::opened, this, [this](const QString &opened) {
        withdrawPullNotices([&](const QString &id, const QString &) { return id == opened; });
    });
    connect(controller->pulls(), &sy::PullsController::viewChanged, this, [this](const QString &changed) {
        withdrawPullNotices([&](const QString &id, const QString &kind) { return id == changed && !m_controller->pulls()->stillTrue(id, kind); });
    });
    // Every other way out, a window hidden in the tray when the desktop ends the session included.
    connect(qApp, &QCoreApplication::aboutToQuit, this, &MainWindow::closeNotices);
    // A place from the desktop's search waits for the lists it needs. Queued: looked at when the reply that brought a
    // list has been dealt with, the restored view included, which would otherwise take the screen back.
    const auto look = [this] { QMetaObject::invokeMethod(this, &MainWindow::openPendingPlace, Qt::QueuedConnection); };
    connect(controller->agents()->sourceModel(), &QAbstractItemModel::modelReset, this, [this, look] { m_agentsRead = true; look(); });
    connect(controller->inboxModel(), &QAbstractItemModel::modelReset, this, [this, look] { m_inboxRead = true; look(); });
    connect(controller, &AppController::settingsChanged, this, [this, look] { m_settingsRead = true; look(); });
    connect(controller, &AppController::connectionStateChanged, this, [this, look] {
        // The agents are read anew after every connect; the list of before may miss one.
        if (m_controller->connectionState() != QLatin1String("connected")) m_agentsRead = false;
        look();
    });
    m_placeTimer.setSingleShot(true);
    m_placeTimer.setInterval(60000);
    connect(&m_placeTimer, &QTimer::timeout, this, [this] { m_place.reset(); });
    updateTray();
}

MainWindow::~MainWindow()
{
    // The scene goes after this and reports its terminal's place once more, when m_popups is gone.
    disconnect(m_bridge, nullptr, this, nullptr);
    disconnect(m_quick->quickWindow(), nullptr, this, nullptr);
    closeNotices();
    saveGeometryNow();
}

/// A notification with a question or of a pull request is persistent: it would stay after the app.
void MainWindow::closeNotices()
{
    bool any = false;
    // What Plasma times out by itself stays in its history; only what would stay on screen is taken away.
    for (const AgentNotice &notice : std::as_const(m_notices))
        if (notice.stays && notice.notification) {
            withdraw(notice.notification);
            any = true;
        }
    m_notices.clear();
    for (const auto &notice : std::as_const(m_pullNotices)) any = any || notice;
    withdrawPullNotices([](const QString &, const QString &) { return true; });
    // close() only queues its message: a round trip to the bus sees it off before the process goes.
    const auto bus = QDBusConnection::sessionBus();
    if (any && bus.isConnected() && bus.interface()) bus.interface()->isServiceRegistered(QStringLiteral("org.freedesktop.Notifications"));
}

void MainWindow::withdrawPullNotices(const std::function<bool(const QString &, const QString &)> &over)
{
    for (auto it = m_pullNotices.begin(); it != m_pullNotices.end();) {
        const bool gone = !it.value() || over(it.key().first, it.key().second);
        if (gone && it.value()) withdraw(it.value());
        if (gone) it = m_pullNotices.erase(it);
        else ++it;
    }
}

void MainWindow::saveGeometryNow()
{
    if (auto *view = m_controller->viewState()) { view->setWindowGeometry(saveGeometry()); view->sync(); }
}

void MainWindow::moveEvent(QMoveEvent *event)
{
    QMainWindow::moveEvent(event);
    m_geometryTimer.start();
}

void MainWindow::showEvent(QShowEvent *event)
{
    QMainWindow::showEvent(event);
    m_controller->setWindowShown(!isMinimized());
}

void MainWindow::hideEvent(QHideEvent *event)
{
    QMainWindow::hideEvent(event);
    m_controller->setWindowShown(false); // hidden to the tray, or minimised: nothing here needs fresh figures
}

void MainWindow::changeEvent(QEvent *event)
{
    QMainWindow::changeEvent(event);
    if (event->type() == QEvent::PaletteChange && m_quick) m_quick->setClearColor(palette().window().color()); // the Theme setting
    if (event->type() == QEvent::WindowStateChange) m_controller->setWindowShown(isVisible() && !isMinimized());
    if (event->type() == QEvent::ActivationChange && isActiveWindow()) withdrawSeen(m_controller->selectedAgentId());
}

void MainWindow::resizeEvent(QResizeEvent *event)
{
    QMainWindow::resizeEvent(event);
    m_geometryTimer.start();
    m_quick->setGeometry(m_central->rect());
    placeTerminal();
}

bool MainWindow::dropAfterPlace(const QKeyEvent *event)
{
    const int key = event->key();
    if (event->isAutoRepeat()) return !m_pressedSincePlace->contains(key);
    if (event->type() == QEvent::KeyRelease) return false;
    const bool answers = key == Qt::Key_Return || key == Qt::Key_Enter || key == Qt::Key_Space || key == Qt::Key_Y
                         || key == Qt::Key_N || (key >= Qt::Key_0 && key <= Qt::Key_9);
    if (answers && !m_arming.hasExpired()) {
        m_pressedSincePlace->remove(key);
        return true;
    }
    if (event->type() == QEvent::KeyPress) m_pressedSincePlace->insert(key);
    return false;
}

bool MainWindow::eventFilter(QObject *watched, QEvent *event)
{
    const auto type = event->type();
    // Installed after the terminal's filter, so this runs first: a key dropped here counts for nothing there.
    if (m_pressedSincePlace && (type == QEvent::ShortcutOverride || type == QEvent::KeyPress || type == QEvent::KeyRelease)) {
        const auto *widget = qobject_cast<QWidget *>(watched);
        if (widget && widget->window() == this && dropAfterPlace(static_cast<QKeyEvent *>(event))) {
            event->accept();
            return true;
        }
    }
    // Ctrl+Shift+K opens the jump field wherever the keyboard is, the terminal included (which would clear itself).
    if (type == QEvent::ShortcutOverride || type == QEvent::KeyPress) {
        const auto *key = static_cast<QKeyEvent *>(event);
        const auto *widget = qobject_cast<QWidget *>(watched);
        if (key->key() == Qt::Key_K && key->modifiers() == (Qt::ControlModifier | Qt::ShiftModifier) && widget && widget->window() == this) {
            event->accept();
            if (type == QEvent::KeyPress && !key->isAutoRepeat()) m_controller->requestJump();
            return true;
        }
    }
    if (type == QEvent::MouseButtonPress || type == QEvent::MouseButtonRelease) {
        const auto *widget = qobject_cast<QWidget *>(watched);
        if (widget && widget->window() == this) {
            const QPoint at = m_central->mapFromGlobal(static_cast<QMouseEvent *>(event)->globalPosition().toPoint());
            if (type == QEvent::MouseButtonPress) {
                // The terminal is not the scene's: a menu or drop-down would not learn of a click there.
                if (widget == m_host || m_host->isAncestorOf(widget))
                    for (auto *item : popupItems())
                        if (auto *popup = item->parent()) QMetaObject::invokeMethod(popup, "close");
                // Not while a dialog is open: the terminal is hidden then, and the click is the dialog's.
                m_pressedOnTerminal = m_slotVisible && (!m_controller->panel().isEmpty() || m_controller->question()->open())
                                      && m_slotRect.adjusted(0, m_slotCoveredTop, -m_slotCovered, 0).contains(at);
            } else if (m_pressedOnTerminal) {
                m_pressedOnTerminal = false;
                // The click goes on to what is there first: a card moves back when the panel goes.
                QMetaObject::invokeMethod(m_controller, &AppController::closePanel, Qt::QueuedConnection);
                QMetaObject::invokeMethod(m_controller->question(), &sy::QuestionsController::close, Qt::QueuedConnection);
            }
        }
    }
    return QMainWindow::eventFilter(watched, event);
}

QList<QQuickItem *> MainWindow::popupItems() const
{
    QList<QQuickItem *> out;
    for (auto *layer : m_quick->quickWindow()->contentItem()->childItems()) {
        if (!layer->inherits("QQuickOverlay")) continue;
        for (auto *item : layer->childItems()) // the dimmers of modal popups are not popups: those hide the terminal
            if (item->isVisible() && item->inherits("QQuickPopupItem")) out << item;
    }
    return out;
}

void MainWindow::uncoverPopups()
{
    QRegion popups;
    for (const auto *item : popupItems()) popups += item->mapRectToScene(item->boundingRect()).toAlignedRect();
    if (popups == m_popups) return;
    m_popups = popups;
    placeTerminal();
}

void MainWindow::placeTerminal()
{
    m_quick->setGeometry(m_central->rect());
    m_host->setGeometry(m_slotRect);
    // The size stays; only what is drawn and clickable ends where a panel or the question's dropdown starts.
    const int left = m_slotRect.width() - m_slotCovered, below = m_slotRect.height() - m_slotCoveredTop;
    const QRegion popups = m_popups.translated(-m_slotRect.topLeft()) & QRect(QPoint(), m_slotRect.size());
    if (m_slotCovered <= 0 && m_slotCoveredTop <= 0 && popups.isEmpty()) {
        m_host->clearMask();
    } else {
        QRegion seen = left > 0 && below > 0 ? QRegion(0, m_slotCoveredTop, left, below) : QRegion();
        seen -= popups;
        m_host->setMask(seen.isEmpty() ? QRegion(-1, -1, 1, 1) : seen); // an empty region would clear the mask
    }
    for (auto *w : m_host->findChildren<QWidget *>()) w->update();
    m_host->update();
    // Whether it shows is the bridge's to say (sync): the page the host has on top need not be the selected agent's.
    m_host->raise();
}

void MainWindow::showAgent(const QString &id, const QString &tab)
{
    // From a notification or the tray, with the window not in front: the owner has not looked at the plan.
    if (!isActiveWindow()) m_controller->plan()->keepUnseen();
    showMainWindow();
    m_controller->openAgent(id, tab);
    withdrawSeen(id); // the window may not be in front yet, and the agent may have been the open one already
}

void MainWindow::showMainWindow()
{
    setWindowState(windowState() & ~Qt::WindowMinimized);
    show();
    raise();
    activateWindow();
    // Wayland raises a window only for a token of the click that asks for it. Those of the tray and of a notification
    // are with KWindowSystem; Qt knows only the one in the environment (a second start).
    if (KWindowSystem::isPlatformWayland()) KWindowSystem::activateWindow(windowHandle());
}

void MainWindow::openPlace(const Place &place, const QString &text)
{
    m_pressedSincePlace.emplace();
    showMainWindow();
    m_place.reset(); // the last one asked for wins
    if (place.kind == Place::Show) return;
    m_place = std::make_pair(place, text);
    m_placeTimer.start();
    openPendingPlace();
}

void MainWindow::openPendingPlace()
{
    if (!m_place || m_controller->connectionState() != QLatin1String("connected") || !m_agentsRead) return;
    const Place::Kind kind = m_place->first.kind;
    if ((kind == Place::Item && !m_inboxRead) || (kind == Place::New && !m_settingsRead)) return;
    const auto [place, text] = *std::exchange(m_place, std::nullopt);
    m_placeTimer.stop();
    auto *view = m_quick->rootObject() ? m_quick->rootObject()->findChild<QObject *>(QStringLiteral("mainView")) : nullptr;
    if (!view) return;
    const auto jumpTo = [view](const char *what, const QString &id) {
        QMetaObject::invokeMethod(view, "jumpTo", Q_ARG(QVariant, (QVariantMap{{"kind", what}, {"id", id}})));
    };
    switch (place.kind) {
    case Place::Agent:
    case Place::Ask: {
        const auto session = m_controller->session(place.id);
        if (!session) Q_EMIT m_controller->errorMessage(QStringLiteral("That agent is not there any more."));
        else if (place.kind == Place::Ask || session->state == sy::SessionState::WaitingOnMe) {
            m_arming.setRemainingTime(500);
            openAsked(place.id);
        } else showAgent(place.id, QStringLiteral("terminal"));
        break;
    }
    case Place::Item:
        if (m_controller->inboxItem(place.id).isEmpty()) QMetaObject::invokeMethod(view, "openInbox");
        else jumpTo("item", place.id);
        break;
    case Place::New: openNewAgent(view, text); break;
    case Place::Questions: jumpTo("questions", {}); break;
    case Place::Show: break;
    }
}

/// The form keeps nothing once closed, so the only draft is in an open one, and that is never written over.
void MainWindow::openNewAgent(QObject *view, const QString &text)
{
    auto *sheet = view->findChild<QObject *>(QStringLiteral("agentSheet"));
    if (!sheet) return;
    // Not as the jump field does it: these words came from outside, and `give` keeps them in the form.
    const auto give = [sheet, &text] { QMetaObject::invokeMethod(sheet, "give", Q_ARG(QVariant, text)); };
    if (!sheet->property("visible").toBool()) {
        QMetaObject::invokeMethod(view, "jumpTo", Q_ARG(QVariant, (QVariantMap{{"kind", "new"}, {"id", QString()}})));
        give();
        return;
    }
    const QString draft = sheet->property("task").toString();
    if (text.isEmpty() || text == draft) return;
    const bool blank = draft.isEmpty() && !sheet->property("sourced").toBool() && sheet->property("templateKey").toString().isEmpty();
    if (blank) {
        give();
        return;
    }
    const QString shown = text.size() > 200 ? text.left(200) + QChar(0x2026) : text;
    // The messages wait their turn in the bar: only the last of these is worth reading.
    auto *message = view->findChild<QQuickItem *>(QStringLiteral("errorBar"));
    if (auto *bar = message ? message->parentItem() : nullptr) {
        QStringList waiting = bar->property("waiting").value<QJSValue>().toVariant().toStringList();
        if (waiting.removeAll(m_draftSaid) > 0) bar->setProperty("waiting", waiting);
    }
    m_draftSaid = QStringLiteral("Your draft in the New agent form was kept. Not put in: \u201C%1\u201D").arg(shown);
    Q_EMIT m_controller->errorMessage(m_draftSaid);
}

void MainWindow::setInstance(SingleInstance *instance)
{
    m_instance = instance;
    connect(instance, &SingleInstance::showRequested, this, [this](const QString &token) {
        // The second start's token: Wayland only lets a window come forward with one, and Qt takes it from here.
        if (!token.isEmpty()) qputenv("XDG_ACTIVATION_TOKEN", token.toLatin1());
        showMainWindow();
    });
    connect(instance, &SingleInstance::openRequested, this, [this](const Place &place, const QString &text, const QString &token) {
        if (!token.isEmpty()) qputenv("XDG_ACTIVATION_TOKEN", token.toLatin1());
        openPlace(place, text);
    });
}

void MainWindow::toggleFromTray()
{
    // As Plasma does: a click on the icon of the window in front puts it away, provided there is a tray to bring it back.
    if (isVisible() && !isMinimized() && isActiveWindow() && m_trayAvailable()) hideToTray();
    else showMainWindow();
}

void MainWindow::hideToTray()
{
    m_place.reset(); // the owner put the window away: what still waits must not turn the page later
    hide();
}

void MainWindow::relaunch(const QString &version)
{
    if (m_controller->asking()) showMainWindow(); // the open question, again
    // Unsaved edits in a global file are asked about first; staying puts the "updated" banner back instead.
    m_controller->requestLeave([this, version] { relaunchNow(version); }, [this] { m_controller->relaunchFailed(); });
}

void MainWindow::requestQuit()
{
    // First the unsaved edits, then the agents: with the direct terminal quitting stops them, so the owner is asked
    // when any is working, and every run is stopped before the app goes.
    if (m_controller->asking()) showMainWindow(); // asked already, perhaps in a window hidden since: bring it up
    m_controller->requestLeave([this] { m_controller->askQuit([this] { quitNow(); }); });
}

void MainWindow::quitNow()
{
    m_quitting = true;
    closeNotices();
    if (m_instance) m_instance->release(); // a start from now on opens a new app, not a window that is going away
    m_quitter();
}

void MainWindow::relaunchNow(const QString &version)
{
    Q_UNUSED(version)
    // The owner was asked when the update was started; the runs are stopped before the new version takes over.
    if (m_controller->directTerminal() && !m_relaunchStopped) {
        m_relaunchStopped = true;
        m_controller->stopAllRuns(QStringLiteral("update"), [this, version] { relaunchNow(version); });
        return;
    }
    m_relaunchStopped = false;
    saveGeometryNow(); // view state is written as it changes; this adds the window and flushes the file
    const QString exe = m_controller->executablePath();
    // Given up before the new run starts: it would find the name taken, hand over to this one and end.
    if (m_instance) m_instance->release();
    if (!QFileInfo(exe).isExecutable() || !m_launcher(exe, m_arguments)) {
        if (m_instance) m_instance->reclaim();
        Q_EMIT m_controller->errorMessage(QStringLiteral("Switchyard could not restart itself. Close it and open it again to use the new version."));
        m_controller->relaunchFailed();
        return;
    }
    quitNow();
}

void MainWindow::closeEvent(QCloseEvent *event)
{
    saveGeometryNow();
    // The desktop ends the session (logout, shutdown): a window that ignores the close holds the logout up. Nobody is asked
    // anything; the agents are stopped correctly in the short time there is, then the window closes.
    if (m_sessionEnding && m_sessionEnding()) {
        if (!m_quitting) stopAgentsForSessionEnd();
        m_quitting = true;
        closeNotices();
        QMainWindow::closeEvent(event);
        return;
    }
    // Closing the window keeps the app (and every agent terminal) alive in the tray.
    if (m_tray && !m_quitting && QApplication::instance()->property("switchyardQuitOnClose").toBool() == false && m_trayAvailable()) {
        hideToTray();
        event->ignore();
        return;
    }
    if (!m_quitting) {
        // Closing the window ends the app here: ask about unsaved edits first, then close for real.
        event->ignore();
        requestQuit();
        return;
    }
    QMainWindow::closeEvent(event);
}

void MainWindow::stopAgentsForSessionEnd()
{
    if (!m_controller->directTerminal()) return;
    // What the desktop waits for is short; yard run also stops its agent by itself when the terminal closes.
    constexpr int kSessionEndLimitMs = 3000;
    bool finished = false;
    QEventLoop loop;
    m_controller->stopAllRuns(QStringLiteral("app_quit"), [&] { finished = true; loop.quit(); }, kSessionEndLimitMs);
    if (!finished) loop.exec();
}

void MainWindow::updateTray()
{
    const int waiting = m_controller->waitingCount(), finished = m_controller->finishedTurnCount();
    const bool connected = m_controller->connectionState() == QLatin1String("connected");
    // The number on the icon in the task manager or dock; 0 takes it away.
    qGuiApp->setBadgeNumber(waiting);
    m_tray->setStatus(waiting > 0 ? KStatusNotifierItem::NeedsAttention : KStatusNotifierItem::Active);
    m_tray->setAttentionIconByName(QStringLiteral("com.rcsslabs.switchyard"));
    m_tray->setToolTip(QStringLiteral("com.rcsslabs.switchyard"), QStringLiteral("Switchyard"),
                       !connected ? QStringLiteral("Core not connected")
                                  : waiting > 0 ? QStringLiteral("%1 agent(s) waiting on me").arg(waiting)
                                  : finished > 0 ? QStringLiteral("%1 agent(s) finished, your turn").arg(finished)
                                                 : QStringLiteral("No agents waiting on me"));
    rebuildTrayMenu();
}

void MainWindow::rebuildTrayMenu()
{
    m_trayMenu->clear();
    const int waiting = m_controller->waitingCount(), finished = m_controller->finishedTurnCount();
    auto *title = m_trayMenu->addAction(QStringLiteral("Waiting on me: %1").arg(waiting));
    title->setEnabled(false);
    if (finished > 0) m_trayMenu->addAction(QStringLiteral("Finished, your turn: %1").arg(finished))->setEnabled(false);
    const auto update = m_controller->updateInfo();
    if (m_controller->updateBannerVisible() && update.value("canInstall").toBool()) {
        m_trayMenu->addSeparator();
        m_trayMenu->addAction(QStringLiteral("Update to %1").arg(update.value("version").toString()), this, [this] { showMainWindow(); m_controller->installUpdate(); });
    } else if (!m_controller->updatedTo().isEmpty()) {
        m_trayMenu->addSeparator();
        m_trayMenu->addAction(QStringLiteral("Restart Switchyard (updated to %1)").arg(m_controller->updatedTo()), this, [this] { m_controller->restartSwitchyard(); });
    }
    if (sy::Hold *hold = m_controller->hold(); hold->supported()) {
        m_trayMenu->addSeparator();
        // One entry: it becomes the other while a hold is on.
        if (hold->on())
            m_trayMenu->addAction(QStringLiteral("Show held notifications (%1)").arg(hold->held()), hold, &sy::Hold::release);
        else
            m_trayMenu->addAction(QStringLiteral("Hold notifications for an hour"), hold, [hold] { hold->start(60); });
    }
    m_trayMenu->addSeparator();
    m_trayMenu->addAction(QStringLiteral("Show Switchyard"), this, [this] { showMainWindow(); });
    m_trayMenu->addAction(QStringLiteral("Jump to\u2026"), this, [this] { showMainWindow(); m_controller->requestJump(); })
        ->setShortcut(QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_K));
    m_trayMenu->addAction(QStringLiteral("Quit"), this, [this] { requestQuit(); });
}

void MainWindow::showNotification(const QString &kind, const QString &title, const QString &body, const QString &sessionId, const QString &connector,
                                  const QString &questionId)
{
    const bool waiting = kind == QLatin1String("waiting_on_you") && !sessionId.isEmpty();
    sy::NoticePlan plan;
    plan.body = body;
    if (waiting) plan = sy::noticePlan(m_controller->session(sessionId), questionId, body, m_controller->question()->canType(sessionId));
    const bool pull = kind.startsWith(QLatin1String("pull_request_")) && !sessionId.isEmpty();
    const bool state = !sessionId.isEmpty()
        && (waiting || kind == QLatin1String("agent_finished") || kind == QLatin1String("agent_failed"));
    // Two proposals of one agent are two notices.
    const bool proposed = kind == QLatin1String("routine_proposed");
    const QPair<QString, QString> slot{sessionId, pull ? kind : proposed ? kind + title : kind + connector};
    QStringList words{title, plan.body};
    for (const sy::NoticeButton &button : std::as_const(plan.buttons)) words << button.label;
    const QString said = words.join(QLatin1Char('\n')); // what Plasma compares
    const QString key = QStringList{said, kind, plan.questionId}.join(QLatin1Char('\n'));
    // The same news while it is still up stays as it is; anything else takes its place.
    const QPointer<KNotification> old = state ? m_notices.value(sessionId).notification
        : pull ? m_pullNotices.value(slot) : m_otherNotices.value(slot);
    if (old && old->property("syKey").toString() == key) return;
    if (old) withdraw(old);
    ++m_shownNotifications;
    auto *n = new KNotification(QStringLiteral("agent-event"), plan.stays || pull ? KNotification::Persistent : KNotification::CloseOnTimeout);
    connect(n, &KNotification::xdgActivationTokenChanged, n, [n] { KWindowSystem::setCurrentXdgActivationToken(n->xdgActivationToken()); });
    n->setProperty("syKey", key);
    m_lastNotification = n;
    n->setComponentName(QStringLiteral("switchyard"));
    // Plasma reads markup, and these are an agent's words.
    n->setTitle(title.toHtmlEscaped());
    n->setText(plan.body.toHtmlEscaped());
    n->setIconName(QStringLiteral("com.rcsslabs.switchyard"));
    n->setUrgency(kind == QLatin1String("waiting_on_you") ? KNotification::HighUrgency : KNotification::DefaultUrgency);
    if (proposed) {
        // It leads to what there is to approve, not to the agent that asked.
        auto *open = n->addDefaultAction(QStringLiteral("Open"));
        connect(open, &KNotificationAction::activated, this, [this, title] {
            if (!isActiveWindow()) m_controller->plan()->keepUnseen(); // as in showAgent
            showMainWindow();
            m_controller->showRoutine(title);
        });
    } else if (!sessionId.isEmpty()) {
        auto *open = n->addDefaultAction(QStringLiteral("Open"));
        connect(open, &KNotificationAction::activated, this, [this, sessionId, waiting, pull] {
            if (waiting) openAsked(sessionId);
            else if (pull) showAgent(sessionId, QStringLiteral("pull"));
            else showAgent(sessionId, QStringLiteral("terminal"));
        });
    }
    if (!connector.isEmpty()) {
        auto *open = n->addDefaultAction(QStringLiteral("Open settings"));
        connect(open, &KNotificationAction::activated, this, [this, connector] {
            if (!isActiveWindow()) m_controller->plan()->keepUnseen(); // as in showAgent
            showMainWindow();
            m_controller->showConnector(connector);
        });
    }
    // Calendar and held notifications. They are read later, so the desktop keeps them: nothing here takes them back.
    const bool summary = kind == QLatin1String("hold_summary"), soon = kind == QLatin1String("meeting_soon");
    if (summary || soon) {
        auto *open = n->addDefaultAction(QStringLiteral("Open Switchyard"));
        connect(open, &KNotificationAction::activated, this, [this, summary] {
            if (!isActiveWindow()) m_controller->plan()->keepUnseen(); // as in showAgent
            showMainWindow();
            if (summary) m_controller->showWaiting();
        });
    }
    if (kind == QLatin1String("update_available")) {
        auto *open = n->addDefaultAction(QStringLiteral("Open Switchyard"));
        connect(open, &KNotificationAction::activated, this, [this] { showMainWindow(); });
    }
    AgentNotice notice{n, plan.questionId, plan.stays, {}, {}};
    for (const sy::NoticeButton &button : std::as_const(plan.buttons)) {
        KNotificationAction *action = n->addAction(button.label);
        notice.buttons << action;
        connect(action, &KNotificationAction::activated, this, [this, sessionId, shown = plan.questionId, title, answer = button.answer] {
            if (answer.isEmpty()) openAsked(sessionId);
            else answerNotice(sessionId, shown, title, answer);
        });
    }
    if (plan.reply) {
        // Shown only where the notification server has a field for it (Plasma does).
        auto reply = std::make_unique<KNotificationReplyAction>(QStringLiteral("Reply"));
        reply->setPlaceholderText(QStringLiteral("Reply\u2026"));
        reply->setFallbackBehavior(KNotificationReplyAction::FallbackBehavior::HideAction);
        notice.reply = reply.get();
        connect(reply.get(), &KNotificationReplyAction::replied, this, [this, sessionId, shown = plan.questionId, title](const QString &text) {
            const auto session = m_controller->session(sessionId);
            if (text.trimmed().isEmpty()) return;
            answerNotice(sessionId, shown, title, session ? sy::replyAnswer(*session, text) : sy::answer::text(text), text.trimmed());
        });
        n->setReplyAction(std::move(reply));
    }
    // Design 13: notifications never sit on top of the controls for long. How an agent stands is left to Plasma,
    // which takes the popup away and keeps the line in its history; closing it here would remove that line too.
    // One with a question stays until it ends.
    if (state) {
        notice.working = isWorking(sessionId);
        m_notices.insert(sessionId, notice);
    } else if (pull) {
        m_pullNotices.insert(slot, n);
    } else {
        m_otherNotices.insert(slot, n);
        if (summary || soon) {
            send(n, said);
            return;
        }
        // With the window as context: the notification can outlive it.
        QTimer::singleShot(5000, this, [this, slot, n = QPointer<KNotification>(n)] {
            if (!n || m_otherNotices.value(slot) != n) return;
            m_otherNotices.remove(slot);
            withdraw(n);
        });
    }
    send(n, said);
}

void MainWindow::send(KNotification *n, const QString &words)
{
    // Plasma refuses one that reads like the one of less than a second before, also when that one is closed.
    constexpr qint64 kRepeatMs = 1100;
    const qint64 now = m_noticeClock.elapsed();
    const qint64 at = words == m_lastWords ? std::max(now, m_lastSentAt + kRepeatMs) : now;
    m_lastWords = words;
    m_lastSentAt = at;
    if (at == now) {
        m_sender(n);
        return;
    }
    n->setProperty("syWaiting", true);
    QTimer::singleShot(at - now, this, [this, n = QPointer<KNotification>(n)] {
        if (!n || !n->property("syWaiting").toBool()) return;
        n->setProperty("syWaiting", false);
        m_sender(n);
    });
}

void MainWindow::withdraw(KNotification *n)
{
    if (!n->property("syWaiting").toBool()) {
        m_closer(n);
        return;
    }
    n->setProperty("syWaiting", false); // never sent: there is nothing to close
    n->deleteLater();
}

bool MainWindow::isWorking(const QString &sessionId) const
{
    const auto session = m_controller->session(sessionId);
    return session && (session->state == sy::SessionState::Running || session->state == sy::SessionState::Preparing);
}

void MainWindow::withdrawSeen(const QString &sessionId)
{
    const auto it = m_notices.find(sessionId);
    if (it == m_notices.end() || it->stays) return; // a question stays until it ends
    if (it->notification) withdraw(it->notification);
    m_notices.erase(it);
}

void MainWindow::openAsked(const QString &sessionId)
{
    showAgent(sessionId, QStringLiteral("terminal"));
    if (!m_controller->question()->open()) m_controller->question()->toggle();
}

/// Sends only to the question the notification showed.
void MainWindow::answerNotice(const QString &sessionId, const QString &questionId, const QString &title, const QJsonObject &answer,
                              const QString &typed)
{
    if (!sy::stillAsked(m_controller->session(sessionId), questionId)) {
        QString said = QStringLiteral("That question is already answered.");
        bool kept = false;
        if (!typed.isEmpty()) {
            kept = m_controller->question()->keepReply(sessionId, typed);
            said += (kept ? QStringLiteral(" Your reply is kept as a draft: ") : QStringLiteral(" Your reply was not sent: ")) + typed;
        }
        showNotification(QStringLiteral("answered"), title, said, kept ? sessionId : QString());
        return;
    }
    m_controller->answerFromNotice(sessionId, answer);
}

/// A question that ended takes its notification with it, and so does an agent that goes on working or is removed.
void MainWindow::withdrawNotices()
{
    for (auto it = m_notices.begin(); it != m_notices.end();) {
        const auto session = m_controller->session(it.key());
        const bool working = isWorking(it.key());
        const bool over = it->stays ? !sy::stillAsked(session, it->questionId) : !session || (working && !it->working);
        it->working = working;
        if (over && it->notification) withdraw(it->notification);
        if (over || !it->notification) it = m_notices.erase(it);
        else ++it;
    }
    withdrawPullNotices([this](const QString &id, const QString &) { return !m_controller->session(id); });
}

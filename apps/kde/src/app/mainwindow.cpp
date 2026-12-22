#include "mainwindow.h"

#include <KNotification>
#include <KNotification>
#include "terminalslot.h"
#include <QAction>
#include <QCloseEvent>
#include <QElapsedTimer>
#include <QEventLoop>
#include <QGuiApplication>
#include <QMenu>
#include <QQmlContext>
#include <QQuickItem>
#include <QTimer>
#include <QApplication>
#include <QFileInfo>
#include <QProcess>
#include <QDBusConnection>
#include <QDBusConnectionInterface>

MainWindow::MainWindow(AppController *controller, AdminAuthenticator *authenticator, QWidget *parent)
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

    if (auto *kwallet = qobject_cast<KWalletAuthenticator *>(authenticator)) {
        // Parent the wallet prompt to this window once it has a native handle.
        QTimer::singleShot(0, this, [this, kwallet] { kwallet->setWindowId(winId()); });
    }

    m_central = new QWidget(this);
    setCentralWidget(m_central);
    m_quick = new QQuickWidget(m_central);
    m_quick->setResizeMode(QQuickWidget::SizeRootObjectToView);
    m_host = new TerminalHost(m_central);
    m_host->hide();
    m_bridge = new TerminalBridge(controller, m_host, this);
    TerminalSlot::setBridge(m_bridge);

    m_quick->rootContext()->setContextProperty(QStringLiteral("app"), controller);
    m_quick->rootContext()->setContextProperty(QStringLiteral("terminals"), m_bridge);
    m_quick->setSource(QUrl(QStringLiteral("qrc:/qt/qml/Switchyard/Main.qml")));
    m_quick->setClearColor(palette().window().color());

    connect(m_bridge, &TerminalBridge::slotChanged, this, [this](const QRect &rect, bool visible) {
        m_slotRect = rect;
        m_slotVisible = visible;
        placeTerminal();
    });

    m_tray = new KStatusNotifierItem(QStringLiteral("switchyard"), this);
    m_tray->setCategory(KStatusNotifierItem::ApplicationStatus);
    m_tray->setIconByName(QStringLiteral("com.rcsslabs.switchyard"));
    m_tray->setTitle(QStringLiteral("Switchyard"));
    m_trayMenu = new QMenu(this);
    m_tray->setContextMenu(m_trayMenu);
    connect(controller, &AppController::countsChanged, this, &MainWindow::updateTray);
    connect(controller, &AppController::connectionStateChanged, this, &MainWindow::updateTray);
    connect(controller, &AppController::notify, this, &MainWindow::showNotification);
    connect(controller, &AppController::updateChanged, this, &MainWindow::rebuildTrayMenu);
    connect(controller, &AppController::relaunchRequested, this, &MainWindow::relaunch);
    updateTray();
}

MainWindow::~MainWindow() { saveGeometryNow(); }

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
}

void MainWindow::resizeEvent(QResizeEvent *event)
{
    QMainWindow::resizeEvent(event);
    m_geometryTimer.start();
    m_quick->setGeometry(m_central->rect());
    placeTerminal();
}

void MainWindow::placeTerminal()
{
    m_quick->setGeometry(m_central->rect());
    m_host->setGeometry(m_slotRect);
    if (m_slotVisible && m_host->hasTerminal(m_host->currentAgent())) {
        m_host->show();
        m_host->raise();
    } else if (!m_slotVisible) {
        m_host->hide();
    }
}

void MainWindow::showAgent(const QString &id, const QString &tab)
{
    show();
    raise();
    activateWindow();
    m_controller->openAgent(id, tab);
}

void MainWindow::showMainWindow()
{
    show();
    raise();
    activateWindow();
}

void MainWindow::relaunch(const QString &version)
{
    // Unsaved edits in a global file are asked about first; staying puts the "updated" banner back instead.
    m_controller->requestLeave([this, version] { relaunchNow(version); }, [this] { m_controller->relaunchFailed(); });
}

void MainWindow::requestQuit()
{
    // First the unsaved edits, then the agents: with the direct terminal quitting stops them, so the owner is asked
    // when any is working, and every run is stopped before the app goes.
    m_controller->requestLeave([this] { m_controller->askQuit([this] { quitNow(); }); });
}

void MainWindow::quitNow()
{
    m_quitting = true;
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
    saveGeometryNow(); // tabs and view state are written as they change; this adds the window and flushes the file
    const QString exe = m_controller->executablePath();
    if (!QFileInfo(exe).isExecutable() || !m_launcher(exe, m_arguments)) {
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
        QMainWindow::closeEvent(event);
        return;
    }
    // Closing the window keeps the app (and every agent terminal) alive in the tray.
    if (m_tray && !m_quitting && QApplication::instance()->property("switchyardQuitOnClose").toBool() == false && m_trayAvailable()) {
        hide();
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
    const int waiting = m_controller->waitingCount();
    const bool connected = m_controller->connectionState() == QLatin1String("connected");
    m_tray->setStatus(waiting > 0 ? KStatusNotifierItem::NeedsAttention : KStatusNotifierItem::Active);
    m_tray->setAttentionIconByName(QStringLiteral("com.rcsslabs.switchyard"));
    m_tray->setToolTip(QStringLiteral("com.rcsslabs.switchyard"), QStringLiteral("Switchyard"),
                       !connected ? QStringLiteral("Core not connected")
                                  : waiting == 0 ? QStringLiteral("No agents waiting on me")
                                                 : QStringLiteral("%1 agent(s) waiting on me").arg(waiting));
    rebuildTrayMenu();
}

void MainWindow::rebuildTrayMenu()
{
    m_trayMenu->clear();
    const int waiting = m_controller->waitingCount();
    auto *title = m_trayMenu->addAction(QStringLiteral("Waiting on me: %1").arg(waiting));
    title->setEnabled(false);
    const auto pending = m_controller->approvalModel()->pending();
    for (const auto &approval : pending) {
        const auto agent = m_controller->agentModel()->find(approval.sessionId);
        const QString label = (agent ? agent->name : approval.sessionId) + QStringLiteral(": ") + sy::approvalCapabilityLabel(approval);
        auto *sub = m_trayMenu->addMenu(label.left(60));
        const QString id = approval.id;
        if (approval.folder) {
            // A menu has room for the folder: allowing it comes first and its full path is read before it is chosen.
            const auto folder = sy::approvalFolderMap(approval);
            auto *allowFolder = sub->addAction(QStringLiteral("Allow %1 for this session").arg(folder.value("buttonName").toString().replace('&', QStringLiteral("&&"))),
                                               this, [this, id] { m_controller->decideApproval(id, QStringLiteral("session"), {}, {}, true); });
            allowFolder->setToolTip(folder.value("text").toString());
            // The tool that asked cannot be allowed one file: the whole folder or deny.
            if (folder.value("allowsOnce").toBool())
                sub->addAction(QStringLiteral("Only this file"), this, [this, id] { m_controller->decideApproval(id, QStringLiteral("once"), {}); });
            sub->addAction(QStringLiteral("Deny"), this, [this, id] { m_controller->decideApproval(id, QStringLiteral("deny"), {}); });
            for (const auto &line : folder.value("lines").toStringList()) {
                auto *info = sub->addAction(line.left(120).replace('&', QStringLiteral("&&")));
                info->setToolTip(line);
                info->setEnabled(false);
            }
        } else {
            sub->addAction(QStringLiteral("Allow once"), this, [this, id] { m_controller->decideApproval(id, QStringLiteral("once"), {}); });
            sub->addAction(QStringLiteral("Deny"), this, [this, id] { m_controller->decideApproval(id, QStringLiteral("deny"), {}); });
        }
        const QString sessionId = approval.sessionId;
        sub->addAction(QStringLiteral("Open agent"), this, [this, sessionId] { showAgent(sessionId, QStringLiteral("approvals")); });
    }
    const auto update = m_controller->updateInfo();
    if (m_controller->updateBannerVisible() && update.value("canInstall").toBool()) {
        m_trayMenu->addSeparator();
        m_trayMenu->addAction(QStringLiteral("Update to %1").arg(update.value("version").toString()), this, [this] { showMainWindow(); m_controller->installUpdate(); });
    } else if (!m_controller->updatedTo().isEmpty()) {
        m_trayMenu->addSeparator();
        m_trayMenu->addAction(QStringLiteral("Restart Switchyard (updated to %1)").arg(m_controller->updatedTo()), this, [this] { m_controller->restartSwitchyard(); });
    }
    m_trayMenu->addSeparator();
    m_trayMenu->addAction(QStringLiteral("Show Switchyard"), this, [this] { showMainWindow(); });
    m_trayMenu->addAction(QStringLiteral("Quit"), this, [this] { requestQuit(); });
}

bool MainWindow::canAnswerFromNotification(const QString &approvalId) const
{
    return !approvalId.isEmpty() && m_controller->approvalWarning(approvalId).isEmpty();
}

bool MainWindow::canAllowOnceFromNotification(const QString &approvalId) const
{
    if (!canAnswerFromNotification(approvalId)) return false;
    const auto folder = m_controller->approvalFolder(approvalId);
    return folder.isEmpty() || folder.value("allowsOnce").toBool();
}

void MainWindow::showNotification(const QString &kind, const QString &title, const QString &body, const QString &sessionId, const QString &approvalId)
{
    ++m_shownNotifications;
    auto *n = new KNotification(QStringLiteral("agent-event"), KNotification::CloseOnTimeout);
    n->setComponentName(QStringLiteral("switchyard"));
    n->setTitle(title);
    // A warning (what approving really opens) cannot be shown in a notification, so such a request is never
    // answered from one: the notification only opens the app, where the warning sits next to the buttons.
    const bool answerHere = canAnswerFromNotification(approvalId);
    // A notification has no room for a folder's path: its buttons keep their meaning (this file only, or deny), and
    // allowing the whole folder is done in the app, where its path is shown.
    const auto folder = approvalId.isEmpty() ? QVariantMap() : m_controller->approvalFolder(approvalId);
    const bool allowOnceHere = canAllowOnceFromNotification(approvalId);
    n->setText(approvalId.isEmpty() ? body
               : !answerHere ? body + QStringLiteral("\nOpen Switchyard to read what approving opens.")
               : !folder.isEmpty() ? body + QStringLiteral("\nOpen Switchyard to allow the whole folder for this session.")
               : body);
    n->setIconName(QStringLiteral("com.rcsslabs.switchyard"));
    n->setUrgency(kind == QLatin1String("approval_needed") ? KNotification::HighUrgency : KNotification::DefaultUrgency);
    const bool approval = !approvalId.isEmpty();
    const QString tab = kind == QLatin1String("plan_ready") ? QStringLiteral("plan")
                      : (approval || kind == QLatin1String("approval_needed")) ? QStringLiteral("approvals") : QStringLiteral("terminal");
    if (!sessionId.isEmpty()) {
        auto *open = n->addDefaultAction(QStringLiteral("Open"));
        connect(open, &KNotificationAction::activated, this, [this, sessionId, tab] { showAgent(sessionId, tab); });
    }
    if (kind == QLatin1String("update_available")) {
        auto *open = n->addDefaultAction(QStringLiteral("Open Switchyard"));
        connect(open, &KNotificationAction::activated, this, [this] { showMainWindow(); });
    }
    if (approval && answerHere) {
        if (allowOnceHere) {
            auto *allow = n->addAction(QStringLiteral("Allow once"));
            connect(allow, &KNotificationAction::activated, this, [this, approvalId] { m_controller->decideApproval(approvalId, QStringLiteral("once"), {}); });
        }
        auto *deny = n->addAction(QStringLiteral("Deny"));
        connect(deny, &KNotificationAction::activated, this, [this, approvalId] { m_controller->decideApproval(approvalId, QStringLiteral("deny"), {}); });
    }
    // Design 13: notifications never sit on top of the controls for long.
    QTimer::singleShot(5000, n, &KNotification::close);
    n->sendEvent();
}

#pragma once

#include <KNotification>
#include <KNotificationReplyAction>
#include <QHash>
#include <QPointer>
#include <QSet>
#include <KStatusNotifierItem>
#include <QDeadlineTimer>
#include <QElapsedTimer>
#include <QMainWindow>
#include <QQuickWidget>
#include <QTimer>
#include <functional>

#include "appcontroller.h"
#include "place.h"
#include "singleinstance.h"
#include "terminalbridge.h"
#include "terminalhost.h"

class KNotification;



class MainWindow : public QMainWindow {
    Q_OBJECT
public:
    explicit MainWindow(AppController *controller, QWidget *parent = nullptr);
    ~MainWindow() override;
    /// Writes window geometry to the saved view. Closing the window to the tray keeps every terminal and agent running.
    void saveGeometryNow();
    QQuickWidget *quickWidget() const { return m_quick; }
    TerminalHost *terminalHost() const { return m_host; }
    TerminalBridge *terminalBridge() const { return m_bridge; }
    KStatusNotifierItem *tray() const { return m_tray; }
    /// Number of notifications shown so far (for tests).
    /// The tray menu, for the tests.
    QMenu *trayMenu() const { return m_trayMenu; }
    int shownNotifications() const { return m_shownNotifications; }
    /// The last one, while it is there.
    KNotification *lastNotification() const { return m_lastNotification; }
    /// Without it a test's notification is closed at once: there is no server to show it.
    void setNotificationSender(std::function<void(KNotification *)> sender, std::function<void(KNotification *)> closer)
    {
        m_sender = std::move(sender);
        m_closer = std::move(closer);
    }
    /// The buttons and the reply field of an agent's notification, for the tests.
    QList<QPointer<KNotificationAction>> noticeButtons(const QString &sessionId) const { return m_notices.value(sessionId).buttons; }
    KNotificationReplyAction *noticeReply(const QString &sessionId) const { return m_notices.value(sessionId).reply; }
    void showAgent(const QString &id, const QString &tab);
    /// Brings the window back from the tray and in front: what activating a notification or the tray entry does.
    void showMainWindow();
    /// Where the desktop's search leads: the window comes to the front on that place, once Core has said what there is.
    /// Nothing is started, answered or saved. `text` is the first prompt of the New agent form.
    void openPlace(const Place &place, const QString &text);
    /// A place that could not be opened for this long is given up: a late Core must not turn the page under the owner.
    int placeLifetimeMs() const { return m_placeTimer.interval(); }
    void setPlaceLifetimeMs(int ms) { m_placeTimer.setInterval(ms); }
    /// Starts `exe` as a separate process; false when that failed. Replaced in tests.
    using Launcher = std::function<bool(const QString &exe, const QStringList &arguments)>;
    void setLauncher(Launcher launcher) { m_launcher = std::move(launcher); }
    /// Saves the view, starts the installed executable again and quits. Does not quit when the start fails.
    /// Asks first when a global file has unsaved edits.
    void relaunch(const QString &version);
    /// Quits the app, after asking when a global file has unsaved edits. The tray entry and the window all come here.
    void requestQuit();
    /// Whether a system tray exists to hold the app when the window is closed. Without one, closing the window is Quit.
    /// Replaced in tests.
    void setTrayAvailable(std::function<bool()> available) { m_trayAvailable = std::move(available); }
    /// Whether the desktop is ending the session (logout, shutdown). Replaced in tests.
    void setSessionEnding(std::function<bool()> ending) { m_sessionEnding = std::move(ending); }
    /// The hold on being the only Switchyard of this Core: a later start shows this window, a restart hands it over.
    void setInstance(SingleInstance *instance);
    /// What actually ends the app. Replaced in tests.
    void setQuitter(std::function<void()> quitter) { m_quitter = std::move(quitter); }

protected:
    void closeEvent(QCloseEvent *event) override;
    void resizeEvent(QResizeEvent *event) override;
    void moveEvent(QMoveEvent *event) override;
    void showEvent(QShowEvent *event) override;
    void hideEvent(QHideEvent *event) override;
    void changeEvent(QEvent *event) override;
    /// A click on the terminal area closes the open panel.
    bool eventFilter(QObject *watched, QEvent *event) override;
    /// Whether a key event after a place is not the owner's to act with.
    bool dropAfterPlace(const QKeyEvent *event);
    QPointer<QWidget> m_beforeJump; // had the keyboard when the jump field opened
    QTimer m_restoreJump; ///< gives it back, unless the jump field opens again first
    /// The pull request notifications that are up, by agent and kind: they stay until opened or out of date.
    QHash<QPair<QString, QString>, QPointer<KNotification>> m_pullNotices;
    void withdrawPullNotices(const std::function<bool(const QString &id, const QString &kind)> &over);

private:
    void toggleFromTray();
    /// Opens the place that waits, when what it needs has been read.
    void openPendingPlace();
    void openNewAgent(QObject *view, const QString &text);
    void hideToTray();
    void quitNow();
    void stopAgentsForSessionEnd();
    void relaunchNow(const QString &version);
    void placeTerminal();
    /// The open menus, tooltips and drop-downs: QML draws them inside the scene, so the terminal widget above it
    /// is cut away where they are. One rule for all of them, those added later too. Popup windows of their own were
    /// not chosen: from a QQuickWidget their parent is a window that is never shown.
    QList<QQuickItem *> popupItems() const;
    void uncoverPopups();
    QRegion m_popups; ///< in the central widget's coordinates, as the slot
    void updateTray();
    void showNotification(const QString &kind, const QString &title, const QString &body, const QString &sessionId, const QString &connector = {},
                          const QString &questionId = {});
    void rebuildTrayMenu();

    AppController *m_controller;
    QWidget *m_central;
    QQuickWidget *m_quick;
    TerminalHost *m_host;
    TerminalBridge *m_bridge;
    KStatusNotifierItem *m_tray;
    QMenu *m_trayMenu;
    QRect m_slotRect;
    bool m_slotVisible = false;
    int m_slotCovered = 0, m_slotCoveredTop = 0;
    bool m_pressedOnTerminal = false;
    int m_shownNotifications = 0;
    std::function<void(KNotification *)> m_sender = [](KNotification *n) { n->sendEvent(); };
    std::function<void(KNotification *)> m_closer = [](KNotification *n) { n->close(); };
    /// The notification of each agent that waits; the ones of a question stay until it ends.
    struct AgentNotice {
        QPointer<KNotification> notification;
        QString questionId;
        bool stays = false;
        QList<QPointer<KNotificationAction>> buttons;
        QPointer<KNotificationReplyAction> reply;
        bool working = false; ///< the agent was at work when it was last looked at
    };
    /// What says how an agent stands: its question, "your turn", "finished", "failed". One an agent.
    QHash<QString, AgentNotice> m_notices;
    /// The other notices that are up, by agent and kind, so that a copy of one is not sent again.
    QHash<QPair<QString, QString>, QPointer<KNotification>> m_otherNotices;
    void send(KNotification *n, const QString &words);
    /// Takes one away, sent or still waiting for its turn.
    void withdraw(KNotification *n);
    /// The owner has the agent in front: what only told how it stands is done with.
    void withdrawSeen(const QString &sessionId);
    bool isWorking(const QString &sessionId) const;
    QString m_selectedBefore;
    QElapsedTimer m_noticeClock;
    QString m_lastWords;     ///< title, text and buttons of the last one sent
    qint64 m_lastSentAt = 0; ///< on m_noticeClock; later than now while one waits
    void openAsked(const QString &sessionId);
    /// `typed` is what a reply field held: kept when its question has ended.
    void answerNotice(const QString &sessionId, const QString &questionId, const QString &title, const QJsonObject &answer,
                      const QString &typed = {});
    void closeNotices();
    void withdrawNotices();
    QPointer<KNotification> m_lastNotification;
    bool m_quitting = false;
    bool m_relaunchStopped = false;
    Launcher m_launcher;
    std::function<void()> m_quitter;
    std::function<bool()> m_trayAvailable;
    std::function<bool()> m_sessionEnding;
    SingleInstance *m_instance = nullptr;
    std::optional<std::pair<Place, QString>> m_place; ///< asked for and not opened yet
    QString m_draftSaid; ///< the last "your draft was kept", which the next one replaces
    bool m_agentsRead = false, m_inboxRead = false, m_settingsRead = false; ///< see openPendingPlace
    QStringList m_arguments; // the command line this run started with, passed on to the new one
    QTimer m_geometryTimer;
    QTimer m_placeTimer;
    /// Set by the first place: the keys pressed anew since the last one. A key that repeats without being here was
    /// already down, maybe the Return that chose the place in the desktop's search.
    std::optional<QSet<int>> m_pressedSincePlace;
    QDeadlineTimer m_arming; ///< until then the question a place opened takes no answering key
};

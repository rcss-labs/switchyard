#pragma once

#include <KStatusNotifierItem>
#include <QMainWindow>
#include <QQuickWidget>
#include <QTimer>

#include "adminauth.h"
#include "appcontroller.h"
#include "terminalbridge.h"
#include "terminalhost.h"

class KNotification;

class MainWindow : public QMainWindow {
    Q_OBJECT
public:
    explicit MainWindow(AppController *controller, AdminAuthenticator *authenticator = nullptr, QWidget *parent = nullptr);
    ~MainWindow() override;
    /// Writes window geometry to the saved view. Closing or quitting only detaches terminals; agents live in tmux.
    void saveGeometryNow();
    QQuickWidget *quickWidget() const { return m_quick; }
    TerminalHost *terminalHost() const { return m_host; }
    TerminalBridge *terminalBridge() const { return m_bridge; }
    KStatusNotifierItem *tray() const { return m_tray; }
    /// Number of notifications shown so far (for tests).
    /// False for an approval with a warning: the buttons of a notification would approve what the text cannot explain.
    bool canAnswerFromNotification(const QString &approvalId) const;
    int shownNotifications() const { return m_shownNotifications; }
    void showAgent(const QString &id, const QString &tab);

protected:
    void closeEvent(QCloseEvent *event) override;
    void resizeEvent(QResizeEvent *event) override;
    void moveEvent(QMoveEvent *event) override;

private:
    void placeTerminal();
    void updateTray();
    void showNotification(const QString &kind, const QString &title, const QString &body, const QString &sessionId, const QString &approvalId);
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
    int m_shownNotifications = 0;
    bool m_quitting = false;
    QTimer m_geometryTimer;
};

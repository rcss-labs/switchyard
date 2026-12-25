// Connects the selected agent to its live terminal. QML only decides where the terminal goes (TerminalSlot)
// and shows its status; the widget itself lives in TerminalHost above the QQuickWidget.
#pragma once

#include <QHash>
#include <QObject>
#include <QRect>
#include <QSet>

#include "appcontroller.h"
#include "terminalhost.h"

class TerminalBridge : public QObject {
    Q_OBJECT
    Q_PROPERTY(QString unavailableReason READ unavailableReason CONSTANT)
    Q_PROPERTY(QString error READ error NOTIFY statusChanged)
    Q_PROPERTY(bool exited READ exited NOTIFY statusChanged)
    Q_PROPERTY(bool starting READ starting NOTIFY statusChanged)
    Q_PROPERTY(bool ready READ ready NOTIFY statusChanged)
    /// Direct terminal only: why the selected agent has no terminal here. "" (nothing to say), "waiting" (a launch is
    /// offered, no terminal has claimed it), "elsewhere" (its run is in another window or terminal), "idle" (no run).
    Q_PROPERTY(QString mode READ mode NOTIFY statusChanged)

public:
    TerminalBridge(AppController *controller, TerminalHost *host, QObject *parent = nullptr);

    QString unavailableReason() const { return TerminalHost::unavailableReason(); }
    QString error() const { return m_errors.value(m_controller->selectedAgentId()).message; }
    bool exited() const { return m_exited.contains(m_controller->selectedAgentId()); }
    bool starting() const { return m_attaching.contains(m_controller->selectedAgentId()); }
    QString mode() const;
    bool ready() const;

    /// Called by TerminalSlot: where the terminal should be (window coordinates), whether it may show, and how much of it,
    /// from the right, a panel covers.
    void setSlot(const QRect &rect, bool visible, int covered, int coveredTop = 0);
    /// Gives the keyboard to the agent on screen, when its terminal is there.
    Q_INVOKABLE void focusTerminal();
    /// The window's QML: a tooltip is placed with it (Wayland), and it takes the keyboard of a terminal that hides.
    void setScene(QWidget *widget) { m_scene = widget; }
    /// A native tooltip left of a point of the screen: the terminal widget lies over what QML would draw there.
    Q_INVOKABLE void showToolTip(const QString &text, qreal x, qreal y);
    Q_INVOKABLE void hideToolTip();
    Q_INVOKABLE void retry();
    Q_INVOKABLE void reattach();
    /// "Bring it here": takes the agent's run from the other window (`yard run --take-over`) into a terminal here.
    Q_INVOKABLE void bringHere();

Q_SIGNALS:
    void statusChanged();
    void slotChanged(const QRect &rect, bool visible, int covered, int coveredTop);

private:
    void sync();
    /// Starts `yard run` for the session in a terminal here, shown or not. `takeOver` asks Core to stop a run held elsewhere first.
    void attach(const QString &id, bool takeOver = false);
    void terminalWanted(const QString &id);
    AppController *m_controller;
    TerminalHost *m_host;
    QWidget *m_scene = nullptr;
    QRect m_rect;
    bool m_holding = false;
    bool m_visible = false;
    int m_covered = 0, m_coveredTop = 0;
    QSet<QString> m_attaching;
    /// Why the agent's last attach failed, and whether it was a "Bring it here", which "Try again" then repeats.
    struct Failure { QString message; bool takeOver = false; };
    QHash<QString, Failure> m_errors;
    QSet<QString> m_exited;
    QString m_lastStatus;
};

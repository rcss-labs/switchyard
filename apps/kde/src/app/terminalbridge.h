// Connects the selected agent to its live terminal. QML only decides where the terminal goes (TerminalSlot)
// and shows its status; the widget itself lives in TerminalHost above the QQuickWidget.
#pragma once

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
    QString error() const { return m_error; }
    bool exited() const { return m_exited.contains(m_controller->selectedAgentId()); }
    bool starting() const { return m_attaching.contains(m_controller->selectedAgentId()); }
    QString mode() const;
    bool ready() const;

    /// Called by TerminalSlot: where the terminal should be (window coordinates) and whether it may show.
    void setSlot(const QRect &rect, bool visible);
    Q_INVOKABLE void retry();
    Q_INVOKABLE void reattach();
    /// "Bring it here": takes the agent's run from the other window (`yard run --take-over`) into a terminal here.
    Q_INVOKABLE void bringHere();

Q_SIGNALS:
    void statusChanged();
    void slotChanged(const QRect &rect, bool visible);

private:
    void sync();
    /// Starts `yard run` for the session in a terminal here, shown or not. `takeOver` asks Core to stop a run held elsewhere first.
    void attach(const QString &id, bool takeOver = false);
    void terminalWanted(const QString &id);
    void reattachAfterRestart(const QString &id);
    AppController *m_controller;
    TerminalHost *m_host;
    QRect m_rect;
    bool m_visible = false;
    QSet<QString> m_attaching;
    QString m_error;
    QSet<QString> m_exited;
};

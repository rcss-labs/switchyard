#include "terminalbridge.h"

#include <QTimer>

TerminalBridge::TerminalBridge(AppController *controller, TerminalHost *host, QObject *parent)
    : QObject(parent), m_controller(controller), m_host(host)
{
    connect(controller, &AppController::selectedAgentChanged, this, &TerminalBridge::sync);
    connect(controller, &AppController::agentRemoved, this, [this](const QString &id) {
        m_host->dropTerminal(id);
        m_exited.remove(id);
        sync();
    });
    connect(controller, &AppController::connectionStateChanged, this, [this] {
        if (m_controller->connectionState() == QLatin1String("connected") && !m_error.isEmpty()) retry();
    });
    connect(controller, &AppController::terminalWanted, this, &TerminalBridge::terminalWanted);
    connect(host, &TerminalHost::terminalExited, this, [this](const QString &id) {
        // Approving a warned request restarts the agent, which replaces its tmux session and ends our attach client:
        // attach to the new one without a click. Any other end (the owner detached) keeps the Reattach bar.
        // Queued: the host is still iterating its terminals while it emits this, and dropping one now would invalidate that.
        if (!m_controller->directTerminal() && m_controller->restartExpected(id)) { QTimer::singleShot(0, this, [this, id] { reattachAfterRestart(id); }); return; }
        m_exited.insert(id);
        Q_EMIT statusChanged();
    });
}

void TerminalBridge::reattachAfterRestart(const QString &id)
{
    m_exited.remove(id);
    m_host->dropTerminal(id);
    // The new session may not be up yet. Try again after a second; if that attach ends at once, this runs again,
    // for as long as the restart is expected.
    QTimer::singleShot(1000, this, [this, id] {
        if (!m_controller->restartExpected(id)) { m_exited.insert(id); Q_EMIT statusChanged(); return; }
        if (m_host->hasTerminal(id)) return;
        m_error.clear();
        sync(); // attaches when this agent is the one on screen, else when it is next shown
    });
    Q_EMIT statusChanged();
}

QString TerminalBridge::mode() const
{
    if (!m_controller->directTerminal()) return {};
    const QString id = m_controller->selectedAgentId();
    if (id.isEmpty() || m_exited.contains(id) || m_attaching.contains(id) || m_host->hasTerminal(id)) return {};
    const auto agent = m_controller->selectedAgent();
    if (agent.value("state").toString() == QLatin1String("preparing")) return {};
    const QString terminal = agent.value("terminal").toString();
    if (terminal == QLatin1String("wanted")) return QStringLiteral("waiting");
    if (terminal == QLatin1String("live") || terminal == QLatin1String("elsewhere")) return QStringLiteral("elsewhere");
    return QStringLiteral("idle");
}

void TerminalBridge::terminalWanted(const QString &id)
{
    if (m_host->hasTerminal(id)) {
        // A terminal whose program ended is replaced; one that still runs is the answer already.
        if (m_host->isProcessAlive(id) && !m_exited.contains(id)) return;
        m_exited.remove(id);
        m_host->dropTerminal(id);
    }
    attach(id);
}

bool TerminalBridge::ready() const
{
    return m_host->hasTerminal(m_controller->selectedAgentId()) && !exited();
}

void TerminalBridge::setSlot(const QRect &rect, bool visible)
{
    m_rect = rect;
    m_visible = visible;
    Q_EMIT slotChanged(rect, visible);
    sync();
}

void TerminalBridge::sync()
{
    const QString id = m_controller->selectedAgentId();
    const bool show = m_visible && !id.isEmpty();
    // With the direct terminal Core asks for terminals (`terminal_wanted`); a run in another window is not taken
    // without being asked. So a terminal is not started just because the agent is on screen.
    if (show && !m_controller->directTerminal() && !m_host->hasTerminal(id) && !m_attaching.contains(id)) {
        const auto agent = m_controller->selectedAgent();
        // A workspace that is still being prepared has no tmux session to attach to yet.
        if (agent.value("state").toString() != QLatin1String("preparing")) attach(id);
    }
    if (show && m_host->hasTerminal(id)) m_host->showTerminal(id);
    m_host->setVisible(show && m_host->hasTerminal(id) && !m_exited.contains(id));
    Q_EMIT statusChanged();
}

void TerminalBridge::attach(const QString &id, bool takeOver)
{
    if (const QString reason = TerminalHost::unavailableReason(); !reason.isEmpty()) {
        m_error = reason;
        return;
    }
    if (m_attaching.contains(id)) return;
    m_attaching.insert(id);
    m_error.clear();
    Q_EMIT statusChanged();
    m_controller->callRpc(QStringLiteral("sessions.attach_command"), {{"id", id}}, [this, id, takeOver](const sy::RpcResult &r) {
        m_attaching.remove(id);
        if (!r.ok) {
            m_error = r.errorMessage;
        } else {
            QStringList argv;
            for (const auto &v : r.result.toObject().value("argv").toArray()) argv << v.toString();
            if (m_controller->directTerminal() && !argv.isEmpty()) {
                // The terminal runs `yard run <id>`, which claims the launch. yard reads which client it runs for from
                // SWITCHYARD_CLIENT_ID (not a secret); the Konsole part cannot set one, so `env` does.
                if (takeOver) argv << QStringLiteral("--take-over");
                argv = QStringList{QStringLiteral("env"), QStringLiteral("SWITCHYARD_CLIENT_ID=") + m_controller->clientId()} + argv;
            }
            m_error = m_host->ensureTerminal(id, argv);
            if (m_error.isEmpty() && m_controller->restartExpected(id)) {
                // Still alive after a few seconds: the restart is over, so a later end is the owner's own.
                QTimer::singleShot(3000, this, [this, id] { if (m_host->isProcessAlive(id)) m_controller->forgetRestart(id); });
            }
        }
        if (!m_error.isEmpty() && m_controller->restartExpected(id)) // attach_command or the attach itself failed: not up yet
            QTimer::singleShot(1000, this, [this] { m_error.clear(); sync(); });
        sync();
    });
}

void TerminalBridge::retry()
{
    m_error.clear();
    sync();
}

void TerminalBridge::reattach()
{
    const QString id = m_controller->selectedAgentId();
    m_exited.remove(id);
    m_host->dropTerminal(id);
    if (m_controller->directTerminal()) attach(id); // asks for the run again; Core says no when nothing is offered
    sync();
}

void TerminalBridge::bringHere()
{
    const QString id = m_controller->selectedAgentId();
    if (id.isEmpty()) return;
    m_exited.remove(id);
    m_host->dropTerminal(id);
    attach(id, true);
    sync();
}

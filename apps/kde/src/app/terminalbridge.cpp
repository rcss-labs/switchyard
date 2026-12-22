#include "terminalbridge.h"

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
        m_exited.insert(id);
        sync(); // keeps the last screen in view, and tells the page once
    });
}

QString TerminalBridge::mode() const
{
    // A Core without the direct terminal cannot run agents in a terminal here; the tab says so.
    if (m_controller->connectionState() == QLatin1String("connected") && !m_controller->directTerminal()) return QStringLiteral("oldcore");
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
    // Core asks for terminals (`terminal_wanted`); a run in another window is not taken without being asked. So a
    // terminal is not started just because the agent is on screen.
    if (show && m_host->hasTerminal(id)) m_host->showTerminal(id);
    // A program that ended leaves its last screen in view; with no picture of it there is nothing to show.
    m_host->setVisible(show && m_host->hasTerminal(id) && (!m_exited.contains(id) || m_host->hasLastScreen(id)));
    // Told only when what the page shows changes: a new size of the slot must not set the page's own bindings off again.
    const QString status = id + QLatin1Char('|') + mode() + QLatin1Char(ready() ? '1' : '0') + QLatin1Char(exited() ? '1' : '0') + QLatin1Char(starting() ? '1' : '0') + m_error;
    if (status != m_lastStatus) {
        m_lastStatus = status;
        Q_EMIT statusChanged();
    }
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
    sync(); // also remembers that the error is gone, so that the same error is told again
    m_controller->callRpc(QStringLiteral("sessions.attach_command"), {{"id", id}}, [this, id, takeOver](const sy::RpcResult &r) {
        m_attaching.remove(id);
        if (!r.ok) {
            m_error = r.errorMessage;
        } else {
            QStringList argv;
            for (const auto &v : r.result.toObject().value("argv").toArray()) argv << v.toString();
            if (!argv.isEmpty()) {
                // The terminal runs `yard run <id>`, which claims the launch. yard reads which client it runs for from
                // SWITCHYARD_CLIENT_ID (not a secret); the Konsole part cannot set one, so `env` does.
                if (takeOver) argv << QStringLiteral("--take-over");
                argv = QStringList{QStringLiteral("env"), QStringLiteral("SWITCHYARD_CLIENT_ID=") + m_controller->clientId()} + argv;
            }
            m_error = m_host->ensureTerminal(id, argv);
        }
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
    attach(id); // asks for the run again; Core says no when nothing is offered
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

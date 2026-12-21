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
    connect(host, &TerminalHost::terminalExited, this, [this](const QString &id) {
        m_exited.insert(id);
        Q_EMIT statusChanged();
    });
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
    if (show && !m_host->hasTerminal(id) && !m_starting) {
        const auto agent = m_controller->selectedAgent();
        // A workspace that is still being prepared has no tmux session to attach to yet.
        if (agent.value("state").toString() != QLatin1String("preparing")) attach(id);
    }
    if (show && m_host->hasTerminal(id)) m_host->showTerminal(id);
    m_host->setVisible(show && m_host->hasTerminal(id) && !m_exited.contains(id));
    Q_EMIT statusChanged();
}

void TerminalBridge::attach(const QString &id)
{
    if (const QString reason = TerminalHost::unavailableReason(); !reason.isEmpty()) {
        m_error = reason;
        return;
    }
    m_starting = true;
    m_error.clear();
    Q_EMIT statusChanged();
    m_controller->callRpc(QStringLiteral("sessions.attach_command"), {{"id", id}}, [this, id](const sy::RpcResult &r) {
        m_starting = false;
        if (!r.ok) {
            m_error = r.errorMessage;
        } else {
            QStringList argv;
            for (const auto &v : r.result.toObject().value("argv").toArray()) argv << v.toString();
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
    sync();
}

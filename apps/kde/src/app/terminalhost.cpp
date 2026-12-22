#include "terminalhost.h"

#include <KParts/PartLoader>
#include <KParts/ReadOnlyPart>
#include <kde_terminal_interface.h>
#include <KPluginMetaData>
#include <QVBoxLayout>
#include <csignal>
#include <cerrno>

namespace {
KPluginMetaData konsolePartMetaData()
{
    return KPluginMetaData::findPluginById(QStringLiteral("kf6/parts"), QStringLiteral("konsolepart"));
}
} // namespace

TerminalHost::TerminalHost(QWidget *parent) : QStackedWidget(parent)
{
    setObjectName(QStringLiteral("terminalHost"));
    m_poll.setInterval(1000);
    connect(&m_poll, &QTimer::timeout, this, &TerminalHost::pollProcesses);
    m_poll.start();
}

TerminalHost::~TerminalHost()
{
    m_poll.stop();
}

QString TerminalHost::unavailableReason()
{
    if (!konsolePartMetaData().isValid())
        return QStringLiteral("The Konsole KPart (konsolepart) is not installed. Install the konsole-kpart package.");
    return {};
}

QString TerminalHost::ensureTerminal(const QString &agentId, const QStringList &argv)
{
    if (m_terminals.contains(agentId)) return {};
    if (argv.isEmpty()) return QStringLiteral("Core returned an empty attach command");
    if (const QString reason = unavailableReason(); !reason.isEmpty()) return reason;

    auto *page = new QWidget;
    auto *layout = new QVBoxLayout(page);
    layout->setContentsMargins(0, 0, 0, 0);
    const auto loaded = KParts::PartLoader::instantiatePart<KParts::ReadOnlyPart>(konsolePartMetaData(), page, this);
    if (!loaded) {
        delete page;
        return loaded.errorString;
    }
    auto *terminal = qobject_cast<TerminalInterface *>(loaded.plugin);
    if (!terminal) {
        delete page;
        return QStringLiteral("The installed Konsole part does not implement TerminalInterface");
    }
    layout->addWidget(loaded.plugin->widget());
    addWidget(page);
    // Konsole expects argv[0] again as the first argument.
    terminal->startProgram(argv.first(), argv);
    m_terminals.insert(agentId, {page, loaded.plugin, terminal->terminalProcessId(), false, argv});
    if (m_current.isEmpty()) showTerminal(agentId);
    return {};
}

void TerminalHost::showTerminal(const QString &agentId)
{
    const auto it = m_terminals.constFind(agentId);
    if (it == m_terminals.constEnd()) return;
    m_current = agentId;
    setCurrentWidget(it->page);
    if (it->part) if (auto *w = it->part->widget()) w->setFocus();
}

void TerminalHost::dropTerminal(const QString &agentId)
{
    const auto it = m_terminals.find(agentId);
    if (it == m_terminals.end()) return;
    const Terminal t = *it;
    m_terminals.erase(it);
    if (m_current == agentId) m_current.clear();
    removeWidget(t.page);
    delete t.part;
    delete t.page;
}

int TerminalHost::processId(const QString &agentId) const
{
    const auto it = m_terminals.constFind(agentId);
    if (it == m_terminals.constEnd()) return 0;
    // Once known the pid is kept: asking a Konsole part whose program just ended (its session is already gone, the part is
    // not yet deleted) crashes inside Konsole. Found by tests/tst_e2e_direct.cpp.
    if (it->pid > 0) return it->pid;
    auto *terminal = it->part ? qobject_cast<TerminalInterface *>(it->part.data()) : nullptr;
    if (!terminal) return it->pid; // part already gone: last known pid
    const int pid = terminal->terminalProcessId();
    return pid > 0 ? pid : it->pid;
}

bool TerminalHost::isProcessAlive(const QString &agentId) const
{
    const int pid = processId(agentId);
    return pid > 0 && (::kill(pid, 0) == 0 || errno == EPERM);
}

void TerminalHost::pollProcesses()
{
    for (auto it = m_terminals.begin(); it != m_terminals.end(); ++it) {
        if (it->exited) continue;
        const int pid = processId(it.key());
        if (pid > 0) it->pid = pid;
        const bool partGone = it->part.isNull();
        if (pid <= 0 && !partGone) continue; // not started yet
        if (partGone || (::kill(pid, 0) != 0 && errno == ESRCH)) {
            it->exited = true;
            Q_EMIT terminalExited(it.key());
        }
    }
}

bool TerminalHost::sendInput(const QString &agentId, const QString &text)
{
    const auto it = m_terminals.constFind(agentId);
    auto *terminal = it != m_terminals.constEnd() && it->part ? qobject_cast<TerminalInterface *>(it->part.data()) : nullptr;
    if (!terminal) return false;
    terminal->sendInput(text);
    return true;
}

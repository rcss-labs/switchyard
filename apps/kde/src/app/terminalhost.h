// Hosts one live Konsole KPart per agent in a QStackedWidget. Switching agents only changes the visible
// page: the part and the `yard attach` process behind it keep running, so no terminal is killed or restarted.
#pragma once

#include <QHash>
#include <QPointer>
#include <QStackedWidget>
#include <QStringList>
#include <QTimer>

namespace KParts { class ReadOnlyPart; }

class TerminalHost : public QStackedWidget {
    Q_OBJECT
public:
    explicit TerminalHost(QWidget *parent = nullptr);
    ~TerminalHost() override;

    /// Empty when the Konsole KPart can be loaded; otherwise a human-readable reason (shown in the UI).
    static QString unavailableReason();

    /// Creates the terminal for `agentId` running `argv` (program first), unless one already exists.
    /// Returns an error message, or an empty string on success.
    QString ensureTerminal(const QString &agentId, const QStringList &argv);
    bool hasTerminal(const QString &agentId) const { return m_terminals.contains(agentId); }
    /// The program and arguments the terminal was started with (empty when there is none), for the tests.
    QStringList argvOf(const QString &agentId) const { return m_terminals.value(agentId).argv; }
    void showTerminal(const QString &agentId);
    QString currentAgent() const { return m_current; }
    /// Removes the terminal widget (used when an agent is removed or the user reattaches).
    void dropTerminal(const QString &agentId);
    /// Pid of the program started in the terminal, 0 when unknown.
    int processId(const QString &agentId) const;
    bool isProcessAlive(const QString &agentId) const;
    /// Types `text` into the agent's terminal as if the owner did (the end-to-end tests use it). False without a terminal.
    bool sendInput(const QString &agentId, const QString &text);
    QStringList agents() const { return m_terminals.keys(); }

Q_SIGNALS:
    /// The program in the terminal ended (for example the user detached from tmux).
    void terminalExited(const QString &agentId);

private:
    struct Terminal { QWidget *page = nullptr; QPointer<KParts::ReadOnlyPart> part; // Konsole deletes the part itself when its program exits
                     int pid = 0; bool exited = false; QStringList argv; };
    void pollProcesses();
    QHash<QString, Terminal> m_terminals;
    QString m_current;
    QTimer m_poll;
};

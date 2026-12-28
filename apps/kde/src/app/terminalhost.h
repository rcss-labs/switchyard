// Hosts one live Konsole KPart per agent in a QStackedWidget. Switching agents only changes the visible
// page: the part and the `yard run` process behind it keep running, so no terminal is killed or restarted.
#pragma once

#include <QHash>
#include <QPointer>
#include <QPixmap>
#include <QStackedWidget>
#include <QStringList>
#include <QTimer>
#include <functional>
#include <optional>

class QMimeData;

#include "models/questionscontroller.h"

namespace KParts { class ReadOnlyPart; }
class QScrollBar;

class TerminalHost : public QStackedWidget, public sy::AnswerTerminals {
    Q_OBJECT
public:
    explicit TerminalHost(QWidget *parent = nullptr);
    ~TerminalHost() override;

    /// Empty when the Konsole KPart can be loaded; otherwise a human-readable reason (shown in the UI).
    static QString unavailableReason();

    /// What runs in a terminal of no agent: the owner's login shell on this computer, in `folder`. The variables of
    /// an agent are not in its environment: SWITCHYARD_* but the socket, and when this app was started from an agent's terminal
    /// (SWITCHYARD_SESSION_ID is set) everything but what a shell and a desktop need, as the agent's credentials have names of their own.
    static QStringList shellArgv(const QString &folder);
    /// Whether a program other than the shell runs in the terminal; empty when the app cannot tell.
    std::optional<bool> programRuns(const QString &agentId) const;
    /// Creates the terminal for `agentId` running `argv` (program first), unless one already exists.
    /// Returns an error message, or an empty string on success.
    QString ensureTerminal(const QString &agentId, const QStringList &argv);
    bool hasTerminal(const QString &agentId) const { return m_terminals.contains(agentId); }
    /// The program and arguments the terminal was started with (empty when there is none), for the tests.
    QStringList argvOf(const QString &agentId) const { return m_terminals.value(agentId).argv; }
    /// `keyboard` false: only brought on top, the keys stay where they are.
    void showTerminal(const QString &agentId, bool keyboard = true);
    QString currentAgent() const { return m_current; }
    /// How often a picture of a terminal was taken, for the tests.
    int picturesTaken() const { return m_pictures; }
    /// Removes the terminal widget (used when an agent is removed or the user reattaches).
    void dropTerminal(const QString &agentId);
    /// Pid of the program started in the terminal, 0 when unknown.
    int processId(const QString &agentId) const;
    bool isProcessAlive(const QString &agentId) const;
    /// Types `text` into the agent's terminal as if the owner did (the end-to-end tests use it). False without a terminal.
    bool sendInput(const QString &agentId, const QString &text);
    QStringList agents() const { return m_terminals.keys(); }
    // Answering from the orange bar (sy::AnswerTerminals).
    quint64 typable(const QString &agentId) const override;
    void type(const QString &agentId, const QString &bytes) override { sendInput(agentId, bytes); }
    sy::TerminalUse use(const QString &agentId) const override { return m_terminals.value(agentId).use; }
    void showAsked(const QString &agentId, const QString &needle) override;
    /// What the terminal holds, scrollback first, one entry a row; empty when it cannot be read.
    QStringList rows(const QString &agentId) const;
    QStringList screen(const QString &agentId) const override;
    /// The bar that scrolls the terminal (Konsole keeps one also when it is not shown), and the view it belongs to.
    QScrollBar *scrollBar(const QString &agentId) const;
    QWidget *display(const QString &agentId) const;
    /// Whether a picture of the screen the terminal had is kept (it is shown in place of a program that ended).
    bool hasLastScreen(const QString &agentId) const { return !m_terminals.value(agentId).lastScreen.isNull(); }
    bool hasEnded(const QString &agentId) const { return m_terminals.value(agentId).exited; }
    /// Whether files dropped or pasted on this agent's terminal are copied to it; unset: all stays Konsole's.
    std::function<bool(const QString &agentId)> takesFiles;
    /// Whether a question or dialog of the agent is open: a Return there sends no line.
    std::function<bool(const QString &agentId)> asks;

Q_SIGNALS:
    /// The program in the terminal ended (the agent ended, or the owner closed it).
    void terminalExited(const QString &agentId);
    /// The owner pressed Enter, `y` or a digit in the terminal on screen; never for what is typed for them.
    void ownerAnswerKey(const QString &agentId);
    /// The owner dropped or pasted files or a picture on the terminal on screen. `data` lives for the call only.
    void filesGiven(const QString &agentId, const QMimeData *data);

private:
    struct Terminal { QWidget *page = nullptr; QPointer<KParts::ReadOnlyPart> part; // Konsole deletes the part itself when its program exits
                     int pid = 0; bool exited = false; QStringList argv; QPixmap lastScreen; quint64 serial = 0; sy::TerminalUse use = {};
                     bool pasted = false;    ///< the app's text stands in the line: its Return would send it
                     bool backslash = false; ///< the line ends in one: a Return only breaks it
    };
    /// Notes what the owner puts into a terminal of this app.
    void noteInput(QObject *watched, QEvent *event);
    void pollProcesses();
    void rememberScreen();
    void showLastScreen(const QString &agentId);
    bool eventFilter(QObject *watched, QEvent *event) override;
    /// True when the event is a drop or paste of files that was taken.
    bool takeFiles(QObject *watched, QEvent *event);
    QHash<QString, Terminal> m_terminals;
    QString m_current;
    quint64 m_serial = 0;
    int m_pictures = 0;
    bool m_grabbing = false; // taking a picture paints too
    QTimer m_poll;
    QTimer m_snapshot; // started by a paint, so that nothing is drawn twice while nothing changes; keeps a picture of the screen shown, for when the program ends and Konsole closes its view
};

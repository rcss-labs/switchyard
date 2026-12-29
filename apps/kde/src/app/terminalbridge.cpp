#include "terminalbridge.h"

#include <QApplication>
#include <QFontMetrics>
#include <QQuickItem>
#include <QQuickWidget>
#include <QQuickWindow>
#include <QScreen>
#include <QToolTip>

#include "models/plainterminals.h"

TerminalBridge::TerminalBridge(AppController *controller, TerminalHost *host, QObject *parent)
    : QObject(parent), m_controller(controller), m_host(host)
{
    connect(controller, &AppController::selectedAgentChanged, this, &TerminalBridge::sync);
    connect(controller->shells(), &sy::PlainTerminals::selectedChanged, this, &TerminalBridge::sync);
    // However a panel is closed, typing goes to the agent again.
    connect(controller, &AppController::panelChanged, this, [this] {
        // Not when it closes for another agent: sync decides about that one's terminal.
        if (m_controller->panel().isEmpty() && !m_controller->question()->open() && m_host->currentAgent() == current()) focusTerminal();
    });
    // The dropdown of the orange bar, too.
    sy::QuestionsController *question = controller->question();
    question->setTerminals(host);
    sy::AttachmentsController *attachments = controller->attachments();
    attachments->setTerminals(host);
    controller->bundles()->setTerminals(host);
    host->asks = [question](const QString &id) { return question->dialogOpen(id); };
    // A terminal of no agent has no files to give to an agent: its paste and drops stay Konsole's own.
    host->takesFiles = [attachments, shells = controller->shells()](const QString &id) { return !shells->has(id) && attachments->wants(id); };
    connect(host, &TerminalHost::filesGiven, attachments, &sy::AttachmentsController::give);
    connect(question, &sy::QuestionsController::openChanged, this, [this, question] {
        // Gone by itself while the owner was typing in it: the rest of the sentence must not reach the terminal.
        if (!question->open() && !question->closedByOwner() && !m_host->isAncestorOf(QApplication::focusWidget())) m_holding = true;
        else {
            m_holding = false;
            if (!question->open() && m_controller->panel().isEmpty()) focusTerminal();
        }
    });
    // Until the owner goes there themselves.
    connect(qApp, &QApplication::focusChanged, this, [this](QWidget *, QWidget *now) {
        if (now && m_host->isAncestorOf(now)) m_holding = false;
    });
    connect(host, &TerminalHost::ownerAnswerKey, question, &sy::QuestionsController::ownerAnsweredInTerminal);
    connect(controller, &AppController::agentRemoved, this, [this](const QString &id) {
        m_host->dropTerminal(id);
        m_exited.remove(id);
        m_errors.remove(id);
        sync();
    });
    connect(controller, &AppController::connectionStateChanged, this, [this] {
        // What failed for the old connection is not said of the new one.
        if (m_controller->connectionState() != QLatin1String("connected") || m_errors.isEmpty()) return;
        m_errors.clear();
        sync();
    });
    connect(controller, &AppController::terminalWanted, this, &TerminalBridge::terminalWanted);
    connect(host, &TerminalHost::terminalExited, this, [this](const QString &id) {
        m_exited.insert(id);
        m_controller->shells()->setOpen(id, false);
        sync(); // keeps the last screen in view, and tells the page once
    });
}

QString TerminalBridge::current() const
{
    const QString shell = m_controller->shells()->selected();
    return shell.isEmpty() ? m_controller->selectedAgentId() : shell;
}

QString TerminalBridge::mode() const
{
    if (!m_controller->shells()->selected().isEmpty()) return {};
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
        // Replaced under the owner's words, as by a switch from elsewhere: the new one must not take the keyboard.
        if (id == current() && typingInScene()) {
            m_holding = true;
            m_replaced = id;
        }
        m_exited.remove(id);
        m_host->dropTerminal(id);
    }
    attach(id);
}

bool TerminalBridge::ready() const
{
    return m_host->hasTerminal(current()) && !exited();
}

void TerminalBridge::setSlot(const QRect &rect, bool visible, int covered, int coveredTop, const void *from)
{
    // The slot of a page that is left says so when the one of the next page may have said it already.
    if (visible) m_slotOwner = from;
    else if (m_slotOwner && from != m_slotOwner) return;
    else m_slotOwner = nullptr;
    const bool moved = rect != m_rect || visible != m_visible;
    if (!moved && covered == m_covered && coveredTop == m_coveredTop) return;
    m_coveredTop = coveredTop;
    m_rect = rect;
    m_visible = visible;
    m_covered = covered;
    Q_EMIT slotChanged(rect, visible, covered, coveredTop);
    if (moved) sync(); // a panel that only slides over the terminal changes nothing about it
}

void TerminalBridge::focusTerminal()
{
    if (m_host->isVisible() && m_host->hasTerminal(current())) m_host->showTerminal(current());
}

bool TerminalBridge::typingInScene() const
{
    const auto *scene = qobject_cast<QQuickWidget *>(m_scene);
    if (!scene || QApplication::focusWidget() != scene) return false;
    const QQuickItem *item = scene->quickWindow()->activeFocusItem();
    return item && item->property("cursorPosition").isValid() && !item->property("readOnly").toBool();
}

void TerminalBridge::showToolTip(const QString &text, qreal x, qreal y)
{
    const QFontMetrics metrics(QToolTip::font());
    int width = 0;
    for (const QString &line : text.split(QLatin1Char('\n'))) width = qMax(width, metrics.horizontalAdvance(line));
    // Qt puts a tooltip right of and below the point it is given.
    QPoint at(qRound(x) - width - 24, qRound(y) - 16);
    if (const QScreen *screen = QGuiApplication::screenAt(QPoint(qRound(x), qRound(y)))) at.setX(qMax(at.x(), screen->availableGeometry().left()));
    QToolTip::showText(at, text, m_scene);
}

void TerminalBridge::hideToolTip() { QToolTip::hideText(); }

void TerminalBridge::sync()
{
    const QString id = current();
    // A shell starts when its row is opened, not before.
    if (m_visible && m_controller->shells()->has(id) && !m_host->hasTerminal(id) && !m_exited.contains(id) && !m_errors.contains(id)) startShell(id);
    const bool show = m_visible && !id.isEmpty();
    // Core asks for terminals (`terminal_wanted`); a run in another window is not taken without being asked. So a
    // terminal is not started just because the agent is on screen.
    const bool has = show && m_host->hasTerminal(id);
    // A program that ended leaves its last screen in view; with no picture of it there is nothing to show.
    const bool visible = has && (!m_exited.contains(id) || m_host->hasLastScreen(id));
    // The keyboard goes to the terminal for another agent, or when the terminal comes into view; never because it only
    // moved: the owner may be writing above it, and the words would go to the agent. Closing a panel or the dropdown gives
    // it back by itself (above).
    if (visible && m_overPaused) {
        m_overPaused = false;
        if (typingInScene()) m_holding = true; // until the owner goes to the terminal
    }
    const bool appears = visible && m_host->isHidden() && m_controller->panel().isEmpty() && !m_controller->question()->open() && !m_holding;
    const bool another = has && m_host->currentAgent() != id;
    // Given to the window first: a widget that hides with the keyboard passes it on like Tab, to the first button.
    if (!visible && m_scene && m_host->isAncestorOf(QApplication::focusWidget())) m_scene->setFocus(Qt::OtherFocusReason);
    m_host->setVisible(visible);
    // Under a panel or the dropdown the keys are theirs, also when the terminal is another agent's by now.
    if (another || appears)
        m_host->showTerminal(id, id != std::exchange(m_replaced, QString()) && m_controller->panel().isEmpty() && !m_controller->question()->open());
    // Told only when what the page shows changes: a new size of the slot must not set the page's own bindings off again.
    const QString status = id + QLatin1Char('|') + mode() + QLatin1Char(ready() ? '1' : '0') + QLatin1Char(exited() ? '1' : '0') + QLatin1Char(starting() ? '1' : '0') + error();
    if (status != m_lastStatus) {
        m_lastStatus = status;
        Q_EMIT statusChanged();
        m_controller->question()->terminalsChanged();
    }
}

void TerminalBridge::attach(const QString &id, bool takeOver)
{
    if (const QString reason = TerminalHost::unavailableReason(); !reason.isEmpty()) {
        m_errors.insert(id, {reason, takeOver});
        return;
    }
    if (m_attaching.contains(id)) return;
    m_attaching.insert(id);
    m_errors.remove(id);
    sync(); // also remembers that the error is gone, so that the same error is told again
    m_controller->callRpc(QStringLiteral("sessions.attach_command"), {{"id", id}}, [this, id, takeOver](const sy::RpcResult &r) {
        m_attaching.remove(id);
        QString failure;
        if (!r.ok) {
            failure = r.errorMessage;
        } else {
            QStringList argv;
            for (const auto &v : r.result.toObject().value("argv").toArray()) argv << v.toString();
            if (!argv.isEmpty()) {
                // The terminal runs `yard run <id>`, which claims the launch. yard reads which client it runs for from
                // SWITCHYARD_CLIENT_ID (not a secret); the Konsole part cannot set one, so `env` does.
                if (takeOver) argv << QStringLiteral("--take-over");
                argv = QStringList{QStringLiteral("env"), QStringLiteral("SWITCHYARD_CLIENT_ID=") + m_controller->clientId()} + argv;
            }
            failure = m_host->ensureTerminal(id, argv);
        }
        if (!failure.isEmpty()) m_errors.insert(id, {failure, takeOver});
        sync();
    });
}

void TerminalBridge::retry()
{
    if (!m_controller->shells()->selected().isEmpty()) {
        m_errors.remove(m_controller->shells()->selected());
        sync();
        return;
    }
    const QString id = m_controller->selectedAgentId();
    if (!id.isEmpty()) attach(id, m_errors.value(id).takeOver);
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

void TerminalBridge::startShell(const QString &id)
{
    sy::PlainTerminals *shells = m_controller->shells();
    if (shells->folderMissing(id)) { shells->recheck(); return; } // the row says so, and offers the home folder
    if (const QString reason = TerminalHost::unavailableReason(); !reason.isEmpty()) {
        m_errors.insert(id, {reason, false});
        return;
    }
    const QString failure = m_host->ensureTerminal(id, TerminalHost::shellArgv(shells->folderOf(id)));
    if (failure.isEmpty()) shells->setOpen(id, true);
    else m_errors.insert(id, {failure, false});
}

void TerminalBridge::restartShell()
{
    const QString id = m_controller->shells()->selected();
    if (id.isEmpty()) return;
    m_exited.remove(id);
    m_errors.remove(id);
    m_host->dropTerminal(id);
    m_controller->shells()->setOpen(id, false);
    sync();
    focusTerminal(); // typing goes to the new shell, as the owner pressed a button of this page
}

void TerminalBridge::closeShell(const QString &id)
{
    if (!m_controller->shells()->has(id)) return;
    m_host->dropTerminal(id);
    m_exited.remove(id);
    m_errors.remove(id);
    m_controller->shells()->remove(id); // also takes it off the screen
    sync();
}

bool TerminalBridge::closeNeedsAsking(const QString &id) const
{
    if (!m_host->hasTerminal(id) || m_exited.contains(id)) return false;
    return m_host->programRuns(id).value_or(true); // when it cannot be told, it asks
}

void TerminalBridge::useHomeFolder(const QString &id)
{
    m_controller->shells()->useHome(id);
    sync();
}

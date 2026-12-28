#include "terminalhost.h"

#include "models/attachments.h"

#include <QClipboard>
#include <QDir>
#include <QFile>
#include <QDropEvent>
#include <QGuiApplication>
#include <QMimeData>

#include <KParts/PartLoader>
#include <KParts/ReadOnlyPart>
#include <kde_terminal_interface.h>
#include <KPluginMetaData>
#include <QAccessible>
#include <QProcessEnvironment>
#include <QCoreApplication>
#include <QKeyEvent>
#include <QScrollBar>
#include <QEvent>
#include <QLabel>
#include <QRegularExpression>
#include <QScopedValueRollback>
#include <QVBoxLayout>
#include <csignal>
#include <cerrno>
#include <pwd.h>
#include <unistd.h>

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
    m_snapshot.setSingleShot(true);
    m_snapshot.setInterval(300); // at most this often while output keeps coming
    connect(&m_snapshot, &QTimer::timeout, this, &TerminalHost::rememberScreen);
    qApp->installEventFilter(this); // to keep Konsole's size hint from showing
}

TerminalHost::~TerminalHost()
{
    m_poll.stop();
    m_snapshot.stop();
}

void TerminalHost::rememberScreen()
{
    const auto it = m_terminals.find(m_current);
    if (it == m_terminals.end() || it->exited || !it->part || !isVisible() || window()->isMinimized()) return;
    QWidget *view = it->part->widget();
    if (!view || !view->isVisible() || view->width() < 20 || view->height() < 20) return;
    const QScopedValueRollback grabbing(m_grabbing, true);
    it->lastScreen = view->grab();
    ++m_pictures;
}

void TerminalHost::showLastScreen(const QString &agentId)
{
    const auto it = m_terminals.find(agentId);
    if (it == m_terminals.end() || it->lastScreen.isNull() || !it->page) return;
    // The picture goes where the terminal was; the page keeps its size whatever the picture is.
    auto *label = new QLabel(it->page);
    label->setObjectName(QStringLiteral("lastScreen"));
    label->setPixmap(it->lastScreen);
    label->setAlignment(Qt::AlignTop | Qt::AlignLeft);
    label->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Ignored);
    label->setMinimumSize(1, 1);
    if (it->part && it->part->widget()) it->part->widget()->hide();
    it->page->layout()->addWidget(label);
    label->show();
}

bool TerminalHost::takeFiles(QObject *watched, QEvent *event)
{
    const auto type = event->type();
    const bool drag = type == QEvent::DragEnter || type == QEvent::DragMove || type == QEvent::Drop;
    if (!drag && type != QEvent::ShortcutOverride && type != QEvent::KeyPress) return false;
    auto *widget = qobject_cast<QWidget *>(watched);
    const auto it = m_terminals.constFind(m_current);
    if (!widget || !takesFiles || it == m_terminals.constEnd() || !it->page) return false;
    if (widget != it->page && !it->page->isAncestorOf(widget)) return false;
    if (drag) {
        auto *drop = static_cast<QDropEvent *>(event); // DragEnter and DragMove are drop events too
        if (!sy::carriesFiles(drop->mimeData()) || !takesFiles(m_current)) return false;
        drop->setDropAction(Qt::CopyAction);
        drop->accept();
        if (type == QEvent::Drop) Q_EMIT filesGiven(m_current, drop->mimeData());
        return true;
    }
    // Konsole's paste. Its Ctrl+V is a key for the program and stays one.
    auto *key = static_cast<QKeyEvent *>(event);
    if (key->key() != Qt::Key_V || (key->modifiers() & ~Qt::KeypadModifier) != (Qt::ControlModifier | Qt::ShiftModifier)) return false;
    const QMimeData *data = QGuiApplication::clipboard()->mimeData();
    if (!sy::carriesFiles(data) || !takesFiles(m_current)) return false;
    // Accepted before the shortcut: the key then comes here as a key press.
    if (type == QEvent::ShortcutOverride) key->accept();
    else if (!key->isAutoRepeat()) Q_EMIT filesGiven(m_current, data);
    return true;
}

void TerminalHost::noteInput(QObject *watched, QEvent *event)
{
    bool isReturn = false, plain = false, backslash = false;
    switch (event->type()) {
    case QEvent::KeyPress:
    case QEvent::ShortcutOverride: {
        const auto *key = static_cast<QKeyEvent *>(event);
        const int k = key->key();
        if (k == Qt::Key_Shift || k == Qt::Key_Control || k == Qt::Key_Alt || k == Qt::Key_AltGr || k == Qt::Key_Meta || k == Qt::Key_CapsLock) return;
        // With a modifier, Return is a new line in the prompt.
        isReturn = k == Qt::Key_Return || k == Qt::Key_Enter;
        plain = !(key->modifiers() & ~Qt::KeypadModifier);
        backslash = key->text() == QLatin1String("\\");
        break;
    }
    case QEvent::InputMethod: {
        const auto *input = static_cast<QInputMethodEvent *>(event);
        if (input->commitString().isEmpty() && input->preeditString().isEmpty()) return;
        backslash = input->commitString().endsWith(QLatin1Char('\\'));
        break;
    }
    case QEvent::MouseButtonPress: {
        const auto button = static_cast<QMouseEvent *>(event)->button();
        if (button != Qt::MiddleButton && button != Qt::RightButton) return; // they paste, or offer to
        break;
    }
    case QEvent::Drop:
    case QEvent::Wheel:
        break;
    default:
        return;
    }
    auto *widget = qobject_cast<QWidget *>(watched);
    if (!widget) return;
    for (auto it = m_terminals.begin(); it != m_terminals.end(); ++it) {
        if (!it->page || (widget != it->page && !it->page->isAncestorOf(widget))) continue;
        // Without a scrollback the wheel is sent to the program as arrow keys; with one it only scrolls the view.
        const QScrollBar *bar = event->type() == QEvent::Wheel ? scrollBar(it.key()) : nullptr;
        if (bar && bar->maximum() > 0) return;
        ++it->use.inputs;
        it->use.inputAt = QDateTime::currentDateTimeUtc();
        it->use.lastWasReturn = isReturn && plain && !it->backslash && !(asks && asks(it.key()));
        it->pasted = false;
        // A Return leaves it: the same key arrives more than once, and after a new line nothing is certain.
        if (!isReturn) it->backslash = backslash;
        return;
    }
}

bool TerminalHost::eventFilter(QObject *watched, QEvent *event)
{
    noteInput(watched, event);
    // The view draws what the program wrote: only then is there something new to keep.
    if (event->type() == QEvent::Paint && !m_grabbing && !m_snapshot.isActive()) {
        const auto *widget = qobject_cast<QWidget *>(watched);
        const auto it = m_terminals.constFind(m_current);
        if (widget && it != m_terminals.constEnd() && it->page && it->page->isAncestorOf(widget)) m_snapshot.start();
    }
    if (takeFiles(watched, event)) return true;
    // What the owner does in the terminal on screen. Text typed for them goes to the program, not through here.
    if (event->type() == QEvent::KeyPress && !m_current.isEmpty() && watched == display(m_current)) {
        const auto *key = static_cast<QKeyEvent *>(event);
        const bool plain = !(key->modifiers() & (Qt::ControlModifier | Qt::AltModifier | Qt::MetaModifier)) && !key->isAutoRepeat();
        const int k = key->key();
        if (plain && (k == Qt::Key_Return || k == Qt::Key_Enter || k == Qt::Key_Y || (k >= Qt::Key_0 && k <= Qt::Key_9)))
            Q_EMIT ownerAnswerKey(m_current);
    }
    // Konsole shows "Size: 96 x 40" for a moment after each resize. It is a label (in a box of its own) made by the
    // terminal's view; this window is not a terminal emulator, so it is hidden as it appears.
    if (event->type() == QEvent::Show) {
        auto *label = qobject_cast<QLabel *>(watched);
        if (label && isAncestorOf(label) && label->objectName() != QLatin1String("lastScreen")) {
            static const QRegularExpression hint(QStringLiteral("^\\D{0,24}\\d+\\s*[x\u00d7]\\s*\\d+\\s*$"));
            if (hint.match(label->text()).hasMatch()) {
                QWidget *box = label->parentWidget();
                const bool ownBox = box && box != this && box->findChildren<QWidget *>(QString(), Qt::FindDirectChildrenOnly).size() == 1
                                    && !QByteArray(box->metaObject()->className()).contains("Display");
                QTimer::singleShot(0, label, [label, box, ownBox] { label->hide(); if (ownBox) box->hide(); });
            }
        }
    }
    return QStackedWidget::eventFilter(watched, event);
}

QString TerminalHost::unavailableReason()
{
    if (!konsolePartMetaData().isValid())
        return QStringLiteral("The Konsole KPart (konsolepart) is not installed. Install the konsole-kpart package.");
    return {};
}

namespace {
/// Konsole expands $NAME in every argument of a program, so a folder is handed over as octal escapes: no dollar sign in it.
QString octalEscaped(const QString &text)
{
    QString out;
    for (const char byte : text.toUtf8()) out += QStringLiteral("\\0%1").arg(uchar(byte), 3, 8, QLatin1Char('0'));
    return out;
}

/// Whether another process than the shell itself is in the shell's session: a job in the background or a stopped one.
/// Empty when /proc cannot be read.
std::optional<bool> otherProcessInSession(int shell)
{
    QDir proc(QStringLiteral("/proc"));
    if (!proc.exists()) return std::nullopt;
    bool read = false;
    for (const QString &entry : proc.entryList(QDir::Dirs | QDir::NoDotAndDotDot)) {
        bool number = false;
        const int pid = entry.toInt(&number);
        if (!number || pid == shell) continue;
        QFile stat(QStringLiteral("/proc/") + entry + QStringLiteral("/stat"));
        if (!stat.open(QIODevice::ReadOnly)) continue; // gone meanwhile, or not ours to read
        read = true;
        // "pid (name) state ppid pgrp session ...": the name may hold spaces and brackets, so read from its last bracket.
        const QByteArray line = stat.readAll();
        const QList<QByteArray> fields = line.mid(line.lastIndexOf(')') + 2).split(' ');
        if (fields.size() > 3 && fields[0] != "Z" && fields[3].toInt() == shell) return true;
    }
    if (!read) return std::nullopt;
    return false;
}
} // namespace

QStringList TerminalHost::shellArgv(const QString &folder)
{
    QString shell;
    if (const passwd *entry = getpwuid(getuid()); entry && entry->pw_shell) shell = QString::fromLocal8Bit(entry->pw_shell);
    if (shell.isEmpty()) shell = qEnvironmentVariable("SHELL");
    if (shell.isEmpty()) shell = QStringLiteral("/bin/sh");
    QStringList argv{QStringLiteral("env")};
    const QProcessEnvironment environment = QProcessEnvironment::systemEnvironment();
    // Konsole sets these for its program after this app's own environment is read: they are never taken out.
    const auto terminalsOwn = [](const QString &name) {
        return name == QLatin1String("TERM") || name == QLatin1String("COLORTERM") || name == QLatin1String("COLORFGBG") || name.startsWith(QLatin1String("KONSOLE_"));
    };
    if (environment.contains(QStringLiteral("SWITCHYARD_SESSION_ID"))) {
        // This app was opened from an agent's terminal: its credentials have names of their own (AWS_CONFIG_FILE, tokens),
        // so only what a shell and a desktop need is taken over, and nothing else.
        static const QStringList kept{"HOME", "USER", "LOGNAME", "SHELL", "TMPDIR", "PATH", "LANG", "LC_ALL", "LC_CTYPE", "SSH_AUTH_SOCK",
                                      "SWITCHYARD_SOCKET", "DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY", "DBUS_SESSION_BUS_ADDRESS"};
        // Removed one by one, not `env -i`: Konsole adds TERM and the like to the program's environment itself.
        for (const QString &name : environment.keys())
            if (!kept.contains(name) && !name.startsWith(QLatin1String("XDG_")) && !terminalsOwn(name)) argv << QStringLiteral("-u") << name;
    } else {
        // The variables of an agent, except the way to Core, which the owner's own `yard` may use.
        for (const QString &name : environment.keys())
            if (name.startsWith(QLatin1String("SWITCHYARD_")) && name != QLatin1String("SWITCHYARD_SOCKET")) argv << QStringLiteral("-u") << name;
    }
    // The folder is an argument that the shell decodes (the trailing newlines of a name survive the `x`).
    argv << QStringLiteral("/bin/sh") << QStringLiteral("-c")
         << QStringLiteral("set -- \"$(printf %b \"$1\"; echo x)\" \"$@\"; cd -- \"${1%x}\" && shift 2 && exec \"$@\"") << QStringLiteral("sh")
         << octalEscaped(folder) << shell << QStringLiteral("-l");
    return argv;
}

std::optional<bool> TerminalHost::programRuns(const QString &agentId) const
{
    const auto it = m_terminals.constFind(agentId);
    if (it == m_terminals.constEnd() || it->exited || !it->part) return std::nullopt;
    const int shell = processId(agentId);
    // As processId says: Konsole must not be asked about a session that just ended.
    if (shell <= 0 || !isProcessAlive(agentId)) return std::nullopt;
    auto *terminal = qobject_cast<TerminalInterface *>(it->part.data());
    if (!terminal) return std::nullopt;
    // Konsole says -1 when the shell itself is in front. It asks the pty, so a program of another user (sudo, top as root)
    // is seen as well as the owner's own.
    if (terminal->foregroundProcessId() != -1) return true;
    // A job in the background or a stopped one is not in front: the shell's session holds it.
    return otherProcessInSession(shell);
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
    const QDateTime started = QDateTime::currentDateTimeUtc();
    m_terminals.insert(agentId, {page, loaded.plugin, terminal->terminalProcessId(), false, argv, {}, ++m_serial, {started, {}, false, 0}});
    if (m_current.isEmpty()) showTerminal(agentId, false); // whoever shows it knows whether a panel has the keys
    return {};
}

void TerminalHost::showTerminal(const QString &agentId, bool keyboard)
{
    const auto it = m_terminals.constFind(agentId);
    if (it == m_terminals.constEnd()) return;
    m_current = agentId;
    setCurrentWidget(it->page);
    if (keyboard && it->part) if (auto *w = it->part->widget()) w->setFocus();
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
            showLastScreen(it.key());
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
    // Text the app puts into the line stands there until a Return. Its other keys answer dialogs.
    Terminal &t = m_terminals[agentId];
    const QLatin1String start("\x1b[200~"), end("\x1b[201~");
    if (text.startsWith(start)) {
        t.use.inputAt = QDateTime::currentDateTimeUtc();
        t.use.lastWasReturn = false;
        ++t.use.inputs;
        t.pasted = true;
        t.backslash = (text.endsWith(end) ? text.chopped(end.size()) : text).endsWith(QLatin1Char('\\'));
    } else {
        // Only the Return after the app's own paste sends a line; without one it answers what is asked.
        if (text == QLatin1String("\r") && t.pasted && !t.backslash && !(asks && asks(agentId))) t.use.lastWasReturn = true;
        t.pasted = false;
    }
    return true;
}

QWidget *TerminalHost::display(const QString &agentId) const
{
    const auto it = m_terminals.constFind(agentId);
    if (it == m_terminals.constEnd() || it->exited || !it->part || !it->part->widget()) return nullptr;
    const auto widgets = it->part->widget()->findChildren<QWidget *>();
    for (QWidget *w : widgets)
        if (qstrcmp(w->metaObject()->className(), "Konsole::TerminalDisplay") == 0) return w;
    return nullptr;
}

QScrollBar *TerminalHost::scrollBar(const QString &agentId) const
{
    QWidget *view = display(agentId);
    return view ? view->findChild<QScrollBar *>() : nullptr;
}

quint64 TerminalHost::typable(const QString &agentId) const
{
    const auto it = m_terminals.constFind(agentId);
    return it != m_terminals.constEnd() && !it->exited && it->part && isProcessAlive(agentId) ? it->serial : 0;
}

namespace {
/// The rows from `first` to before `end`, the scrollback counted; the screen begins at the scroll bar's maximum.
QStringList readRows(QWidget *view, const QScrollBar *bar, int first, int end)
{
    // Konsole's view offers its text to screen readers, the scrollback included, by line and column.
    auto *accessible = view ? QAccessible::queryAccessibleInterface(view) : nullptr;
    auto *text = accessible ? accessible->textInterface() : nullptr;
    if (!text || !bar || bar->pageStep() <= 0) return {};
    const int columns = text->characterCount() / bar->pageStep();
    if (columns <= 0) return {};
    QStringList out;
    const int count = std::min(end, bar->maximum() + bar->pageStep());
    out.reserve(count - first);
    for (int row = first; row < count; ++row) out << text->text(row * columns, (row + 1) * columns - 1);
    return out;
}
}

QStringList TerminalHost::rows(const QString &agentId) const
{
    return readRows(display(agentId), scrollBar(agentId), 0, INT_MAX);
}

QStringList TerminalHost::screen(const QString &agentId) const
{
    const QScrollBar *bar = scrollBar(agentId);
    if (!bar) return {};
    QWidget *view = display(agentId);
    if (view && view->isVisible()) return readRows(view, bar, bar->maximum(), INT_MAX);
    // Not on screen, its view need not have the size the program draws for: what was last written is what counts.
    // Read from the bottom, a screen at a time: the whole scrollback is too slow for this thread.
    const int page = bar->pageStep();
    for (int end = bar->maximum() + page; page > 0 && end > 0; end -= page) {
        const int first = qMax(0, end - page);
        QStringList rows = readRows(view, bar, first, end);
        if (rows.isEmpty()) break;
        while (!rows.isEmpty() && rows.last().trimmed().isEmpty()) rows.removeLast();
        if (rows.isEmpty()) continue;
        const int last = first + int(rows.size());
        return readRows(view, bar, qMax(0, last - page), last);
    }
    return {};
}

void TerminalHost::showAsked(const QString &agentId, const QString &needle)
{
    showTerminal(agentId);
    QScrollBar *bar = scrollBar(agentId);
    if (!bar) return;
    // A dialog is at the bottom; a question in a message is where its words are, with a line above it.
    std::optional<int> row;
    // From the bottom: a long scrollback is read only as far up as the question is.
    if (!needle.isEmpty())
        row = sy::findRowFromBottom(needle, bar->maximum() + bar->pageStep(),
                                    [this, &agentId, bar](int first, int end) { return readRows(display(agentId), bar, first, end); });
    bar->setValue(row ? qMax(0, *row - 1) : bar->maximum());
}

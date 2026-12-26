#include "models/agentkinds.h"
#include "models/question.h"

#include <algorithm>

namespace sy {

namespace {

bool isDialog(const Question &q) { return q.kind != QLatin1String("message"); }
QString nonBlank(const QString &text) { return text.trimmed().isEmpty() ? QString() : text; }

/// Without control characters but tab and newline, lines ended by "\n".
QString printable(const QString &text)
{
    QString lines = text;
    lines.replace(QLatin1String("\r\n"), QLatin1String("\n")).replace(QLatin1Char('\r'), QLatin1Char('\n'));
    QString out;
    out.reserve(lines.size());
    for (const QChar c : std::as_const(lines))
        if (c == QLatin1Char('\n') || c == QLatin1Char('\t') || c.category() != QChar::Other_Control) out += c;
    return out;
}

QString withoutSpace(const QString &text)
{
    QString out;
    out.reserve(text.size());
    for (const QChar c : text)
        if (!c.isSpace()) out += c;
    return out;
}

QString lettersAndDigits(const QString &text)
{
    QString out;
    out.reserve(text.size());
    for (const QChar c : text)
        if (c.isLetterOrNumber()) out += c.toLower();
    return out;
}

/// Claude takes yes, no and choices to a dialog through its hook, and Core posts a yes and a no to a kind that is
/// answered through its server. Everything else is typed.
bool needsTyping(const QJsonObject &answer, AgentAsk::Kind kind, AgentKind agent)
{
    return kind == AgentAsk::Kind::Message || kind == AgentAsk::Kind::Finished || agent_kinds::answers(agent) == QLatin1String("keys")
           || answer.contains(QLatin1String("text"));
}

} // namespace

bool isFinishedTurn(const Session &session)
{
    return session.state == SessionState::WaitingOnMe && session.waitingReason == WaitingReason::Question && !session.question;
}

QString waitingWords(const Session &session)
{
    const bool interrupted = session.waitingReason == WaitingReason::Interrupted;
    if (!interrupted && session.question && !nonBlank(session.question->title).isEmpty()) return session.question->title;
    if (!session.waitingReason) return QStringLiteral("Waiting for you");
    switch (*session.waitingReason) {
    case WaitingReason::Question: return QStringLiteral("Finished, your turn");
    case WaitingReason::Terminal: return QStringLiteral("Asks something in its terminal");
    case WaitingReason::Interrupted: return QStringLiteral("Stopped in the middle of its work");
    default: return QStringLiteral("Waiting for you");
    }
}

QString waitingShortWords(const Session &session)
{
    if (session.waitingReason == WaitingReason::Interrupted || !session.question) return waitingWords(session);
    const QString &kind = session.question->kind;
    if (kind == QLatin1String("choice") || kind == QLatin1String("message")) return QStringLiteral("Asks you");
    if (kind == QLatin1String("permission") || kind == QLatin1String("plan")) return waitingWords(session);
    return QStringLiteral("Asks something");
}

std::optional<AgentAsk> askOf(const Session &session)
{
    if (session.state != SessionState::WaitingOnMe || session.waitingReason == WaitingReason::Interrupted) return std::nullopt;
    AgentAsk ask;
    ask.title = waitingWords(session);
    if (!session.question) {
        if (isFinishedTurn(session)) {
            ask.key = QStringLiteral("finished");
            ask.kind = AgentAsk::Kind::Finished;
            ask.text = nonBlank(session.lastMessage);
        } else if (session.waitingReason == WaitingReason::Terminal) {
            ask.key = QStringLiteral("terminal");
            ask.kind = AgentAsk::Kind::Terminal;
            ask.text = QString("%1 is asking something. Answer it in the terminal.").arg(agent_kinds::name(session.agent));
        } else {
            return std::nullopt;
        }
        return ask;
    }
    const Question &q = *session.question;
    static const QStringList kinds{"permission", "choice", "plan", "message"};
    const int kind = int(kinds.indexOf(q.kind));
    ask.kind = kind < 0 ? AgentAsk::Kind::Unknown : AgentAsk::Kind(kind);
    ask.key = ask.questionId = q.id;
    // A choice shows each question with its options; a permission without a description repeats its title.
    if (ask.kind != AgentAsk::Kind::Choice && !(ask.kind == AgentAsk::Kind::Permission && q.text == q.title)) ask.text = nonBlank(q.text);
    ask.detail = nonBlank(q.detail);
    ask.questions = q.questions;
    ask.yesNo = q.yesNo;
    ask.incomplete = q.incomplete;
    ask.brief = q.brief;
    ask.asker = nonBlank(q.from);
    if (q.count > 1) ask.place = QString("%1 of %2").arg(q.position).arg(q.count);
    return ask;
}

QString plainAnswer(const QString &text) { return printable(text).trimmed(); }

void AnswerDraft::pick(const QString &label, int question, bool multi)
{
    if (!multi) {
        picked[question] = {label};
        own.remove(question);
        return;
    }
    QStringList &labels = picked[question];
    if (!labels.removeOne(label)) labels << label;
    if (labels.isEmpty()) picked.remove(question);
}

void AnswerDraft::setOwn(const QString &text, int question, bool multi)
{
    if (text.isEmpty()) own.remove(question);
    else {
        own[question] = text;
        if (!multi) picked.remove(question);
    }
}

std::optional<QJsonObject> AnswerDraft::choices(const QList<ChoiceQuestion> &questions) const
{
    QJsonObject chosen;
    for (int i = 0; i < questions.size(); ++i) {
        // In the options' own order, however they were clicked.
        QStringList parts;
        for (const auto &option : questions[i].options)
            if (picked.value(i).contains(option.label)) parts << option.label;
        if (const QString typed = plainAnswer(own.value(i)); !typed.isEmpty()) parts << typed;
        if (parts.isEmpty()) return std::nullopt;
        chosen.insert(questions[i].question, parts.join(QStringLiteral(", ")));
    }
    if (chosen.isEmpty()) return std::nullopt;
    return chosen;
}

std::optional<QList<TerminalStep>> stepsFromJson(const QJsonArray &array)
{
    QList<TerminalStep> steps;
    for (const auto &value : array) {
        const QJsonObject o = value.toObject();
        const QString key = o.value("key").toString();
        if (!keyInput(key).isEmpty()) steps << TerminalStep{TerminalStep::Type::Key, key};
        else if (o.value("paste").isString()) steps << TerminalStep{TerminalStep::Type::Paste, o.value("paste").toString()};
        else if (o.value("wait").toString() == QLatin1String("prompt")) steps << TerminalStep{TerminalStep::Type::WaitForPrompt, {}};
        else return std::nullopt;
    }
    return steps;
}

QString keyInput(const QString &key)
{
    if (key == QLatin1String("y")) return QStringLiteral("y");
    if (key == QLatin1String("escape")) return QStringLiteral("\x1b");
    if (key == QLatin1String("enter")) return QStringLiteral("\r");
    return {};
}

QString pasteInput(const QString &text)
{
    // The marks of a bracketed paste; a terminal sends a pasted line break as a carriage return.
    return QStringLiteral("\x1b[200~") + printable(text).replace(QLatin1Char('\n'), QLatin1Char('\r')) + QStringLiteral("\x1b[201~");
}

AnswerControls AnswerControls::of(const AgentAsk &ask, AgentKind agent, bool canType, bool terminalOnly, bool busy, const AnswerDraft &draft)
{
    AnswerControls controls;
    const QString answers = agent_kinds::answers(agent);
    const bool api = answers == QLatin1String("api");
    // A way of answering that this app does not know is not offered: the terminal is there.
    if (terminalOnly || !agent_kinds::answersKnown(agent)) return controls;
    bool held = false;
    // Whether it can be used now. What needs typing waits for the terminal to be here.
    auto usable = [&](const QJsonObject &answer) {
        if (!canType && needsTyping(answer, ask.kind, agent)) {
            held = true;
            return false;
        }
        return !busy;
    };
    auto button = [&](const QString &title, const QJsonObject &answer, bool primary = false) {
        return Button{title, answer, primary, usable(answer)};
    };
    QString placeholder;
    switch (ask.kind) {
    case AgentAsk::Kind::Permission:
        // Its server takes once or reject, and no words. Of a partial one only the No; the terminal gives the Yes.
        if (ask.incomplete) {
            controls.buttons = {button("No", answer::no())};
            controls.reason = QStringLiteral("Answer Yes in the terminal.");
        } else {
            controls.buttons = {button("Yes", answer::yes(), true), button("No", answer::no())};
        }
        if (!api) placeholder = QStringLiteral("No, do this instead\u2026");
        break;
    case AgentAsk::Kind::Plan:
        controls.buttons = {button("Yes, auto mode", answer::yes(true), true), button("Yes, ask me about edits", answer::yes())};
        placeholder = QStringLiteral("What should change?");
        break;
    case AgentAsk::Kind::Message:
        if (ask.yesNo) controls.buttons = {button("Yes", answer::yes(), true), button("No", answer::no())};
        placeholder = QStringLiteral("Your answer\u2026");
        break;
    case AgentAsk::Kind::Finished:
        placeholder = QStringLiteral("Write the next message\u2026");
        break;
    case AgentAsk::Kind::Choice: {
        controls.choicesEnabled = usable(answer::choices({}));
        controls.sendsOnPick = ask.questions.size() == 1 && !ask.questions[0].multi;
        const auto chosen = draft.choices(ask.questions);
        controls.send = Button{"Send", answer::choices(chosen.value_or(QJsonObject())), true, controls.choicesEnabled && chosen.has_value()};
        break;
    }
    case AgentAsk::Kind::Terminal:
    case AgentAsk::Kind::Unknown:
        break;
    }
    if (!placeholder.isEmpty()) {
        const QString text = plainAnswer(draft.text);
        const bool enabled = usable(answer::text(text));
        controls.hasField = true;
        controls.fieldEnabled = enabled;
        controls.placeholder = placeholder;
        controls.send = Button{"Send", answer::text(text), controls.buttons.isEmpty(), enabled && !text.isEmpty()};
    }
    if (held) {
        const QString heldWords = QStringLiteral("This agent's terminal is not open here, so nothing can be typed into it.");
        controls.reason = controls.reason.isEmpty() ? heldWords : heldWords + QLatin1Char(' ') + controls.reason;
    }
    return controls;
}

bool showsDialog(const QStringList &screen, const QString &text, const QString &dialogCommand)
{
    const QString wanted = lettersAndDigits(text);
    QString last;
    int lines = 0;
    for (auto row = screen.crbegin(); row != screen.crend() && lines < 5; ++row) {
        if (row->trimmed().isEmpty()) continue;
        last.prepend(lettersAndDigits(*row));
        ++lines;
    }
    if (wanted.isEmpty() || !last.contains(wanted)) return false;
    // The last header says which dialog is up; a long command may have pushed it off the screen.
    qsizetype header = screen.size() - 1;
    while (header >= 0 && !screen[header].trimmed().startsWith(QLatin1String("Would you like to"))) --header;
    if (header >= 0) {
        QString question = screen[header].trimmed();
        if (!question.endsWith(QLatin1Char('?')) && header + 1 < screen.size()) question += screen[header + 1]; // wrapped
        if (lettersAndDigits(question).contains(QLatin1String("runthefollowingcommand")) == dialogCommand.isEmpty()) return false;
    }
    const QString command = withoutSpace(dialogCommand);
    if (command.isEmpty()) return true;
    for (qsizetype i = screen.size() - 1; i > header; --i) {
        const QString line = screen[i].trimmed();
        if (!line.startsWith(QLatin1String("$ "))) continue;
        // The line is no more than the command, and with what it wraps into it is all of it.
        const QString shown = withoutSpace(line.mid(2));
        if (!command.startsWith(shown)) return false;
        const QString start = command.left(120);
        QString joined = shown;
        for (qsizetype below = i + 1; below < screen.size() && joined.size() < start.size(); ++below) joined += withoutSpace(screen[below]);
        return joined.startsWith(start);
    }
    return header < 0;
}

std::optional<int> findRow(const QString &needle, const QStringList &rows)
{
    const QString wanted = lettersAndDigits(needle);
    if (wanted.size() < 4) return std::nullopt;
    QString all;
    QList<qsizetype> ends; // where each row's letters end in `all`
    ends.reserve(rows.size());
    for (const QString &row : rows) {
        all += lettersAndDigits(row);
        ends << all.size();
    }
    // The end of a sentence may be printed another way (a link with its address), so its beginning will do.
    for (const qsizetype length : {wanted.size(), wanted.size() * 3 / 5, qsizetype(24)}) {
        if (length != wanted.size() && (length < 12 || length >= wanted.size())) continue;
        const qsizetype at = all.lastIndexOf(wanted.left(length));
        if (at >= 0) return int(std::upper_bound(ends.cbegin(), ends.cend(), at) - ends.cbegin());
    }
    return std::nullopt;
}

std::optional<int> findRowFromBottom(const QString &needle, int count, const std::function<QStringList(int first, int end)> &read, int block)
{
    if (lettersAndDigits(needle).size() < 4) return std::nullopt;
    constexpr int overlap = 50; // what begins in one block may end in the next
    for (int end = count; end > 0; end -= block) {
        const int first = std::max(0, end - block);
        if (const auto row = findRow(needle, read(first, std::min(count, end + overlap)))) return first + *row;
    }
    return std::nullopt;
}

} // namespace sy

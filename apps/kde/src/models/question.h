// The logic of answering an agent's question from the orange bar, without a window
// (docs/superpowers/specs/2026-12-23-answer-questions-design.md): what the bar says, which answers are offered, what
// was typed and not sent, what Core says to type, and where a question stands in a terminal's scrollback.
// Everything an agent wrote is plain text.
#pragma once

#include <QJsonArray>
#include <QJsonObject>
#include <QMap>
#include <QStringList>
#include <functional>
#include <optional>

#include "client/wire.h"

namespace sy {

/// What the bar and the dropdown are about: Session.question, or a waiting agent without one.
struct AgentAsk {
    enum class Kind { Permission, Choice, Plan, Message, Finished, Terminal, Unknown };
    /// New for every question; "finished" and "terminal" when Core has no question.
    QString key, questionId;
    Kind kind = Kind::Unknown;
    QString title; // the bar's words
    QString text, detail;
    QList<ChoiceQuestion> questions;
    bool yesNo = false;
    bool incomplete = false; // only parts are known: no Yes anywhere, the terminal gives it
    bool brief = false; // a permission of one short line shown whole: only then a Yes away from the card
    QString asker; // which subagent asks
    QString place; // "1 of 3"
};

/// Nothing when the agent does not wait for an answer (it works, or was interrupted).
std::optional<AgentAsk> askOf(const Session &session);
/// The agent ended its turn and asks nothing: listed as waiting, shown in teal, not counted.
bool isFinishedTurn(const Session &session);
/// The words for a waiting agent: the bar, the sidebar.
QString waitingWords(const Session &session);
/// The same, short enough for the header's chip.
QString waitingShortWords(const Session &session);

/// Text the owner typed, as it may reach a terminal: no control characters but tab and newline.
QString plainAnswer(const QString &text);

/// What the owner typed and picked for one question and has not sent.
struct AnswerDraft {
    QString text;
    QMap<int, QStringList> picked;
    QMap<int, QString> own;
    void pick(const QString &label, int question, bool multi);
    /// For a question with one answer, an own one takes the choice's place.
    void setOwn(const QString &text, int question, bool multi);
    /// The `choices` answer; nothing until every question has one.
    std::optional<QJsonObject> choices(const QList<ChoiceQuestion> &questions) const;
    bool isEmpty() const { return text.isEmpty() && picked.isEmpty() && own.isEmpty(); }
};

/// The `answer` of `sessions.answer`.
namespace answer {
inline QJsonObject yes(bool autoMode = false) { return {{"yes", autoMode ? QJsonObject{{"mode", "auto"}} : QJsonObject{}}}; }
inline QJsonObject no() { return {{"no", QJsonObject{}}}; }
inline QJsonObject choices(const QJsonObject &chosen) { return {{"choices", chosen}}; }
inline QJsonObject text(const QString &text) { return {{"text", text}}; }
inline QJsonObject inTerminal() { return {{"in_terminal", QJsonObject{}}}; }
}

/// What the app types into the agent's terminal, as Core decided.
struct TerminalStep {
    enum class Type { Key, Paste, WaitForPrompt };
    Type type = Type::Key;
    QString value; // the key ("y", "escape", "enter") or the pasted text
    bool operator==(const TerminalStep &) const = default;
};
/// Nothing when one step is not known: the others must not be typed without it.
std::optional<QList<TerminalStep>> stepsFromJson(const QJsonArray &array);
/// The bytes of a key, and of a paste (bracketed, so a line break does not send, and nothing in it can end it).
QString keyInput(const QString &key);
QString pasteInput(const QString &text);

/// The buttons and the field of the dropdown, and why some of them are off.
struct AnswerControls {
    struct Button {
        QString title;
        QJsonObject answer;
        bool primary = false, enabled = false;
    };
    QList<Button> buttons;
    bool hasField = false, fieldEnabled = false; // no field for choices, where each question has its own
    QString placeholder;
    std::optional<Button> send; // sends what was typed or picked
    bool choicesEnabled = false;
    bool sendsOnPick = false; // a click on an option answers at once
    QString reason;
    static AnswerControls of(const AgentAsk &ask, AgentKind agent, bool canType, bool terminalOnly, bool busy, const AnswerDraft &draft);
};

/// Whether `text` is in the last five lines of a screen that are not empty, joined over line ends; only letters and
/// digits count, in any case. Codex may ask for several commands at once and shows their dialogs in its own order:
/// the last header ("Would you like to ...") has to be a command's with a `dialogCommand` and not without one, and
/// the last command line ("$ ...") below it has to be that command, wrapped or not, but for white space.
bool showsDialog(const QStringList &screen, const QString &text, const QString &dialogCommand = {});

/// The row of a terminal where `needle` begins, the last time it shows. A CLI wraps and indents what it prints and
/// draws Markdown its own way, so only letters and digits are compared.
std::optional<int> findRow(const QString &needle, const QStringList &rows);
/// The same over `count` rows that are costly to read: blocks from the bottom, until one of them has it.
std::optional<int> findRowFromBottom(const QString &needle, int count, const std::function<QStringList(int first, int end)> &read, int block = 2000);

} // namespace sy

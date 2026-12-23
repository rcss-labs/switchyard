// The jump field without a window (docs/superpowers/specs/2026-12-23-answer-and-find-design.md, section 5): which of
// the entries the typed words find, in which order.
#pragma once

#include <QDateTime>
#include <QList>
#include <QString>

namespace sy {

struct JumpEntry {
    QString group;  // "Agents", "Inbox", "Do", "Settings"
    QString kind;   // what choosing it does: "agent", "item", "yes", "finish", "new", "questions", ...
    QString id;     // of the agent, item or settings page
    QString title;
    QString note;   // at the right
    QString detail; // below the title: the command that a yes allows
    QString shortcut;
    QString words;  // searched besides the title
    bool waiting = false;
    bool withEmptyField = false; // offered before anything is typed
    int used = 0;                // the higher, the more recently looked at
    QDateTime latest;
};

/// Grouped and ordered, at most six a group. `entries` of kind "new" are always offered, first in their group.
QList<JumpEntry> jumpMatches(const QList<JumpEntry> &entries, const QString &query);

} // namespace sy

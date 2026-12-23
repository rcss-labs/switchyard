// What a notification of a waiting agent offers (docs/superpowers/specs/2026-12-23-answer-and-find-design.md,
// section 2), without a window.
#pragma once

#include <QJsonObject>
#include <QList>
#include <QString>
#include <optional>

#include "client/wire.h"

namespace sy {

struct NoticeButton {
    QString label;
    QJsonObject answer; // empty: it only opens the agent
};

struct NoticePlan {
    QString body;
    QList<NoticeButton> buttons; // at most three
    bool reply = false;          // a text can be typed, where the desktop offers a field
    /// The question shown; empty for a finished turn or a plain notice.
    QString questionId;
    /// It stays until that question ends.
    bool stays = false;
};

/// `questionId` is the notice's; `canType` whether this app runs the agent's terminal.
NoticePlan noticePlan(const std::optional<Session> &session, const QString &questionId, const QString &body, bool canType);
/// The answer a typed reply is, for the question the session shows.
QJsonObject replyAnswer(const Session &session, const QString &text);
/// Whether an answer for what was shown still has somewhere to go.
bool stillAsked(const std::optional<Session> &session, const QString &questionId);
/// A button label from outside, where "&" would make a shortcut of the next letter.
QString buttonLabel(const QString &text);

} // namespace sy

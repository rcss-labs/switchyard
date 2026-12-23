// The Questions page without a window (docs/superpowers/specs/2026-12-23-answer-and-find-design.md, section 1): the
// order of the open questions, which one is open, and what its keys and buttons answer. The answers themselves go
// through QuestionsController, the same as the orange dropdown's.
#pragma once

#include <QDateTime>
#include <QHash>
#include <QObject>
#include <QVariantList>
#include <QVariantMap>
#include <functional>

#include "models/questionscontroller.h"

namespace sy {

class QuestionsPage : public QObject {
    Q_OBJECT
    Q_PROPERTY(int count READ count NOTIFY changed)
    /// The lines below the open question: {agentId, title, name, meta, color, openOnly}; `openOnly` for an agent
    /// with no question to show, which is never the open one.
    Q_PROPERTY(QVariantList lines READ lines NOTIFY changed)
    /// {agentId, key, title, name, meta, color}; empty when nothing is open. Changes only with the question.
    Q_PROPERTY(QVariantMap current READ current NOTIFY currentChanged)
    /// As QuestionsController::cardOf; changes only with the question, so that its fields stay.
    Q_PROPERTY(QVariantMap card READ card NOTIFY currentChanged)
    Q_PROPERTY(QVariantMap controls READ controls NOTIFY changed)
    /// [{title, primary, enabled, hint}] of the open question; `hint` is its key.
    Q_PROPERTY(QVariantList buttons READ buttons NOTIFY changed)
    /// Only the agent's own terminal can answer, or it has none here: "Open agent" and nothing else.
    Q_PROPERTY(bool openOnly READ openOnly NOTIFY changed)
    /// The agents that have finished their turn. Not counted.
    Q_PROPERTY(QStringList finished READ finished NOTIFY finishedChanged)
    Q_PROPERTY(QString notice READ notice NOTIFY changed)
    Q_PROPERTY(int revision READ revision NOTIFY changed)
public:
    using Sessions = std::function<QList<Session>()>;
    /// {name, meta, color} of an agent: its ticket and project, its project's colour.
    using About = std::function<QVariantMap(const Session &)>;
    QuestionsPage(QuestionsController &answers, Sessions sessions, About about, QObject *parent = nullptr);

    void setClock(std::function<QDateTime()> clock) { m_clock = std::move(clock); }

    int count() const { return int(m_order.size()); }
    QVariantList lines() const;
    QVariantMap current() const { return m_current; }
    QVariantMap card() const { return m_card; }
    QVariantMap controls() const;
    QVariantList buttons() const;
    bool openOnly() const;
    QStringList finished() const { return m_finished; }
    QString notice() const { return m_notice; }
    int revision() const { return m_revision; }

    /// {agentId, key, name, meta, color, text, controls, openOnly} of a finished turn.
    Q_INVOKABLE QVariantMap finishedTurn(const QString &id) const;
    /// Opens this line instead.
    Q_INVOKABLE void openLine(const QString &id);
    /// Puts the open question at the end; nothing is sent.
    Q_INVOKABLE void skip();
    // `clicked` is the card's key when the button or key was pressed: nothing is sent for another question.
    Q_INVOKABLE void click(int button, const QString &clicked = {});
    /// The key Y or N.
    Q_INVOKABLE void press(bool yes, const QString &clicked = {});
    /// A digit: the option of the first question of a choice that has no answer yet.
    Q_INVOKABLE void pick(int option, const QString &clicked = {});
    Q_INVOKABLE void report(const QString &sentence) { m_notice = sentence; emit changed(); }
    Q_INVOKABLE void dismissNotice() { report({}); }
    Q_INVOKABLE void refresh();
    /// The oldest question is on top again.
    Q_INVOKABLE void restart() { m_current.clear(); refresh(); }

signals:
    void changed();
    void currentChanged();
    void finishedChanged();

private:
    std::optional<Session> session(const QString &id) const;
    bool openOnlyFor(const Session &session) const;
    QVariantMap lineOf(const Session &session) const;

    QuestionsController &m_answers;
    Sessions m_sessions;
    About m_about;
    std::function<QDateTime()> m_clock;
    QList<Session> m_order;
    QStringList m_finished;
    QHash<QString, int> m_skipped; // question key -> how late it was skipped
    int m_skips = 0, m_revision = 0;
    QString m_notice;
    QVariantMap m_current, m_card;
};

} // namespace sy

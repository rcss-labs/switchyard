// Words the owner writes, or approves, for an agent that is working (docs/api.md, "Words for a working agent"):
// kept until they are sent, sent once, and only by the click.
#pragma once

#include <QHash>
#include <QObject>
#include <QSet>

#include "models/insightcontrollers.h" // RpcFunction

namespace sy {

class QuestionsController;

class TellController : public QObject {
    Q_OBJECT
    Q_PROPERTY(int revision READ revision NOTIFY changed)
    /// The place whose field has the keyboard, or had it when it went out of sight: what takes its words takes that too.
    Q_PROPERTY(QString typing MEMBER m_typing)
    /// The place whose field an open panel shows: its words need no second field above the terminal.
    Q_PROPERTY(QString inPanel MEMBER m_inPanel NOTIFY inPanelChanged)
public:
    TellController(RpcFunction rpc, QuestionsController *terminals, QObject *parent = nullptr);
    int revision() const { return m_revision; }

    /// `key` is the place typed at: a bar or a card. `prefill` stands there until something is typed or sent.
    Q_INVOKABLE QString text(const QString &key, const QString &prefill = {}) const;
    Q_INVOKABLE void setText(const QString &key, const QString &text, const QString &prefill = {});
    Q_INVOKABLE QString problem(const QString &key) const { return m_problems.value(key); }
    Q_INVOKABLE bool sending(const QString &key) const { return m_busy.contains(key); }
    /// The words went, and nothing new was typed since.
    Q_INVOKABLE bool wasSent(const QString &key) const { return m_sent.contains(key) && !m_drafts.contains(key); }
    /// The one click that sends words to a working agent: typed into its terminal, as an answer is.
    Q_INVOKABLE void send(const QString &session, const QString &key, const QString &prefill = {});
    /// The place is gone.
    Q_INVOKABLE void forget(const QString &key);
    /// What it was written under is over: the notes of places that start with `prefix` go, typed words stay.
    void tidy(const QString &prefix);
    Q_INVOKABLE bool hasDraft(const QString &key) const { return !m_drafts.value(key).isEmpty(); }
    /// A key ends in ":" and the session the words go to. That agent was removed: its words go with it.
    void forgetReceiver(const QString &session);
    /// Places with words that are not sent, for this agent: none of them may be hidden.
    Q_INVOKABLE QStringList unsent(const QString &session) const;
    bool hasTyped() const;

signals:
    void changed();
    void inPanelChanged();

private:
    void bump();

    RpcFunction m_rpc;
    QuestionsController *m_terminals;
    int m_revision = 0;
    QString m_typing, m_inPanel;
    QHash<QString, QString> m_drafts, m_problems;
    QSet<QString> m_sent, m_busy;
};

} // namespace sy

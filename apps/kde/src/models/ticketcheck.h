// "Ready for an agent?" of the item the Inbox shows (docs/superpowers/specs/2026-12-23-progress-ready-teach-files-design.md,
// 27). It only informs and asks the reporter; it never stands between the owner and an agent.
#pragma once

#include <QHash>
#include <QJsonObject>
#include <QObject>
#include <QSet>
#include <QVariantMap>

#include "models/insightcontrollers.h" // RpcFunction

namespace sy {

class InboxReader;

class TicketCheckController : public QObject {
    Q_OBJECT
    /// Of the shown item, empty when there is no card: {item, state, headline, found, missing, whom, question, text,
    /// canAsk, blocked, sending, askedAt, problem, error}
    Q_PROPERTY(QVariantMap card READ card NOTIFY changed)
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
public:
    TicketCheckController(RpcFunction rpc, InboxReader *reader, QObject *parent = nullptr);

    bool supported() const { return m_supported; }
    void setSupported(bool on);
    QVariantMap card() const;
    /// A question the owner changed and could still post.
    bool hasUnsaved() const;

    /// The shown item changed: an opened ticket is asked about, once for each state of it.
    void look();
    /// The setting may have changed.
    void settingChanged(bool on);
    /// A `TicketCheck`, from `ticket_check_changed`.
    void take(const QJsonObject &check);

    Q_INVOKABLE void again();
    Q_INVOKABLE void setText(const QString &item, const QString &text);
    /// Posts the question in the ticket, once.
    Q_INVOKABLE void ask();

signals:
    void changed();

private:
    void request(const QString &item, bool refresh);

    RpcFunction m_rpc;
    InboxReader *m_reader;
    bool m_supported = false, m_on = true;
    QString m_id;
    QHash<QString, QJsonObject> m_checks;
    QHash<QString, QString> m_looked; ///< item -> the state of it that was asked about
    QHash<QString, QString> m_texts, m_errors;
    QHash<QString, int> m_events; ///< counts what came by itself, so that an answer asked before it is dropped
    QSet<QString> m_sending;
};

} // namespace sy

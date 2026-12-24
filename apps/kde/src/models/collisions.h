// Two agents change the same file (docs/superpowers/specs/2026-12-23-circles-collisions-limits-design.md, 36).
// Core compares; this shows the cards, and nothing here stops an agent.
#pragma once

#include <QJsonArray>
#include <QJsonObject>
#include <QObject>
#include <QVariantMap>
#include <functional>
#include <optional>

#include "client/wire.h"
#include "models/insightcontrollers.h" // RpcFunction

namespace sy {

class CollisionsController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    Q_PROPERTY(int revision READ revision NOTIFY changed)
    /// {id, path, headline, verdict, muted, quiet, sides: [{id, name, line, state}], second, secondName, action, words, key}
    Q_PROPERTY(QVariantList cards READ cards NOTIFY changed)
    Q_PROPERTY(QStringList notes READ notes NOTIFY changed)
    Q_PROPERTY(bool panelOpen READ panelOpen WRITE setPanelOpen NOTIFY panelChanged)
    /// The card whose two changes are shown; empty: none.
    Q_PROPERTY(QString diffId READ diffId NOTIFY diffChanged)
    Q_PROPERTY(QVariantMap diff READ diff NOTIFY diffChanged)
public:
    using SessionLookup = std::function<std::optional<Session>(const QString &)>;
    CollisionsController(RpcFunction rpc, SessionLookup session, QObject *parent = nullptr);

    bool supported() const { return m_supported; }
    void setSupported(bool on);
    int revision() const { return m_revision; }
    QVariantList cards() const;
    QStringList notes() const { return m_notes; }
    /// The cards of this agent that are not quiet and not of a generated file.
    Q_INVOKABLE QVariantList cardsFor(const QString &session) const;
    /// collisions_changed.
    void refresh();
    Q_INVOKABLE void quiet(const QString &id, const QString &scope);
    /// An agent reported: what a card offers depends on its state.
    void took(const Session &session);
    /// The list of agents was read.
    void sessionsRead();

    bool panelOpen() const { return m_panel; }
    void setPanelOpen(bool open);
    QString diffId() const { return m_diffId; }
    QVariantMap diff() const { return m_diff; }
    Q_INVOKABLE void openDiff(const QString &id);
    Q_INVOKABLE void closeDiff();

signals:
    /// A choice of the owner that Core could not keep.
    void failed(const QString &message);
    void changed();
    void panelChanged();
    void diffChanged();
    /// The card is not there any more.
    void gone(const QString &id);

private:
    void apply(const QJsonArray &cards);
    QVariantMap view(const QJsonObject &card) const;

    RpcFunction m_rpc;
    SessionLookup m_session;
    bool m_supported = false, m_panel = false;
    int m_revision = 0, m_asked = 0, m_taken = 0;
    QJsonArray m_cards;
    QStringList m_notes;
    QString m_diffId;
    QVariantMap m_diff;
    QHash<QString, QString> m_states; ///< of the agents on a card, as last seen
};

} // namespace sy

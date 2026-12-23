// What the owner does to the item the Inbox shows (docs/superpowers/specs/2026-12-23-tickets-and-templates-design.md,
// section 9): one change at a time per item, never sent twice, and what was typed is kept until it has arrived.
#pragma once

#include <QHash>
#include <QObject>
#include <QVariantList>

#include "insightcontrollers.h"

namespace sy {

class InboxReader;

class ItemActions : public QObject {
    Q_OBJECT
    Q_PROPERTY(int revision READ revision NOTIFY changed)
    /// {id, name} found for the last search.
    Q_PROPERTY(QVariantList people READ people NOTIFY peopleChanged)
    Q_PROPERTY(QString peopleError READ peopleError NOTIFY peopleChanged)
public:
    ItemActions(RpcFunction rpc, InboxReader *reader, QObject *parent = nullptr);

    int revision() const { return m_revision; }
    QVariantList people() const { return m_people; }
    QString peopleError() const { return m_peopleError; }
    bool hasDrafts() const;

    Q_INVOKABLE QString draft(const QString &item) const { return m_drafts.value(item); }
    Q_INVOKABLE void setDraft(const QString &item, const QString &text);
    /// The action under way; empty when none is.
    Q_INVOKABLE QString busy(const QString &item) const { return m_busy.value(item); }
    Q_INVOKABLE QString error(const QString &item) const { return m_errors.value(item); }
    Q_INVOKABLE bool drafting(const QString &item) const { return m_drafting.contains(item); }
    Q_INVOKABLE void dismissError(const QString &item);
    /// `value` for a choice or a person; a text action sends the draft.
    Q_INVOKABLE void act(const QString &item, const QString &action, const QString &value = {});
    Q_INVOKABLE void draftComment(const QString &item);
    Q_INVOKABLE void searchPeople(const QString &item, const QString &query);

signals:
    void changed();
    void peopleChanged();

private:
    void bump() { ++m_revision; emit changed(); }

    RpcFunction m_rpc;
    InboxReader *m_reader;
    QHash<QString, QString> m_drafts, m_busy, m_errors;
    QSet<QString> m_drafting;
    QVariantList m_people;
    QString m_peopleError;
    int m_revision = 0, m_search = 0;
};

} // namespace sy

// The item the Inbox shows: what the list says of it at once, then the whole of it from `inbox.open`, as the rows
// the detail draws. Late answers stay with their item, unchanged rows stay in place (so the scroll position does
// too). docs/superpowers/specs/2026-12-23-readable-inbox-design.md.
#pragma once

#include <QAbstractListModel>
#include <QHash>
#include <QJsonObject>
#include <QSet>
#include <QTimer>
#include <QVariantMap>

#include "insightcontrollers.h"
#include "listmodels.h"

namespace sy {

/// The rows of the detail. `row.kind`: "section", "comment", "link", "note", or a block of markdownblocks.h.
class InboxBlocks : public QAbstractListModel {
    Q_OBJECT
    /// Rows not shown until the reader asks for them: drawing and clearing thousands takes minutes.
    Q_PROPERTY(int hidden READ hidden NOTIFY hiddenChanged)
public:
    static constexpr int kPart = 400;
    using QAbstractListModel::QAbstractListModel;
    int rowCount(const QModelIndex &parent = {}) const override { return parent.isValid() ? 0 : int(m_rows.size()); }
    QVariant data(const QModelIndex &index, int role) const override;
    QHash<int, QByteArray> roleNames() const override;
    /// Changes only what differs. Of a long text the first screens come at once and the rest right after, so
    /// that opening a huge ticket does not wait for all of it to be laid out.
    void setRows(const QVariantList &rows);
    /// All rows, also those still on their way.
    const QVariantList &rows() const { return m_target; }
    int hidden() const { return qMax(0, int(m_target.size()) - m_limit); }
    Q_INVOKABLE void showMore();
    /// Another item: its first part.
    void startOver() { m_limit = kPart; }

signals:
    void hiddenChanged();

private:
    void apply(const QVariantList &rows);
    void more();
    QVariantList m_rows, m_target;
    bool m_waiting = false;
    int m_limit = kPart;
};

class InboxReader : public QObject {
    Q_OBJECT
    /// The shown item: the fields of the list, `typeLabel`, `subtitle`, `chips`, `facts`, `digestState`,
    /// `digestProblem`. Empty when nothing is shown.
    Q_PROPERTY(QVariantMap item READ item NOTIFY itemChanged)
    Q_PROPERTY(sy::InboxBlocks *blocks READ blocks CONSTANT)
    /// Why the source did not answer for the shown item.
    Q_PROPERTY(QString detailError READ detailError NOTIFY itemChanged)
    Q_PROPERTY(bool loading READ loading NOTIFY itemChanged)
    /// Shown but not read whole, because reading it would mark it seen and the owner did not choose it.
    Q_PROPERTY(bool unopened READ unopened NOTIFY itemChanged)

public:
    InboxReader(RpcFunction rpc, InboxModel *inbox, QObject *parent = nullptr);

    QVariantMap item() const { return m_item; }
    InboxBlocks *blocks() { return &m_blocks; }
    QString detailError() const { return m_errors.value(m_id); }
    bool loading() const { return m_loading.contains(m_id); }
    bool unopened() const;

    /// The item the app shows by itself: read whole at once when that does not mark it seen, else once it has
    /// stayed on screen for a moment.
    /// Core's list was taken over.
    void listRead();
    Q_INVOKABLE void show(const QString &id);
    /// The owner chose this item.
    Q_INVOKABLE void open(const QString &id);
    /// The `input` of an action of an item that was read; empty when the item does not offer it.
    QString inputOf(const QString &id, const QString &action) const;
    /// An item as a change of it answered.
    void took(const QJsonObject &answer);
    /// Reads an item again without showing another one.
    void reread(const QString &id) { read(id); }
    /// Has a Slack conversation read and summarized again.
    Q_INVOKABLE void retrySummary();
    /// Opens or closes a section.
    Q_INVOKABLE void toggle(const QString &section);
    /// Whether the detail is on screen; an item off screen is not read again behind the owner's back.
    Q_INVOKABLE void setOnScreen(bool onScreen);
    /// Whether the window is there to be looked at: not in the tray, not minimised.
    void setWindowShown(bool shown);
    /// A new connection: Core may have been updated.
    void reset() { m_supported = true; }

signals:
    void itemChanged();
    void failed(const QString &message);

private:
    void refresh();
    void read(const QString &id);
    void keep(const SourceItem &answer);
    void readAgainIfChanged();
    void startDwell();
    QVariantList rows(const QJsonObject &detail, const QString &body);
    QVariantList markdown(const QString &text);

    RpcFunction m_rpc;
    InboxModel *m_inbox;
    InboxBlocks m_blocks;
    QString m_id, m_drawn; // m_drawn: the item whose parts are shown
    QVariantMap m_item;
    QHash<QString, QJsonObject> m_read;               // what inbox.open answered, by item: the list has less
    QHash<QString, QString> m_errors, m_listStamps, m_answerStamps;
    QHash<QString, QStringList> m_changes;            // what had changed when the owner opened the item
    QHash<QString, int> m_requests;
    QHash<QString, QVariantList> m_parsed;            // the blocks of the shown item's texts
    QSet<QString> m_loading, m_toggled;
    bool m_supported = true, m_onScreen = true, m_windowShown = true, m_chosen = false;
    QTimer m_dwell; // runs while an unseen item that the app selected is on screen
};

} // namespace sy

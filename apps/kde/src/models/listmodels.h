// List models over the wire entities. Each keeps its rows sorted and updates rows in place so a live
// event does not reset the view's scroll position or selection.
#pragma once

#include <QAbstractListModel>
#include <QSortFilterProxyModel>
#include <QVariantMap>
#include <algorithm>

#include "client/wire.h"

namespace sy {

/// Rows of T, unique by Traits::id and ordered by Traits::before.
template<class T, class Traits> class RecordModel : public QAbstractListModel {
public:
    using QAbstractListModel::QAbstractListModel;

    int rowCount(const QModelIndex &parent = {}) const override { return parent.isValid() ? 0 : int(m_rows.size()); }
    QVariant data(const QModelIndex &index, int role) const override
    {
        if (!index.isValid() || index.row() >= int(m_rows.size())) return {};
        return Traits::data(m_rows[index.row()], role);
    }
    QHash<int, QByteArray> roleNames() const override { return Traits::roles(); }

    const QList<T> &all() const { return m_rows; }
    std::optional<T> find(const QString &id) const
    {
        const int row = rowOf(id);
        return row < 0 ? std::nullopt : std::optional<T>(m_rows[row]);
    }

    void setAll(QList<T> rows)
    {
        beginResetModel();
        m_rows = std::move(rows);
        std::stable_sort(m_rows.begin(), m_rows.end(), Traits::before);
        endResetModel();
    }

    void upsert(const T &item)
    {
        const int old = rowOf(Traits::id(item));
        if (old < 0) {
            const int at = insertionPoint(item);
            beginInsertRows({}, at, at);
            m_rows.insert(at, item);
            endInsertRows();
            return;
        }
        QList<T> without = m_rows;
        without.removeAt(old);
        const auto pos = std::lower_bound(without.begin(), without.end(), item, Traits::before) - without.begin();
        if (pos == old) {
            m_rows[old] = item;
            emit dataChanged(index(old), index(old));
            return;
        }
        // Group or order changed: move the row, then refresh it.
        const int dest = pos > old ? int(pos) + 1 : int(pos);
        beginMoveRows({}, old, old, {}, dest);
        m_rows.move(old, int(pos));
        endMoveRows();
        m_rows[int(pos)] = item;
        emit dataChanged(index(int(pos)), index(int(pos)));
    }

    bool remove(const QString &id)
    {
        const int row = rowOf(id);
        if (row < 0) return false;
        beginRemoveRows({}, row, row);
        m_rows.removeAt(row);
        endRemoveRows();
        return true;
    }

protected:
    int rowOf(const QString &id) const
    {
        for (int i = 0; i < m_rows.size(); ++i)
            if (Traits::id(m_rows[i]) == id) return i;
        return -1;
    }
    int insertionPoint(const T &item) const
    {
        return int(std::upper_bound(m_rows.begin(), m_rows.end(), item, Traits::before) - m_rows.begin());
    }
    QList<T> m_rows;
};

QString stateLabel(SessionState state);
QString stateGroup(SessionState state);
int groupOrder(const QString &group);
QString capabilityLabel(Capability capability);
QString humanizedCapability(const QString &wire);
/// Label for an approval's capability, also for capabilities this client does not know.
QString approvalCapabilityLabel(const Approval &approval);
/// What approving would open: {shownPath, name, buttonName, isRepo, dirty, onlyWholeFolder, allowsOnce, lines, text}, empty when
/// the approval has no folder. `lines` are shown under the buttons, as plain text: the path as shown (never the real one when
/// it differs), what access means, what a special folder is, "It has uncommitted changes", and who else has it open. `text`
/// is `lines` joined by newlines. `allowsOnce` is false when only the whole folder can be allowed.
QVariantMap approvalFolderMap(const Approval &approval);
/// "Other agents have it open: A, B" (in an approval) or "Other agents work in this folder too: A, B" (`onSession`, on the
/// agent's page); at most three names, then how many more. Empty without names.
QString otherAgentsLine(const QStringList &names, bool onSession);
QString ruleModeLabel(RuleMode mode);

struct AgentTraits {
    static QString id(const Session &s) { return s.id; }
    static bool before(const Session &a, const Session &b);
    static QHash<int, QByteArray> roles();
    static QVariant data(const Session &s, int role);
};
class AgentModel : public RecordModel<Session, AgentTraits> {
public:
    using RecordModel::RecordModel;
    int waitingCount() const;
};

struct InboxTraits {
    static QString id(const SourceItem &s) { return s.id; }
    static bool before(const SourceItem &a, const SourceItem &b) { return a.updatedAt > b.updatedAt; }
    static QHash<int, QByteArray> roles();
    static QVariant data(const SourceItem &s, int role);
};
class InboxModel : public RecordModel<SourceItem, InboxTraits> {
public:
    using RecordModel::RecordModel;
    int unseenCount() const;
};

struct ApprovalTraits {
    static QString id(const Approval &a) { return a.id; }
    static bool before(const Approval &a, const Approval &b);
    static QHash<int, QByteArray> roles();
    static QVariant data(const Approval &a, int role);
};
class ApprovalModel : public RecordModel<Approval, ApprovalTraits> {
public:
    using RecordModel::RecordModel;
    int pendingCount() const;
    QList<Approval> pendingFor(const QString &sessionId) const;
    QList<Approval> pending() const;
};

struct HostTraits {
    static QString id(const Host &h) { return h.name; }
    static bool before(const Host &a, const Host &b) { return a.name < b.name; }
    static QHash<int, QByteArray> roles();
    static QVariant data(const Host &h, int role);
};
class HostModel : public RecordModel<Host, HostTraits> {
public:
    using RecordModel::RecordModel;
};

/// Exact-match filters on named roles plus a case-insensitive text search over chosen roles.
class ListFilterModel : public QSortFilterProxyModel {
    Q_OBJECT
    Q_PROPERTY(QString searchText READ searchText WRITE setSearchText NOTIFY changed)
    Q_PROPERTY(QVariantMap filters READ filters WRITE setFilters NOTIFY changed)
    Q_PROPERTY(int count READ count NOTIFY countChanged)
public:
    explicit ListFilterModel(QObject *parent = nullptr);
    QString searchText() const { return m_search; }
    void setSearchText(const QString &text);
    QVariantMap filters() const { return m_filters; }
    void setFilters(const QVariantMap &filters);
    void setSearchRoles(const QStringList &roleNames);
    int count() const { return rowCount(); }
    Q_INVOKABLE QVariantMap get(int row) const;

signals:
    void changed();
    void countChanged();

protected:
    bool filterAcceptsRow(int row, const QModelIndex &parent) const override;

private:
    QString m_search;
    QVariantMap m_filters;
    QStringList m_searchRoles;
};

} // namespace sy

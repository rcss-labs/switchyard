// List models over the wire entities. Each keeps its rows sorted and updates rows in place so a live
// event does not reset the view's scroll position or selection.
#pragma once

#include <QAbstractListModel>
#include <QMap>
#include <QSet>
#include <functional>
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

    /// The list read anew: the same rows as setAll, reached by removals, moves and inserts, so that a view keeps
    /// its place. An empty model is reset: there is no place to keep, and a view would answer every single insert.
    void sync(QList<T> rows)
    {
        if (m_rows.isEmpty()) return setAll(std::move(rows));
        std::stable_sort(rows.begin(), rows.end(), Traits::before);
        QSet<QString> kept;
        for (const T &row : std::as_const(rows)) kept.insert(Traits::id(row));
        for (int i = int(m_rows.size()) - 1; i >= 0; --i)
            if (!kept.contains(Traits::id(m_rows[i]))) removeAt(i);
        for (int i = 0; i < rows.size(); ++i) {
            int from = i;
            while (from < m_rows.size() && Traits::id(m_rows[from]) != Traits::id(rows[i])) ++from;
            if (from == m_rows.size()) {
                beginInsertRows({}, i, i);
                m_rows.insert(i, rows[i]);
                endInsertRows();
                continue;
            }
            if (from != i) {
                beginMoveRows({}, from, from, {}, i);
                m_rows.move(from, i);
                endMoveRows();
            }
            m_rows[i] = rows[i];
        }
        while (m_rows.size() > rows.size()) removeAt(int(m_rows.size()) - 1); // an id that was listed twice
        if (!m_rows.isEmpty()) emit dataChanged(index(0), index(int(m_rows.size()) - 1));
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
        removeAt(row);
        return true;
    }

protected:
    void removeAt(int row)
    {
        beginRemoveRows({}, row, row);
        m_rows.removeAt(row);
        endRemoveRows();
    }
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
/// "Other agents work in this folder too: A, B"; at most three names, then how many more. Empty without names.
QString otherAgentsLine(const QStringList &names);
/// "Opened by the agent NAME", or "Not opened in the app" for any other program, such as `yard new`; empty when Core does not say.
QString openedByLine(const sy::Session &session);

struct AgentTraits {
    static QString id(const Session &s) { return s.id; }
    static bool before(const Session &a, const Session &b);
    static QHash<int, QByteArray> roles();
    static QVariant data(const Session &s, int role);
};
class AgentModel : public RecordModel<Session, AgentTraits> {
public:
    using RecordModel::RecordModel;
    /// The agents that ask something: the number on the icons.
    int waitingCount() const;
    /// The agents that have only finished their turn: listed as waiting, never counted.
    int finishedTurnCount() const;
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
    /// Says of a row (its `itemId`) that it stays listed although the filter of this role rejects it.
    void setExempt(std::function<bool(const QString &id, const QString &role)> exempt) { m_exempt = std::move(exempt); }
    void refilter() { invalidateFilter(); }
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
    std::function<bool(const QString &, const QString &)> m_exempt;
};

/// What names an item for a person. A Slack item has only ids that nobody reads, so its channel.
QString readableId(const SourceItem &item);
/// "Scratch" without a folder, else its last part; with its parent when another folder of `paths` ends the same.
QString projectName(const QString &repoPath, const QStringList &paths);

/// The sidebar's agents: grouped by state, project or computer, with the pinned ones on top, and searched.
class AgentListModel : public ListFilterModel {
    Q_OBJECT
    Q_PROPERTY(QString groupBy READ groupBy WRITE setGroupBy NOTIFY groupsChanged)
    /// Counts changes of what `group()` answers.
    Q_PROPERTY(int revision READ revision NOTIFY groupsChanged)
public:
    explicit AgentListModel(AgentModel *agents, QObject *parent = nullptr);
    /// "state" (any other word too), "project" or "computer".
    QString groupBy() const { return m_groupBy; }
    void setGroupBy(const QString &groupBy);
    int revision() const { return m_revision; }
    /// Repo path ("" is Scratch) -> colour word.
    void setColors(const QMap<QString, QString> &colors);
    /// {title, count, kind, path, color} of a section, its key being the `group` role.
    Q_INVOKABLE QVariantMap group(const QString &key) const;
    QString projectOf(const Session &session) const;
    QString colorOf(const QString &repoPath) const { return m_colors.value(repoPath); }
    QVariant data(const QModelIndex &index, int role) const override;
    QHash<int, QByteArray> roleNames() const override;

signals:
    void groupsChanged();

protected:
    bool lessThan(const QModelIndex &left, const QModelIndex &right) const override;

private:
    QString keyOf(const Session &session) const;
    QString titleOf(const QString &key) const;
    QStringList paths() const;
    void regroup(const std::function<void()> &change);
    AgentModel *m_agents;
    QString m_groupBy = QStringLiteral("state");
    QMap<QString, QString> m_colors;
    int m_revision = 0;
};

} // namespace sy

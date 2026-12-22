#include "rowsmodel.h"

#include <QCollator>
#include <algorithm>

namespace sy {

RowsModel::RowsModel(QObject *parent) : QAbstractTableModel(parent) {}

void RowsModel::setColumns(const QStringList &titles, int graphColumn)
{
    if (titles == m_titles && graphColumn == m_graphColumn) return; // nothing to rebuild: the table keeps its place
    beginResetModel();
    m_titles = titles;
    m_graphColumn = graphColumn;
    endResetModel();
    emit titlesChanged();
}

void RowsModel::setDefaultSort(int column, bool descending)
{
    m_sortColumn = column;
    m_descending = descending;
    emit sortChanged();
}

void RowsModel::setRows(QList<Row> rows)
{
    const int before = rowCount();
    beginResetModel();
    m_rows = std::move(rows);
    sortRows();
    endResetModel();
    if (before != rowCount()) emit countChanged();
}

static bool lessThan(const QVariant &a, const QVariant &b)
{
    if (!a.isValid()) return false;      // a figure that is not available sorts after every figure
    if (!b.isValid()) return true;
    if (a.typeId() == QMetaType::QString || b.typeId() == QMetaType::QString) {
        static const QCollator collator = [] { QCollator c; c.setCaseSensitivity(Qt::CaseInsensitive); return c; }();
        return collator.compare(a.toString(), b.toString()) < 0;
    }
    return a.toDouble() < b.toDouble();
}

void RowsModel::sortRows()
{
    if (m_sortColumn < 0 || m_sortColumn >= m_titles.size()) return;
    const int c = m_sortColumn;
    const bool desc = m_descending;
    std::stable_sort(m_rows.begin(), m_rows.end(), [c, desc](const Row &x, const Row &y) {
        const QVariant a = c < x.sortKeys.size() ? x.sortKeys[c] : QVariant(), b = c < y.sortKeys.size() ? y.sortKeys[c] : QVariant();
        if (!a.isValid() || !b.isValid()) return a.isValid() && !b.isValid(); // unavailable last in both directions
        return desc ? lessThan(b, a) : lessThan(a, b);
    });
}

void RowsModel::sortBy(int column)
{
    if (column < 0 || column >= m_titles.size() || column == m_graphColumn) return;
    if (column == m_sortColumn) {
        m_descending = !m_descending;
    } else {
        m_sortColumn = column;
        const QVariant sample = m_rows.isEmpty() ? QVariant() : m_rows.first().sortKeys.value(column);
        m_descending = sample.isValid() && sample.typeId() != QMetaType::QString;
    }
    beginResetModel();
    sortRows();
    endResetModel();
    emit sortChanged();
}

int RowsModel::rowOfId(const QString &id) const
{
    for (int i = 0; i < m_rows.size(); ++i)
        if (m_rows[i].id == id) return i;
    return -1;
}

QVariant RowsModel::data(const QModelIndex &index, int role) const
{
    if (!index.isValid() || index.row() >= m_rows.size() || index.column() >= m_titles.size()) return {};
    const Row &r = m_rows[index.row()];
    switch (role) {
    case Qt::DisplayRole:
    case TextRole: return r.texts.value(index.column());
    case SortKeyRole: return r.sortKeys.value(index.column());
    case SamplesRole: return index.column() == m_graphColumn ? r.samples : QVariantList();
    case AccentRole: return r.accents.value(index.column(), false);
    case IdRole: return r.id;
    case MarkRole: return r.marks.value(index.column());
    }
    return {};
}

QVariant RowsModel::headerData(int section, Qt::Orientation orientation, int role) const
{
    if (orientation != Qt::Horizontal || role != Qt::DisplayRole || section < 0 || section >= m_titles.size()) return {};
    return m_titles[section];
}

QHash<int, QByteArray> RowsModel::roleNames() const
{
    return {{Qt::DisplayRole, "display"}, {TextRole, "text"}, {SortKeyRole, "sortKey"}, {SamplesRole, "samples"},
            {AccentRole, "accent"}, {IdRole, "rowId"}, {MarkRole, "mark"}};
}

} // namespace sy

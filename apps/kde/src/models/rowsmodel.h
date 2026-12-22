// A small read-only table for the Usage and Machine screens (TableView needs a real item model). Rows carry
// display text, a sort key and, for one column, a list of samples to draw as a small line graph.
#pragma once

#include <QAbstractTableModel>
#include <QVariantList>

namespace sy {

class RowsModel : public QAbstractTableModel {
    Q_OBJECT
    Q_PROPERTY(int sortColumn READ sortColumn NOTIFY sortChanged)
    Q_PROPERTY(bool sortDescending READ sortDescending NOTIFY sortChanged)
    Q_PROPERTY(int graphColumn READ graphColumn CONSTANT)
    Q_PROPERTY(int count READ rowCount NOTIFY countChanged)
    Q_PROPERTY(QStringList titles READ titles NOTIFY titlesChanged) // the headings, so a table can keep them whole
public:
    enum Role { TextRole = Qt::UserRole + 1, SortKeyRole, SamplesRole, AccentRole, IdRole, MarkRole };
    struct Row {
        QString id;
        QStringList texts;
        QVariantList sortKeys;   // number or string per column
        QVariantList samples;    // for graphColumn: numbers, null for a gap
        QList<bool> accents;     // true draws the text in the "needs attention" colour
        QStringList marks;       // per column: a colour ("#RRGGBB" or positive, info, negative, neutral) for a dot before the text, or empty
    };

    explicit RowsModel(QObject *parent = nullptr);
    void setColumns(const QStringList &titles, int graphColumn = -1);
    /// Replaces the rows and keeps the current sort.
    void setRows(QList<Row> rows);
    void setDefaultSort(int column, bool descending);

    int rowCount(const QModelIndex &parent = {}) const override { return parent.isValid() ? 0 : int(m_rows.size()); }
    int columnCount(const QModelIndex &parent = {}) const override { return parent.isValid() ? 0 : int(m_titles.size()); }
    QVariant data(const QModelIndex &index, int role = Qt::DisplayRole) const override;
    QVariant headerData(int section, Qt::Orientation orientation, int role = Qt::DisplayRole) const override;
    QHash<int, QByteArray> roleNames() const override;

    QStringList titles() const { return m_titles; }
    int sortColumn() const { return m_sortColumn; }
    bool sortDescending() const { return m_descending; }
    int graphColumn() const { return m_graphColumn; }
    /// Same column again flips the direction; a new column starts with the largest first for numbers.
    Q_INVOKABLE void sortBy(int column);
    Q_INVOKABLE QString rowId(int row) const { return row >= 0 && row < m_rows.size() ? m_rows[row].id : QString(); }
    Q_INVOKABLE int rowOfId(const QString &id) const;

signals:
    void sortChanged();
    void countChanged();
    void titlesChanged();

private:
    void sortRows();
    QStringList m_titles;
    QList<Row> m_rows;
    int m_graphColumn = -1, m_sortColumn = 0;
    bool m_descending = false;
};

} // namespace sy

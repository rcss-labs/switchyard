// "Free disk space" (docs/superpowers/specs/2026-12-23-free-disk-design.md): the worktrees and scratch folders
// Switchyard made, and freeing the disk from them. Nothing is removed by itself: only the ids the owner saw and kept
// ticked are asked for, and Core checks each again when its turn comes.
#pragma once

#include <QAbstractListModel>
#include <QDateTime>
#include <QHash>
#include <QJsonArray>
#include <QJsonObject>
#include <QObject>
#include <QSet>
#include <QVariantMap>
#include <optional>

#include "models/insightcontrollers.h" // RpcFunction, AgentLookup

namespace sy {

/// A path or a name from outside as it reads: line breaks and turned text are spelled out.
QString shownText(const QString &text);

/// Ids in the order of their rows, changed step by step, so that a list keeps the rows that stay.
class CopyIds : public QAbstractListModel {
    Q_OBJECT
public:
    using QAbstractListModel::QAbstractListModel;
    int rowCount(const QModelIndex &parent = {}) const override { return parent.isValid() ? 0 : int(m_ids.size()); }
    QVariant data(const QModelIndex &index, int) const override { return m_ids.value(index.row()); }
    QHash<int, QByteArray> roleNames() const override { return {{Qt::UserRole, "copyId"}}; }
    void set(const QStringList &ids);

private:
    QStringList m_ids;
};

class CopiesController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    Q_PROPERTY(int revision READ revision NOTIFY changed) // for bar()
    /// {loaded, loading, total, merged, measuring, measured, notListed, notice, error, result, rows, removed, job,
    /// button, busy, sending}. A row is {id, label, path, summary, names, size, measured, removable, state, stateText,
    /// sessionId, project, buildNames, canFree}.
    Q_PROPERTY(QVariantMap view READ view NOTIFY changed)
    /// The ids of `view.rows` and `view.removed`, for the lists of the card.
    Q_PROPERTY(QAbstractItemModel *rowIds READ rowIds CONSTANT)
    Q_PROPERTY(QAbstractItemModel *removedIds READ removedIds CONSTANT)
    /// Empty while nothing is asked: {title, warning, single, rows, finishing, changed, button, canFree}. A row is
    /// {id, label, path, size, scratch, finishesAgent, ticked}.
    Q_PROPERTY(QVariantMap confirmation READ confirmation NOTIFY changed)
public:
    CopiesController(RpcFunction rpc, AgentLookup session, QObject *parent = nullptr);

    bool supported() const { return m_supported; }
    void setSupported(bool on);
    int revision() const { return m_revision; }
    QAbstractItemModel *rowIds() { return &m_rowIds; }
    QAbstractItemModel *removedIds() { return &m_removedIds; }
    /// A name from outside as it reads: line breaks and turned text are spelled out.
    Q_INVOKABLE QString shown(const QString &text) const;
    QVariantMap view() const;
    QVariantMap confirmation() const;

    /// Whether the card is on screen: the list is read only then, so that nothing is measured for nobody.
    Q_INVOKABLE void setShown(bool shown);
    Q_INVOKABLE void load(bool measure = false);
    /// Shows what would be removed: all that can be, or one copy.
    Q_INVOKABLE void askFree(const QString &id = {});
    Q_INVOKABLE void toggle(const QString &id);
    Q_INVOKABLE void showNewList();
    Q_INVOKABLE void cancel();
    Q_INVOKABLE void confirm();
    Q_INVOKABLE void stop();
    Q_INVOKABLE void dismissResult();
    Q_INVOKABLE void restore(const QString &id);
    Q_INVOKABLE void countAsBuild(const QString &name, const QString &project);
    Q_INVOKABLE void copyPath(const QString &id) const;
    /// For the page of an agent whose copy was removed: {shown, words, scratch, offered, restoring, problem}.
    Q_INVOKABLE QVariantMap bar(const QString &session) const;
    Q_INVOKABLE void restoreFor(const QString &session);

    /// `copies_changed`.
    void take(const QJsonObject &copies);
    void connectionLost();

signals:
    void changed();

private:
    struct Confirm {
        QList<QJsonObject> rows;
        QSet<QString> excluded;
        QString only;
    };

    void bump();
    void apply(const QJsonObject &copies, int number);
    void sort(const QList<QJsonObject> &copies, bool settled);
    void lost(const QSet<QString> &ids);
    bool running() const;
    bool busy() const;
    bool isOpen(const QString &id) const;
    /// The job, unless it ended before this app started.
    bool recentJob() const;
    QList<QJsonObject> rows() const;
    QList<QJsonObject> removable(const QString &only) const;
    QString resultText() const;
    QJsonObject removedOf(const QString &session) const;

    RpcFunction m_rpc;
    AgentLookup m_session;
    CopyIds m_rowIds, m_removedIds;
    bool m_reread = false; ///< an answer was lost: the list is read after the reconnect, also with the card unseen
    bool m_supported = false, m_shown = false, m_loaded = false, m_measuring = false, m_sending = false;
    int m_revision = 0, m_loads = 0;
    /// Numbers the calls and the events: an answer older than what is shown is left out.
    int m_asked = 0, m_listTaken = 0, m_jobTaken = 0, m_lostAt = 0;
    QDateTime m_startedAt = QDateTime::currentDateTimeUtc();
    QHash<QString, QJsonObject> m_copies;
    QStringList m_order;
    QJsonArray m_removed;
    std::optional<QJsonObject> m_job;
    QStringList m_notListed;
    QString m_error, m_notice;
    std::optional<Confirm> m_confirm;
    QSet<QString> m_requested; ///< asked to be freed, without a result yet
    QSet<QString> m_unknown;   ///< asked for, and the connection or the answer was lost
    QSet<QString> m_gone;      ///< Core said they are removed, and no list has arrived since
    QSet<QString> m_restoring;
    std::optional<QJsonArray> m_dismissed;
    QHash<QString, QString> m_labels, m_problems;
    QHash<QString, QStringList> m_buildNames;
    QHash<QString, QList<QSet<QString>>> m_sendingNames; ///< sent and not answered yet, by project
};

} // namespace sy

// The plan screen (docs/api.md, "Plan"): every agent's goals and steps in one place. It only shows, and a click does what
// its button says; nothing here decides or checks anything an agent does. Texts come from agents: plain text, never markup.
#pragma once

#include <QAbstractListModel>
#include <QHash>
#include <QJsonObject>
#include <QSet>
#include <QTimer>
#include <QVariantMap>
#include <functional>
#include <optional>

#include "client/wire.h"
#include "models/insightcontrollers.h" // RpcFunction

namespace sy {

class QuestionsController;

/// The lines of the screen, each with a key: a new reading changes only the lines that differ, so the place the owner
/// scrolled to and the keyboard stay.
class PlanRows : public QAbstractListModel {
    Q_OBJECT
    Q_PROPERTY(int count READ rowCount NOTIFY countChanged)
public:
    using QAbstractListModel::QAbstractListModel;
    struct Row {
        QString key;
        QVariantMap data;
    };
    enum Role { KeyRole = Qt::UserRole + 1, RowRole };
    int rowCount(const QModelIndex &parent = {}) const override { return parent.isValid() ? 0 : int(m_rows.size()); }
    QVariant data(const QModelIndex &index, int role) const override;
    QHash<int, QByteArray> roleNames() const override { return {{KeyRole, "key"}, {RowRole, "row"}}; }
    void set(const QList<Row> &rows);
    Q_INVOKABLE int rowOf(const QString &key) const;
    Q_INVOKABLE QVariantMap at(int row) const { return row >= 0 && row < m_rows.size() ? m_rows[row].data : QVariantMap(); }

signals:
    void countChanged();

private:
    QList<Row> m_rows;
};

class PlanController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    Q_PROPERTY(bool loaded READ loaded NOTIFY changed)
    Q_PROPERTY(sy::PlanRows *rows READ rows CONSTANT)
    Q_PROPERTY(QVariantMap counts READ counts NOTIFY changed)
    Q_PROPERTY(QString summary READ summary NOTIFY changed)
    Q_PROPERTY(QString sinceLine READ sinceLine NOTIFY changed)
    Q_PROPERTY(QVariantList changes READ changes NOTIFY changed)
    Q_PROPERTY(QVariantList waits READ waits NOTIFY changed)
    /// Steps and pull requests that wait for the owner, as last read; questions are counted as they are.
    Q_PROPERTY(int otherWaits READ otherWaits NOTIFY changed)
    Q_PROPERTY(QStringList notes READ notes NOTIFY changed)
    Q_PROPERTY(QString taughtText READ taughtText NOTIFY changed)
    Q_PROPERTY(QString problem READ problem NOTIFY changed)
    Q_PROPERTY(bool showFinished READ showFinished WRITE setShowFinished NOTIFY changed)
    Q_PROPERTY(bool showHidden READ showHidden WRITE setShowHidden NOTIFY changed)
    /// [{id, title}] of the groups and of the goals, for the menus.
    Q_PROPERTY(QVariantList groups READ groups NOTIFY changed)
    Q_PROPERTY(QVariantList goals READ goals NOTIFY changed)
    Q_PROPERTY(int asking READ asking NOTIFY changed) // for askState()
public:
    using SessionLookup = std::function<std::optional<Session>(const QString &)>;
    PlanController(RpcFunction rpc, SessionLookup session, QuestionsController *terminals, QObject *parent = nullptr);

    bool supported() const { return m_supported; }
    void setSupported(bool on);
    /// Whether the owner sees the screen. Leaving it marks what was read as seen.
    void setShown(bool shown);
    /// plan_changed.
    void planChanged();
    void sessionChanged(const Session &session);
    /// Settings shows the taught text.
    Q_INVOKABLE void readOnce();

    bool loaded() const { return m_loaded; }
    PlanRows *rows() { return &m_rows; }
    QVariantMap counts() const;
    QString summary() const;
    QString sinceLine() const;
    QVariantList changes() const;
    QVariantList waits() const;
    int otherWaits() const;
    QStringList notes() const;
    QString taughtText() const { return m_plan.value("taught_text").toString(); }
    QString problem() const { return m_problem; }
    QVariantList groups() const;
    QVariantList goals() const;
    bool showFinished() const { return m_finished; }
    void setShowFinished(bool on);
    bool showHidden() const { return m_hidden; }
    void setShowHidden(bool on);
    int asking() const { return m_askRevision; }

    Q_INVOKABLE void toggle(const QString &goal);
    /// Opens what is needed to have this step on screen, and says in which row it is; -1: it is not in the plan.
    Q_INVOKABLE int reveal(const QString &goal, const QString &step);
    /// A click on a step: what it stands for.
    Q_INVOKABLE void open(const QString &goal, const QString &step);
    Q_INVOKABLE void answer(const QString &session);
    Q_INVOKABLE void openPull(const QString &session, const QString &url);
    Q_INVOKABLE void ask(const QString &session);
    /// "Asking…", "Asked." or why nothing was sent.
    Q_INVOKABLE QString askState(const QString &session) const { return m_askStates.value(session); }
    Q_INVOKABLE void markSeen();
    Q_INVOKABLE void edit(const QVariantMap &op);
    /// A goal dragged onto a goal (its agents work for that one) or onto a group (it moves there).
    Q_INVOKABLE void drop(const QString &goal, const QString &targetKey);
    /// For the tests: what the lines say depends on the time.
    void setClock(std::function<QDateTime()> clock) { m_now = std::move(clock); }
    void refreshTimes() { rebuild(); }

signals:
    void changed();
    void agentRequested(const QString &id, const QString &panel);
    void workerRequested(const QString &id, const QString &worker);
    void answerRequested(const QString &id);
    void linkRequested(const QString &url);

private:
    void read();
    void seen();
    void take(int asked, const RpcResult &result);
    void rebuild();
    QJsonObject goalById(const QString &id) const;
    QVariantMap stepRow(const QString &goal, const QJsonObject &step) const;

    RpcFunction m_rpc;
    SessionLookup m_session;
    QuestionsController *m_terminals;
    std::function<QDateTime()> m_now;
    bool m_supported = false, m_shown = false, m_loaded = false, m_finished = false, m_hidden = false;
    bool m_readThisVisit = false;
    int m_asked = 0, m_taken = 0, m_askRevision = 0;
    QJsonObject m_plan;
    QString m_problem;
    PlanRows m_rows;
    QHash<QString, bool> m_open; ///< goals the owner opened or closed
    QHash<QString, QString> m_askStates;
    QSet<QString> m_asks;
    QTimer m_poll;
};

} // namespace sy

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
    void update(int row, const QVariantMap &data);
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
    /// Skipped steps, and states this app does not know, with their counts.
    Q_PROPERTY(QString otherCounts READ otherCounts NOTIFY changed)
    /// Steps said to run whose agent stopped, in words; empty when there is none.
    Q_PROPERTY(QString staleLine READ staleLine NOTIFY changed)
    /// The line just gone to, for a moment.
    Q_PROPERTY(QString marked READ marked NOTIFY markedChanged)
    Q_PROPERTY(QString sinceLine READ sinceLine NOTIFY changed)
    Q_PROPERTY(QVariantList changes READ changes NOTIFY changed)
    Q_PROPERTY(QVariantList waits READ waits NOTIFY changed)
    /// What waits for the owner, as last read: the mark of the sidebar.
    Q_PROPERTY(int waitCount READ waitCount NOTIFY changed)
    Q_PROPERTY(QStringList notes READ notes NOTIFY changed)
    Q_PROPERTY(QString taughtText READ taughtText NOTIFY changed)
    Q_PROPERTY(QString problem READ problem NOTIFY changed)
    Q_PROPERTY(bool showFinished READ showFinished WRITE setShowFinished NOTIFY changed)
    Q_PROPERTY(bool showHidden READ showHidden WRITE setShowHidden NOTIFY changed)
    /// [{id, title}] of the groups and of the goals, for the menus.
    Q_PROPERTY(QVariantList groups READ groups NOTIFY changed)
    Q_PROPERTY(QVariantList goals READ goals NOTIFY changed)
    /// [{source, count}]: how many steps come from where.
    Q_PROPERTY(QVariantList sources READ sources NOTIFY changed)
    Q_PROPERTY(int asking READ asking NOTIFY changed) // for askState()
    /// The left column: "All agents", the agents under "Needs you", "Working" and "Finished", then "No agent".
    Q_PROPERTY(sy::PlanRows *agentRows READ agentRows CONSTANT)
    /// The lines of the chosen agent's page.
    Q_PROPERTY(sy::PlanRows *agentPage READ agentPage CONSTANT)
    /// "all", "none" or an agent's id; empty before the plan is read.
    Q_PROPERTY(QString chosen READ chosen NOTIFY changed)
    Q_PROPERTY(QVariantMap agentHead READ agentHead NOTIFY changed)
    /// [{id, label}]: the left column as a drop-down, for a narrow window.
    Q_PROPERTY(QVariantList agentChoices READ agentChoices NOTIFY changed)
public:
    using SessionLookup = std::function<std::optional<Session>(const QString &)>;
    PlanController(RpcFunction rpc, SessionLookup session, QuestionsController *terminals, QObject *parent = nullptr);

    bool supported() const { return m_supported; }
    void setSupported(bool on);
    /// Whether the owner sees the screen. Leaving it marks what was read as seen.
    void setShown(bool shown);
    /// Whether the window is on screen at all: nothing is read while it is not.
    void setWindowShown(bool shown);
    /// Whether the owner sees the General page of Settings, which shows the taught text: no gap then.
    void setSettingsShown(bool shown);
    /// The least time between two readings for the mark.
    void setIdleGap(int ms) { m_gap.setInterval(ms); }
    /// Shows or folds the done steps of a goal that is in work.
    Q_INVOKABLE void unfold(const QString &goal);
    /// plan_changed.
    void planChanged();
    /// What the lines say of their agents depends on them; several changes make one rebuild.
    void agentsChanged();
    bool loaded() const { return m_loaded; }
    /// Whether what is on the screen was read since the owner came to it.
    bool looked() const { return m_readThisVisit; }
    PlanRows *rows() { return &m_rows; }
    QVariantMap counts() const;
    QString summary() const;
    QString otherCounts() const;
    QString sinceLine() const;
    QString staleLine() const;
    QString marked() const { return m_marked; }
    /// The next step of this state after the last one gone to; returns its row, -1 when there is none.
    Q_INVOKABLE int next(const QString &state);
    /// The page is about to change without the owner having looked: nothing is marked seen.
    void keepUnseen() { m_readThisVisit = m_sawAll = false; }
    QVariantList changes() const;
    QVariantList waits() const;
    int waitCount() const { return int(m_plan.value("waits").toArray().size()); }
    QStringList notes() const;
    QString taughtText() const { return m_plan.value("taught_text").toString(); }
    QString problem() const { return m_problem.isEmpty() ? m_unread : m_problem; }
    QVariantList groups() const;
    QVariantList goals() const;
    QVariantList sources() const;
    /// Moves a group among the groups, or a goal among those of its group, one place up (-1) or down (+1).
    Q_INVOKABLE void shift(const QString &id, int by);
    bool showFinished() const { return m_finished; }
    void setShowFinished(bool on);
    bool showHidden() const { return m_hidden; }
    void setShowHidden(bool on);
    int asking() const { return m_askRevision; }

    PlanRows *agentRows() { return &m_agentRows; }
    PlanRows *agentPage() { return &m_agentPage; }
    QString chosen() const { return m_current; }
    QVariantMap agentHead() const { return m_head; }
    QVariantList agentChoices() const { return m_choices; }
    /// The owner picks a line of the left column.
    Q_INVOKABLE void choose(const QString &id);
    /// What was picked last, from the saved view.
    void setChoice(const QString &id) { m_wanted = id; }
    /// The line `by` places after the chosen one, headings left out: the arrow keys.
    Q_INVOKABLE void chooseNext(int by);
    /// "Show changes": all agents, without that being the pick.
    Q_INVOKABLE void showAll();
    /// The owner scrolled or clicked in what is shown: it is not swapped away under them.
    Q_INVOKABLE void keep() { m_ruled = false; }
    /// "done" or "next": the folded lines of the chosen agent's page.
    Q_INVOKABLE void unfoldAgent(const QString &section);
    Q_INVOKABLE void openAgent(const QString &session);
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
    void chose(const QString &id);
    void markedChanged();
    void agentRequested(const QString &id, const QString &panel);
    void workerRequested(const QString &id, const QString &worker);
    void answerRequested(const QString &id);
    void linkRequested(const QString &url);

private:
    void read();
    void glance();
    void seen();
    void take(int asked, const RpcResult &result, bool looked = true);
    void rebuild();
    void rebuildAgents(const QDateTime &now);
    void showPage(const QDateTime &now);
    void noteSeen();
    QList<PlanRows::Row> pageOf(const QString &agent, const QDateTime &now);
    QVariantMap headOf(const QString &agent, const QDateTime &now) const;
    QVariantMap goalRow(const QJsonObject &goal, const QDateTime &now) const;
    QList<QJsonObject> goalsOf(const QString &agent) const;
    QVariantList waitsAt(const QDateTime &now) const;
    void tick();
    void agentsTick();
    void tellAbove();
    QString signature(const QString &session) const;
    QVariantList sessionsOf(const QJsonObject &goal) const;
    void mark(const QString &key);
    void openPullUrl(const QString &session, const QString &url);
    QJsonObject goalById(const QString &id) const;
    QVariantMap stepRow(const QString &goal, const QJsonObject &step, const QDateTime &now) const;

    RpcFunction m_rpc;
    SessionLookup m_session;
    QuestionsController *m_terminals;
    std::function<QDateTime()> m_now;
    bool m_supported = false, m_shown = false, m_loaded = false, m_finished = false, m_hidden = false;
    bool m_readThisVisit = false;
    bool m_sawAll = false; ///< "All agents" was on screen with what was read in this visit
    int m_asked = 0, m_taken = 0, m_askRevision = 0;
    QJsonObject m_plan;
    QString m_problem, m_unread; ///< an edit that failed; a reading that did
    QSet<QString> m_unfolded;
    bool m_window = true, m_settings = false, m_glanceDue = false;
    QVariantList m_above;
    PlanRows m_rows, m_agentRows, m_agentPage;
    QString m_wanted, m_current; ///< picked by the owner; on the screen
    bool m_ruled = false; ///< nothing to show was found, so "all" is only for now
    QVariantMap m_head;
    QVariantList m_choices;
    QSet<QString> m_sections; ///< unfolded lines of agents' pages: "agent/section"
    QHash<QString, QString> m_asShown; ///< agent -> what the lines say of it
    QHash<QString, bool> m_open; ///< goals the owner opened or closed
    QHash<QString, QString> m_askStates;
    QSet<QString> m_asks;
    QTimer m_poll, m_later, m_unmark, m_gap, m_again;
    QString m_marked;
    QHash<QString, QString> m_gone; ///< state -> the step last gone to
};

} // namespace sy

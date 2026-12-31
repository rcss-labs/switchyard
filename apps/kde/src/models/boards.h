// Jira boards (docs/api.md, "Jira boards"): the chosen boards, the one on screen, and the tickets moved on it or sent
// from it to an agent. Core does both; the app asks once and shows what Core says. Texts come from Jira: plain, never markup.
#pragma once

#include <QDateTime>
#include <QHash>
#include <QJsonArray>
#include <QJsonObject>
#include <QSet>
#include <QTimer>
#include <QVariantList>

#include "models/plan.h" // PlanRows, RpcFunction

namespace sy {

class BoardsController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    /// The page is offered: Core has boards and one is chosen.
    Q_PROPERTY(bool listed READ listed NOTIFY changed)
    /// The names of the chosen boards, for the switch at the top, and which one is on screen.
    Q_PROPERTY(QStringList names READ names NOTIFY changed)
    Q_PROPERTY(int index READ index WRITE choose NOTIFY changed)
    /// {name, sprint, problem, more} of the board on screen.
    Q_PROPERTY(QVariantMap board READ board NOTIFY changed)
    Q_PROPERTY(QString readAgo READ readAgo NOTIFY changed)
    /// Why the owner's last call about the board on screen was refused.
    Q_PROPERTY(QString error READ error NOTIFY changed)
    /// Why the last reading failed; the next good one clears it.
    Q_PROPERTY(QString readError READ readError NOTIFY changed)
    /// [{name, rows}]: Jira's columns. Told only when the columns themselves change, so that a reading keeps the place.
    Q_PROPERTY(QVariantList columns READ columns NOTIFY columnsChanged)
    /// The column "Send to Agent".
    Q_PROPERTY(sy::PlanRows *sends READ sends CONSTANT)
    /// The choices of "Assignee" for the board on screen, {key, kind, id, name}; told only when they change.
    Q_PROPERTY(QVariantList assignees READ assignees NOTIFY assigneesChanged)
    /// The `key` of the choice in force.
    Q_PROPERTY(QString assignee READ assignee NOTIFY changed)
    /// "Showing X of Y tickets" while the choice is not "Everyone".
    Q_PROPERTY(QString shownTickets READ shownTickets NOTIFY changed)
    // The Jira card of Settings.
    Q_PROPERTY(QVariantList available READ available NOTIFY availableChanged)
    Q_PROPERTY(bool availableMore READ availableMore NOTIFY availableChanged)
    Q_PROPERTY(bool searching READ searching NOTIFY availableChanged)
    Q_PROPERTY(QString availableProblem READ availableProblem NOTIFY availableChanged)
    /// board id -> [{id, name}], filled by askStatuses().
    Q_PROPERTY(QVariantMap statuses READ statuses NOTIFY statusesChanged)
    /// board id -> why its statuses could not be read.
    Q_PROPERTY(QVariantMap statusProblems READ statusProblems NOTIFY statusesChanged)
    /// Core can move a ticket to another column (`board_moves`).
    Q_PROPERTY(bool moves READ moves NOTIFY changed)
    /// {board, key, choices: [{id, name}]} while a move waits for the owner to say which status is meant.
    Q_PROPERTY(QVariantMap question READ question NOTIFY questionChanged)
public:
    explicit BoardsController(RpcFunction rpc, QObject *parent = nullptr);

    void setSupported(bool on);
    /// The stored choices of "Assignee", {kind, id, name} by board id.
    void setAssigneeChoices(const QHash<quint64, QVariantMap> &choices);
    /// Stores one; an empty map is "Everyone".
    std::function<void(quint64, const QVariantMap &)> keepAssignee;
    void setMoves(bool on);
    /// `Settings.jira_boards`.
    void setChosen(const QJsonArray &chosen);
    /// Whether the owner sees the page: it is read when it opens.
    void setShown(bool shown);
    /// boards_changed.
    void boardsChanged();

    bool supported() const { return m_supported; }
    bool listed() const { return m_supported && !m_chosen.isEmpty(); }
    QStringList names() const;
    int index() const;
    Q_INVOKABLE void choose(int index);
    QVariantMap board() const;
    QString readAgo() const;
    QString error() const { return m_errors.value(m_current); }
    QString readError() const { return m_readBoard == 0 || m_readBoard == m_current ? m_readError : QString(); }
    QVariantMap statusProblems() const { return m_statusProblems; }
    QVariantList columns() const { return m_columns; }
    PlanRows *sends() { return &m_sends; }
    QVariantList assignees() const { return m_assignees; }
    QString assignee() const { return m_assignee; }
    QString shownTickets() const { return m_shownTickets; }
    /// One of assignees(). Taken whole: its name is stored, also when the list has changed since it was offered.
    Q_INVOKABLE void chooseAssignee(const QVariantMap &entry);
    QVariantList available() const { return m_available; }
    bool availableMore() const { return m_more; }
    bool searching() const { return m_searching; }
    QString availableProblem() const { return m_availableProblem; }
    QVariantMap statuses() const { return m_statuses; }

    Q_INVOKABLE void refresh();
    /// Once for a ticket: nothing while it is on its way, also when a drop comes twice.
    Q_INVOKABLE void send(const QString &key, const QString &repoPath = {}, const QString &baseBranch = {});
    Q_INVOKABLE void retry(const QString &key);
    Q_INVOKABLE void remove(const QString &key);
    bool moves() const { return m_movable; }
    QVariantMap question() const { return m_question; }
    /// [{column, name}]: where this ticket of the board on screen can be moved now.
    Q_INVOKABLE QVariantList moveTargets(const QString &key) const;
    Q_INVOKABLE void move(const QString &key, int column);
    /// The owner's answer to question(); an empty status is "Cancel".
    Q_INVOKABLE void answerMove(double board, const QString &key, const QString &status);
    Q_INVOKABLE void search(const QString &query);
    Q_INVOKABLE void askStatuses(double id);

signals:
    void changed();
    void columnsChanged();
    void assigneesChanged();
    void questionChanged();
    void availableChanged();
    void statusesChanged();
    /// The agent that already has a ticket just sent.
    void agentRequested(const QString &session);

private:
    /// A ticket on its way to another column, which `to` names by its status ids.
    struct Move {
        quint64 board;
        QString key;
        QJsonArray to;
        QVariantList choose; ///< not empty: the owner is asked
    };
    int moving(quint64 board, const QString &key) const; ///< its place in m_moves, or -1
    void askMove(quint64 board, const QString &key, const QJsonArray &to);
    void read();
    void take(const QJsonObject &view);
    void rebuild();
    void readWorked();
    void call(const QString &method, const QString &key, QJsonObject params);
    void answered(quint64 board, const QJsonObject &send);
    QJsonObject view(quint64 id) const;

    RpcFunction m_rpc;
    bool m_supported = false, m_movable = false, m_shown = false, m_searching = false, m_more = false;
    QJsonArray m_chosen;
    QList<QJsonObject> m_views;
    quint64 m_current = 0;
    int m_asked = 0, m_searched = 0;
    QList<Move> m_moves;
    QVariantMap m_question;
    QSet<QString> m_pending; ///< "board/key" of the calls on their way
    QHash<quint64, QString> m_errors; ///< board -> why the owner's last call about it was refused
    QString m_readError, m_availableProblem;
    quint64 m_readBoard = 0; ///< the board whose reading failed; 0: all of them
    QVariantList m_columns, m_available;
    QStringList m_columnNames;
    QList<PlanRows *> m_columnRows;
    PlanRows m_sends;
    QVariantMap m_statuses, m_statusProblems;
    QHash<quint64, QVariantMap> m_assigneeChoices;
    QVariantList m_assignees;
    QString m_assignee, m_shownTickets;
    QTimer m_minute;
};

} // namespace sy

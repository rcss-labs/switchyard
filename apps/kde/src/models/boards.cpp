#include "models/boards.h"

#include <QHash>
#include <algorithm>

namespace sy {

namespace {
/// Core's sentence for a send that needs the setting "In Progress means" (crates/proto/src/boards.rs).
const QLatin1String kChooseInProgress("Choose what In Progress means for this board");

quint64 idOf(const QJsonObject &o) { return quint64(o.value("id").toDouble()); }
QString pendingKey(quint64 board, const QString &key) { return QString::number(board) + '/' + key; }

/// A choice of "Assignee": "everyone", "me", "unassigned" or a "person", who is told apart by the account id, and by
/// the name where there is none.
QVariantMap assigneeEntry(const QString &kind, const QString &id = {}, const QString &name = {})
{
    QString key = kind, shown = name;
    if (kind == QLatin1String("everyone")) shown = QStringLiteral("Everyone");
    else if (kind == QLatin1String("me")) shown = QStringLiteral("Assigned to me");
    else if (kind == QLatin1String("unassigned")) shown = QStringLiteral("Unassigned");
    else key = id.isEmpty() ? "name:" + name : "id:" + id;
    return {{"key", key}, {"kind", kind}, {"id", id}, {"name", shown}};
}

bool holds(const QJsonValue &column, const QString &key)
{
    for (const auto &t : column.toObject().value("tickets").toArray())
        if (t.toObject().value("key").toString() == key) return true;
    return false;
}

/// The columns with the ticket in the one of these statuses. Where it is there already, it keeps its place.
QJsonArray placed(QJsonArray columns, const QString &key, const QJsonArray &statuses, bool moving)
{
    int target = -1;
    for (int i = 0; i < columns.size(); ++i)
        if (columns.at(i).toObject().value("status_ids").toArray() == statuses) target = i;
    QJsonObject ticket;
    for (int i = 0; i < columns.size(); ++i) {
        QJsonObject column = columns.at(i).toObject();
        QJsonArray tickets = column.value("tickets").toArray();
        for (int j = 0; j < tickets.size(); ++j) {
            QJsonObject t = tickets.at(j).toObject();
            if (t.value("key").toString() != key) continue;
            if (moving) t.insert("moving", true);
            if (target < 0 || i == target) {
                tickets[j] = t;
            } else {
                ticket = t;
                tickets.removeAt(j);
            }
            column.insert("tickets", tickets);
            columns[i] = column;
            break;
        }
    }
    if (!ticket.isEmpty() && !holds(columns.at(target), key)) {
        QJsonObject column = columns.at(target).toObject();
        QJsonArray tickets = column.value("tickets").toArray();
        tickets << ticket;
        column.insert("tickets", tickets);
        columns[target] = column;
    }
    return columns;
}

QVariantMap assigneeOf(const QJsonObject &ticket)
{
    const QString id = ticket.value("assignee_id").toString(), name = ticket.value("assignee").toString();
    if (id.isEmpty() && name.isEmpty()) return assigneeEntry(QStringLiteral("unassigned"));
    return assigneeEntry(QStringLiteral("person"), id, name.isEmpty() ? id : name);
}
}

BoardsController::BoardsController(RpcFunction rpc, QObject *parent) : QObject(parent), m_rpc(std::move(rpc)), m_sends(this)
{
    // "read N min ago" goes on while the page is looked at.
    m_minute.setInterval(20000);
    connect(&m_minute, &QTimer::timeout, this, &BoardsController::changed);
}

void BoardsController::setSupported(bool on)
{
    if (m_supported == on) {
        if (on && m_shown) read(); // a Core that is back may have read since
        return;
    }
    m_supported = on;
    m_pending.clear();
    if (!on) m_views.clear(), m_moves.clear();
    rebuild();
    if (on && m_shown) refresh(), read();
}

void BoardsController::setMoves(bool on)
{
    if (m_movable == on) return;
    m_movable = on;
    if (!on) m_moves.clear();
    rebuild();
}

void BoardsController::setChosen(const QJsonArray &chosen)
{
    if (m_chosen == chosen) return;
    m_chosen = chosen;
    bool there = false;
    for (const auto &c : chosen) there = there || idOf(c.toObject()) == m_current;
    if (!there) m_current = chosen.isEmpty() ? 0 : idOf(chosen.first().toObject());
    rebuild();
    if (m_shown) read();
}

void BoardsController::setShown(bool shown)
{
    if (m_shown == shown) return;
    m_shown = shown;
    if (!shown) {
        m_minute.stop();
        return;
    }
    m_minute.start();
    m_errors.clear();
    m_readError.clear();
    read();
    refresh();
}

void BoardsController::boardsChanged()
{
    // Out of sight nothing is asked: opening the page reads.
    if (m_shown) read();
}

void BoardsController::read()
{
    if (!m_supported) return;
    const int asked = ++m_asked;
    m_rpc(QStringLiteral("boards.list"), {}, [this, asked](const RpcResult &r) {
        if (asked != m_asked) return;
        if (!r.ok) {
            m_readBoard = 0;
            m_readError = r.errorMessage;
        } else {
            readWorked();
            m_views.clear();
            for (const auto &v : r.result.toArray()) m_views << v.toObject();
        }
        rebuild();
    });
}

void BoardsController::refresh()
{
    if (!listed()) return;
    const quint64 board = m_current;
    m_rpc(QStringLiteral("boards.refresh"), {{"id", double(board)}}, [this, board](const RpcResult &r) {
        if (!r.ok) {
            m_readBoard = board;
            m_readError = r.errorMessage;
            emit changed();
        } else {
            readWorked();
            take(r.result.toObject());
        }
    });
}

void BoardsController::readWorked()
{
    m_readError.clear();
    m_readBoard = 0;
}

void BoardsController::take(const QJsonObject &view)
{
    if (!view.contains("id")) return;
    bool found = false;
    for (QJsonObject &v : m_views)
        if (idOf(v) == idOf(view)) v = view, found = true;
    if (!found) m_views << view;
    rebuild();
}

QJsonObject BoardsController::view(quint64 id) const
{
    for (const QJsonObject &v : m_views)
        if (idOf(v) == id) return v;
    return {};
}

QStringList BoardsController::names() const
{
    QStringList out;
    for (const auto &c : m_chosen) out << c.toObject().value("name").toString();
    return out;
}

int BoardsController::index() const
{
    for (int i = 0; i < m_chosen.size(); ++i)
        if (idOf(m_chosen.at(i).toObject()) == m_current) return i;
    return -1;
}

void BoardsController::choose(int index)
{
    if (index < 0 || index >= m_chosen.size() || idOf(m_chosen.at(index).toObject()) == m_current) return;
    m_current = idOf(m_chosen.at(index).toObject());
    rebuild();
}

QVariantMap BoardsController::board() const
{
    const QJsonObject v = view(m_current);
    return {{"id", double(m_current)}, {"sprint", v.value("sprint").toString()}, {"problem", v.value("problem").toString()},
            {"more", v.value("more").toBool()}, {"read", v.contains("read_at")}};
}

void BoardsController::setAssigneeChoices(const QHash<quint64, QVariantMap> &choices)
{
    m_assigneeChoices = choices;
    rebuild();
}

void BoardsController::chooseAssignee(const QVariantMap &entry)
{
    const QString kind = entry.value("kind").toString();
    if (!m_current || kind.isEmpty()) return;
    QVariantMap choice;
    if (kind != QLatin1String("everyone"))
        choice = {{"kind", kind}, {"id", entry.value("id").toString()},
                  {"name", kind == QLatin1String("person") ? entry.value("name").toString() : QString()}};
    if (choice.isEmpty()) m_assigneeChoices.remove(m_current);
    else m_assigneeChoices.insert(m_current, choice);
    if (keepAssignee) keepAssignee(m_current, choice);
    rebuild();
}

QString BoardsController::readAgo() const
{
    const QDateTime at = QDateTime::fromString(view(m_current).value("read_at").toString(), Qt::ISODateWithMs);
    if (!at.isValid()) return {};
    const qint64 minutes = qMax<qint64>(0, at.secsTo(QDateTime::currentDateTimeUtc()) / 60);
    if (minutes < 1) return QStringLiteral("read just now");
    if (minutes < 60) return QStringLiteral("read %1 min ago").arg(minutes);
    return QStringLiteral("read %1 h ago").arg(minutes / 60);
}

void BoardsController::rebuild()
{
    const QJsonObject v = view(m_current);
    QHash<QString, QJsonObject> tickets;
    for (const auto &column : v.value("columns").toArray())
        for (const auto &t : column.toObject().value("tickets").toArray())
            tickets.insert(t.toObject().value("key").toString(), t.toObject());

    // A ticket on its way, or with a problem, stands in "Send to Agent" and nowhere else.
    QList<PlanRows::Row> sends;
    QSet<QString> sending;
    auto addSend = [&](const QString &key, QVariantMap row) {
        const QJsonObject ticket = tickets.value(key);
        row.insert("url", ticket.value("url").toString());
        if (row.value("title").toString().isEmpty()) row.insert("title", ticket.value("title").toString());
        row.insert("needsSetting", row.value("problem").toString() == kChooseInProgress);
        sends.append({key, row});
        sending.insert(key);
    };
    for (const auto &value : v.value("sends").toArray()) {
        const QJsonObject send = value.toObject();
        if (send.value("state").toString() == QLatin1String("started")) continue; // it is in its real column
        addSend(send.value("key").toString(), send.toVariantMap());
    }
    // Asked and not answered yet.
    for (const QString &pending : std::as_const(m_pending)) {
        if (!pending.startsWith(QString::number(m_current) + '/')) continue;
        const QString key = pending.section('/', 1);
        if (!sending.contains(key)) addSend(key, {{"key", key}, {"state", "running"}});
    }

    const QString me = v.value("me").toString();
    const QVariantMap stored = m_assigneeChoices.value(m_current);
    QVariantMap chosen = assigneeEntry(stored.value("kind", "everyone").toString(), stored.value("id").toString(),
                                       stored.value("name").toString());
    // Without an account "me" is nobody: everything is shown, and the stored choice waits for the account.
    if (chosen.value("kind") == QLatin1String("me") && me.isEmpty()) chosen = assigneeEntry(QStringLiteral("everyone"));
    const QString kind = chosen.value("kind").toString(), wanted = chosen.value("key").toString();
    const auto passes = [&](const QJsonObject &ticket) {
        if (kind == QLatin1String("everyone")) return true;
        if (kind == QLatin1String("me")) return ticket.value("assignee_id").toString() == me;
        return assigneeOf(ticket).value("key").toString() == wanted;
    };

    QHash<QString, QVariantMap> people;
    // Someone chosen who has no ticket now is still listed, by the stored name.
    if (kind == QLatin1String("person")) people.insert(wanted, chosen);
    for (const QJsonObject &ticket : std::as_const(tickets)) {
        const QVariantMap entry = assigneeOf(ticket);
        if (entry.value("kind") == QLatin1String("person")) people.insert(entry.value("key").toString(), entry);
    }
    QList<QVariantMap> sorted = people.values();
    std::sort(sorted.begin(), sorted.end(), [](const QVariantMap &x, const QVariantMap &y) {
        const int by = x.value("name").toString().compare(y.value("name").toString(), Qt::CaseInsensitive);
        return by ? by < 0 : x.value("key").toString() < y.value("key").toString();
    });
    QVariantList assignees{assigneeEntry(QStringLiteral("everyone"))};
    if (!me.isEmpty()) assignees << assigneeEntry(QStringLiteral("me"));
    assignees << assigneeEntry(QStringLiteral("unassigned"));
    for (const QVariantMap &person : std::as_const(sorted)) assignees << person;

    int shownCount = 0, all = 0;
    QJsonArray arranged = v.value("columns").toArray();
    QVariantMap question;
    for (const Move &move : std::as_const(m_moves)) {
        if (move.board == m_current) arranged = placed(arranged, move.key, move.to, true);
        if (question.isEmpty() && !move.choose.isEmpty())
            question = {{"board", double(move.board)}, {"key", move.key}, {"choices", move.choose}};
    }

    QVariantList columns;
    QStringList names;
    QList<QList<PlanRows::Row>> rows;
    for (const auto &value : std::as_const(arranged)) {
        const QJsonObject column = value.toObject();
        names << column.value("name").toString();
        QList<PlanRows::Row> in;
        for (const auto &t : column.value("tickets").toArray()) {
            const QString key = t.toObject().value("key").toString();
            if (sending.contains(key)) continue;
            ++all;
            if (passes(t.toObject())) in.append({key, t.toObject().toVariantMap()}), ++shownCount;
        }
        rows << in;
    }
    const bool other = names != m_columnNames;
    if (other) {
        for (PlanRows *old : std::as_const(m_columnRows)) old->deleteLater();
        m_columnRows.clear();
        for (const QString &name : std::as_const(names)) {
            auto *model = new PlanRows(this);
            m_columnRows << model;
            columns << QVariantMap{{"name", name}, {"rows", QVariant::fromValue<QObject *>(model)}};
        }
        m_columnNames = names;
        m_columns = columns;
    }
    for (int i = 0; i < rows.size(); ++i) m_columnRows[i]->set(rows[i]);
    m_sends.set(sends);
    m_assignee = wanted;
    m_shownTickets = kind == QLatin1String("everyone") || !v.contains("read_at")
                         ? QString() : QStringLiteral("Showing %1 of %2 tickets").arg(shownCount).arg(all);
    if (assignees != m_assignees) {
        m_assignees = assignees;
        emit assigneesChanged();
    }
    if (other) emit columnsChanged();
    emit changed();
    if (question != m_question) {
        m_question = question;
        emit questionChanged();
    }
}

int BoardsController::moving(quint64 board, const QString &key) const
{
    for (int i = 0; i < m_moves.size(); ++i)
        if (m_moves.at(i).board == board && m_moves.at(i).key == key) return i;
    return -1;
}

QVariantList BoardsController::moveTargets(const QString &key) const
{
    QVariantList out;
    if (!m_movable || !listed() || moving(m_current, key) >= 0 || m_pending.contains(pendingKey(m_current, key))) return out;
    const QJsonArray columns = view(m_current).value("columns").toArray();
    bool there = false;
    for (int i = 0; i < columns.size(); ++i) {
        const QJsonObject column = columns.at(i).toObject();
        if (holds(column, key)) there = true;
        else if (!column.value("status_ids").toArray().isEmpty())
            out << QVariantMap{{"column", i}, {"name", column.value("name").toString()}};
    }
    return there ? out : QVariantList();
}

void BoardsController::move(const QString &key, int column)
{
    bool offered = false;
    for (const QVariant &target : moveTargets(key)) offered = offered || target.toMap().value("column").toInt() == column;
    if (!offered) return;
    const quint64 board = m_current;
    const QJsonArray to = view(board).value("columns").toArray().at(column).toObject().value("status_ids").toArray();
    m_moves.append({board, key, to, {}});
    m_errors.remove(board);
    rebuild();
    askMove(board, key, to);
}

void BoardsController::answerMove(double board, const QString &key, const QString &status)
{
    const int at = moving(quint64(board), key);
    if (at < 0 || m_moves.at(at).choose.isEmpty()) return;
    if (status.isEmpty()) m_moves.removeAt(at);
    else m_moves[at].choose.clear();
    rebuild();
    if (!status.isEmpty()) askMove(quint64(board), key, {status});
}

void BoardsController::askMove(quint64 board, const QString &key, const QJsonArray &to)
{
    const QJsonObject params{{"board_id", double(board)}, {"key", key}, {"to", to}};
    // The client sets no time limit of its own: Core may take 25 seconds, and a lost connection answers with an error.
    m_rpc(QStringLiteral("boards.move"), params, [this, board, key](const RpcResult &r) {
        const int at = moving(board, key);
        if (at < 0) return;
        const QJsonArray choose = r.result.toObject().value("choose").toArray();
        if (r.ok && !r.result.toObject().value("moved").toBool() && !choose.isEmpty()) {
            m_moves[at].choose = choose.toVariantList();
            rebuild();
            return;
        }
        const Move move = m_moves.takeAt(at);
        if (!r.ok) m_errors.insert(board, key + ": " + r.errorMessage);
        else if (r.result.toObject().value("moved").toBool())
            // Shown there until the board is read again.
            for (QJsonObject &v : m_views)
                if (idOf(v) == board) v.insert("columns", placed(v.value("columns").toArray(), key, move.to, false));
        rebuild();
        read();
    });
}

void BoardsController::send(const QString &key, const QString &repoPath, const QString &baseBranch)
{
    if (moving(m_current, key) >= 0) return;
    for (const auto &value : view(m_current).value("sends").toArray()) {
        const QJsonObject send = value.toObject();
        if (send.value("key").toString() == key && send.value("state").toString() == QLatin1String("running")) return;
    }
    QJsonObject params;
    if (!repoPath.trimmed().isEmpty()) params.insert("repo_path", repoPath.trimmed());
    if (!baseBranch.trimmed().isEmpty()) params.insert("base_branch", baseBranch.trimmed());
    call(QStringLiteral("boards.send"), key, params);
}

void BoardsController::retry(const QString &key) { call(QStringLiteral("boards.retry"), key, {}); }
void BoardsController::remove(const QString &key) { call(QStringLiteral("boards.remove"), key, {}); }

void BoardsController::call(const QString &method, const QString &key, QJsonObject params)
{
    const quint64 board = m_current;
    const QString pending = pendingKey(board, key);
    if (!listed() || key.isEmpty() || m_pending.contains(pending)) return;
    m_pending.insert(pending);
    m_errors.remove(board);
    params.insert("board_id", double(board));
    params.insert("key", key);
    rebuild();
    m_rpc(method, params, [this, board, key, pending](const RpcResult &r) {
        m_pending.remove(pending);
        if (!r.ok) m_errors.insert(board, key + ": " + r.errorMessage);
        else answered(board, r.result.toObject());
        rebuild();
        if (r.ok) read();
    });
}

/// The send as Core answered it, until the board is read again: a second drop finds it.
void BoardsController::answered(quint64 board, const QJsonObject &send)
{
    const QString key = send.value("key").toString();
    if (key.isEmpty()) return; // boards.remove
    for (QJsonObject &v : m_views) {
        if (idOf(v) != board) continue;
        QJsonArray sends;
        for (const auto &s : v.value("sends").toArray())
            if (s.toObject().value("key").toString() != key) sends << s;
        sends << send;
        v.insert("sends", sends);
    }
    // There was an agent already: it opens, unless the owner has moved on.
    const QString session = send.value("session_id").toString();
    if (m_shown && send.value("state").toString() == QLatin1String("started") && !session.isEmpty()) emit agentRequested(session);
}

void BoardsController::search(const QString &query)
{
    if (!m_supported) return;
    const int asked = ++m_searched;
    m_searching = true;
    m_availableProblem.clear();
    emit availableChanged();
    QJsonObject params;
    if (!query.trimmed().isEmpty()) params.insert("query", query.trimmed());
    m_rpc(QStringLiteral("boards.available"), params, [this, asked](const RpcResult &r) {
        if (asked != m_searched) return;
        m_searching = false;
        m_availableProblem = r.ok ? QString() : r.errorMessage;
        m_available = r.result.toObject().value("boards").toArray().toVariantList();
        m_more = r.result.toObject().value("more").toBool();
        emit availableChanged();
    });
}

void BoardsController::askStatuses(double id)
{
    if (!m_supported) return;
    const QString key = QString::number(quint64(id));
    m_rpc(QStringLiteral("boards.statuses"), {{"id", id}}, [this, key](const RpcResult &r) {
        if (!r.ok) {
            // The choice stays as it is stored.
            m_statusProblems.insert(key, r.errorMessage);
        } else {
            m_statuses.insert(key, r.result.toArray().toVariantList());
            m_statusProblems.remove(key);
        }
        emit statusesChanged();
    });
}

} // namespace sy

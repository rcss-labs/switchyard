// Jira boards in the fake Core (docs/api.md, "Jira boards"): invented boards and tickets, and no Jira anywhere.
#include "fakedaemon.h"

#include <QDateTime>
#include <QJsonArray>

#include "client/wire.h"

namespace {
/// An empty name: nobody has the ticket.
QJsonObject ticket(const QString &key, const QString &title, const QString &status, const QString &session = {},
                   const QString &assignee = "Bo Example", const QString &account = "acc-bo")
{
    QJsonObject t{{"key", key}, {"title", title}, {"url", "https://example.atlassian.net/browse/" + key},
                  {"status", status}, {"type_label", "Task"}, {"priority", "High"}};
    if (!assignee.isEmpty()) t.insert("assignee", assignee), t.insert("assignee_id", account);
    if (!session.isEmpty()) t.insert("session_id", session);
    return t;
}
QJsonObject column(const QString &name, const QString &status, const QJsonArray &tickets)
{
    return {{"name", name}, {"status_ids", QJsonArray{status}}, {"tickets", tickets}};
}
}

void FakeDaemon::installBoards()
{
    const auto unknown = [] { return FakeReply::error(sy::error_code::MethodNotFound, "unknown method"); };
    const auto handle = [this, unknown](const QString &method, FakeServer::Handler then) {
        m_server.setHandler(method, [this, unknown, then](const QJsonObject &p) {
            return capabilities.contains("jira_boards") ? then(p) : unknown();
        });
    };
    const auto view = [this](const QJsonValue &id) {
        for (const QJsonObject &board : std::as_const(boardViews))
            if (board.value("id") == id) return board;
        return QJsonObject();
    };
    handle("boards.list", [this](const QJsonObject &) {
        QJsonArray all;
        for (const QJsonObject &board : std::as_const(boardViews)) all << board;
        return FakeReply::ok(all);
    });
    handle("boards.refresh", [this, view](const QJsonObject &p) {
        boardCalls << qMakePair(QStringLiteral("boards.refresh"), p);
        return FakeReply::ok(view(p.value("id")));
    });
    handle("boards.available", [](const QJsonObject &p) {
        const QString query = p.value("query").toString();
        QJsonArray found;
        for (const auto &[id, name, kind] : {std::tuple{7, "Platform board", "scrum"}, {8, "Web board", "kanban"}, {9, "Data board", "simple"}})
            if (QString::fromLatin1(name).contains(query, Qt::CaseInsensitive))
                found << QJsonObject{{"id", id}, {"name", name}, {"kind", kind}, {"project", "FIX"}};
        return FakeReply::ok(QJsonObject{{"boards", found}, {"more", query.isEmpty()}});
    });
    handle("boards.statuses", [](const QJsonObject &) {
        return FakeReply::ok(QJsonArray{QJsonObject{{"id", "1"}, {"name", "To Do"}}, QJsonObject{{"id", "3"}, {"name", "In Progress"}},
                                        QJsonObject{{"id", "4"}, {"name", "In Review"}}});
    });
    const auto sendOf = [](const QString &key, const QString &state, const QString &session) {
        QJsonObject send{{"key", key}, {"title", "Ticket " + key}, {"step", "move"}, {"state", state}};
        if (!session.isEmpty()) send.insert("session_id", session);
        return send;
    };
    handle("boards.send", [this, sendOf](const QJsonObject &p) {
        boardCalls << qMakePair(QStringLiteral("boards.send"), p);
        if (boardSendDeferred) return FakeReply::defer();
        const QString key = p.value("key").toString();
        const bool there = !boardSendAgent.isEmpty();
        const QJsonObject send = sendOf(key, there ? "started" : "running", boardSendAgent);
        if (!there) setSend(quint64(p.value("board_id").toDouble()), key, send);
        return FakeReply::ok(send);
    });
    handle("boards.move", [this, unknown](const QJsonObject &p) {
        if (!capabilities.contains("board_moves")) return unknown();
        boardCalls << qMakePair(QStringLiteral("boards.move"), p);
        if (boardMoveDeferred) return FakeReply::defer();
        if (!boardMoveProblem.isEmpty()) return FakeReply::error(-32005, boardMoveProblem);
        if (!boardMoveChoose.isEmpty())
            return FakeReply::ok(QJsonObject{{"moved", false}, {"choose", std::exchange(boardMoveChoose, {})}});
        moveTicket(quint64(p.value("board_id").toDouble()), p.value("key").toString(), p.value("to").toArray().first().toString());
        return FakeReply::ok(QJsonObject{{"moved", true}, {"choose", QJsonArray()}});
    });
    handle("boards.retry", [this, sendOf](const QJsonObject &p) {
        boardCalls << qMakePair(QStringLiteral("boards.retry"), p);
        const QString key = p.value("key").toString();
        const QJsonObject send = sendOf(key, "running", {});
        setSend(quint64(p.value("board_id").toDouble()), key, send);
        return FakeReply::ok(send);
    });
    handle("boards.remove", [this](const QJsonObject &p) {
        boardCalls << qMakePair(QStringLiteral("boards.remove"), p);
        setSend(quint64(p.value("board_id").toDouble()), p.value("key").toString(), {});
        return FakeReply::ok();
    });
}

void FakeDaemon::seedBoards()
{
    const QString now = QDateTime::currentDateTimeUtc().addSecs(-65).toString(Qt::ISODate);
    boardViews = {
        {{"id", 7}, {"name", "Platform board"}, {"kind", "scrum"}, {"sprint", "Sprint 41"}, {"read_at", now}, {"more", false}, {"me", "acc-ada"},
         {"sends", QJsonArray()},
         {"columns", QJsonArray{column("To Do", "1", {ticket("FIX-1", "Fix <b>login</b>", "To Do"), ticket("FIX-2", "Rotate keys", "To Do", {}, "Ada Example", "acc-ada")}),
                                column("In Progress", "3", {ticket("FIX-3", "Renew the certificate", "In Progress", "s1")}),
                                column("Done", "5", {ticket("FIX-4", "Write the notes", "Done", {}, {}, {})})}}},
        {{"id", 8}, {"name", "Web board"}, {"kind", "kanban"}, {"read_at", now}, {"more", true}, {"sends", QJsonArray()},
         {"problem", "Jira cannot be reached"},
         {"columns", QJsonArray{column("Selected", "1", {ticket("WEB-1", "New front page", "Selected")})}}},
    };
    QJsonObject stored = settings.toJson();
    stored.insert("jira_boards", QJsonArray{QJsonObject{{"id", 7}, {"name", "Platform board"}},
                                            QJsonObject{{"id", 8}, {"name", "Web board"}}});
    settings = sy::Settings::fromJson(stored);
    if (!capabilities.contains("jira_boards")) capabilities << "jira_boards";
}

void FakeDaemon::setSend(quint64 board, const QString &key, const QJsonObject &send)
{
    for (QJsonObject &view : boardViews) {
        if (quint64(view.value("id").toDouble()) != board) continue;
        QJsonArray sends;
        for (const auto &s : view.value("sends").toArray())
            if (s.toObject().value("key").toString() != key) sends << s;
        if (!send.isEmpty()) sends << send;
        view.insert("sends", sends);
    }
    boardsChanged(board);
}

void FakeDaemon::moveTicket(quint64 board, const QString &key, const QString &status)
{
    for (QJsonObject &view : boardViews) {
        if (quint64(view.value("id").toDouble()) != board) continue;
        QJsonObject moved;
        QJsonArray columns;
        for (const auto &value : view.value("columns").toArray()) {
            QJsonObject column = value.toObject();
            QJsonArray tickets;
            for (const auto &t : column.value("tickets").toArray())
                if (t.toObject().value("key").toString() == key) moved = t.toObject();
                else tickets << t;
            column.insert("tickets", tickets);
            columns << column;
        }
        for (int i = 0; i < columns.size(); ++i) {
            QJsonObject column = columns.at(i).toObject();
            if (moved.isEmpty() || !column.value("status_ids").toArray().contains(status)) continue;
            QJsonArray tickets = column.value("tickets").toArray();
            tickets << moved;
            column.insert("tickets", tickets);
            columns[i] = column;
        }
        view.insert("columns", columns);
    }
    boardsChanged(board);
}

void FakeDaemon::boardsChanged(quint64 id)
{
    m_server.pushEvent({{"type", "boards_changed"}, {"data", QJsonObject{{"id", double(id)}}}});
}

int FakeDaemon::boardCount(const QString &method) const
{
    int n = 0;
    for (const auto &call : boardCalls) n += call.first == method;
    return n;
}

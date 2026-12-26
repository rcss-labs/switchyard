#include "fakeserver.h"

#include <QJsonDocument>

FakeServer::Handler fakeTelemetry(const QString &method); // faketelemetry.cpp

FakeServer::FakeServer(const QString &socketPath, QObject *parent) : QObject(parent), m_path(socketPath)
{
    connect(&m_server, &QLocalServer::newConnection, this, &FakeServer::onConnection);
}

FakeServer::~FakeServer()
{
    // Child sockets are destroyed after our members; stop their lambdas touching us first.
    for (auto *c : std::as_const(m_clients)) { c->disconnect(this); c->abort(); }
    m_server.close();
}

bool FakeServer::listen()
{
    QLocalServer::removeServer(m_path);
    m_server.setSocketOptions(QLocalServer::UserAccessOption);
    return m_server.listen(m_path);
}

void FakeServer::close()
{
    dropClients();
    m_server.close();
}

void FakeServer::dropClients()
{
    const auto clients = m_clients;
    for (auto *c : clients) c->disconnectFromServer();
}

int FakeServer::countOf(const QString &method) const
{
    int n = 0;
    for (const auto &r : m_log) n += r.first == method;
    return n;
}

void FakeServer::onConnection()
{
    while (auto *socket = m_server.nextPendingConnection()) {
        m_clients << socket;
        connect(socket, &QLocalSocket::readyRead, this, [this, socket] { onReadyRead(socket); });
        connect(socket, &QLocalSocket::disconnected, this, [this, socket] {
            m_clients.removeAll(socket);
            m_buffers.remove(socket);
            m_deferred.removeIf([socket](const Deferred &d) { return d.socket == socket; });
            socket->deleteLater();
        });
    }
}

void FakeServer::onReadyRead(QLocalSocket *socket)
{
    auto &buffer = m_buffers[socket];
    buffer += socket->readAll();
    int newline;
    while ((newline = buffer.indexOf('\n')) >= 0) {
        const QByteArray line = buffer.left(newline);
        buffer.remove(0, newline + 1);
        const auto request = QJsonDocument::fromJson(line).object();
        const QString method = request.value("method").toString();
        const QJsonObject params = request.value("params").toObject();
        const QJsonValue id = request.value("id");
        m_log.append({method, params});
        auto handler = m_handlers.value(method);
        if (!handler) handler = fakeTelemetry(method); // telemetry.*, faketelemetry.cpp
        if (!handler) {
            send(socket, {{"jsonrpc", "2.0"}, {"id", id}, {"error", QJsonObject{{"code", -32601}, {"message", "method not found"}}}});
            continue;
        }
        m_caller = socket;
        const FakeReply reply = handler(params);
        m_caller = nullptr;
        if (reply.deferred) {
            m_deferred.append({socket, id, method});
        } else if (reply.errorCode != 0) {
            send(socket, {{"jsonrpc", "2.0"}, {"id", id}, {"error", QJsonObject{{"code", reply.errorCode}, {"message", reply.errorMessage}, {"data", reply.errorData}}}});
        } else {
            send(socket, {{"jsonrpc", "2.0"}, {"id", id}, {"result", reply.result}});
        }
    }
}

bool FakeServer::release(const QString &method, const FakeReply &reply)
{
    for (int i = 0; i < m_deferred.size(); ++i) {
        if (m_deferred[i].method != method) continue;
        const auto d = m_deferred.takeAt(i);
        if (reply.errorCode != 0)
            send(d.socket, {{"jsonrpc", "2.0"}, {"id", d.id}, {"error", QJsonObject{{"code", reply.errorCode}, {"message", reply.errorMessage}, {"data", reply.errorData}}}});
        else
            send(d.socket, {{"jsonrpc", "2.0"}, {"id", d.id}, {"result", reply.result}});
        return true;
    }
    return false;
}

void FakeServer::pushEvent(const QJsonObject &event)
{
    for (auto *c : std::as_const(m_clients)) send(c, {{"jsonrpc", "2.0"}, {"method", "event"}, {"params", event}});
}

void FakeServer::notify(QLocalSocket *socket, const QString &method)
{
    if (socket) send(socket, {{"jsonrpc", "2.0"}, {"method", method}, {"params", QJsonObject()}});
}

void FakeServer::send(QLocalSocket *socket, const QJsonObject &object)
{
    socket->write(QJsonDocument(object).toJson(QJsonDocument::Compact) + '\n');
}

// Scriptable stand-in for Switchyard Core that speaks docs/api.md over a local socket (JSON lines).
// Used by the unit tests, the screenshot tool and `switchyard-fake-core`.
#pragma once

#include <QJsonObject>
#include <QJsonValue>
#include <QLocalServer>
#include <QLocalSocket>
#include <QObject>
#include <QPointer>
#include <functional>

struct FakeReply {
    QJsonValue result;
    int errorCode = 0; // non-zero: send an error
    QString errorMessage;
    QJsonValue errorData; // the `data` of an error, when it has one
    bool deferred = false; // hold the answer until release()
    static FakeReply ok(const QJsonValue &v = QJsonObject()) { FakeReply r; r.result = v; return r; }
    static FakeReply error(int code, const QString &message) { FakeReply r; r.errorCode = code; r.errorMessage = message; return r; }
    static FakeReply defer() { FakeReply r; r.deferred = true; return r; }
};

class FakeServer : public QObject {
    Q_OBJECT
public:
    using Handler = std::function<FakeReply(const QJsonObject &params)>;
    explicit FakeServer(const QString &socketPath, QObject *parent = nullptr);
    ~FakeServer() override;
    bool listen();
    void close();
    QString socketPath() const { return m_path; }
    void setHandler(const QString &method, Handler handler) { m_handlers.insert(method, std::move(handler)); }
    void removeHandler(const QString &method) { m_handlers.remove(method); }
    /// Answer the oldest deferred request for `method`.
    bool release(const QString &method, const FakeReply &reply);
    void pushEvent(const QJsonObject &event);
    /// While a handler runs: the connection the request came from (a run's connection is the one that claimed it).
    QLocalSocket *callerSocket() const { return m_caller; }
    /// A notification (no id) to one connection, as Core sends `stop` and `restart` to a run.
    void notify(QLocalSocket *socket, const QString &method);
    void dropClients();
    int clientCount() const { return m_clients.size(); }
    QList<QPair<QString, QJsonObject>> requests() const { return m_log; }
    int countOf(const QString &method) const;
    void clearLog() { m_log.clear(); }

private:
    struct Deferred { QLocalSocket *socket; QJsonValue id; QString method; };
    void onConnection();
    void onReadyRead(QLocalSocket *socket);
    void send(QLocalSocket *socket, const QJsonObject &object);
    QString m_path;
    QLocalSocket *m_caller = nullptr;
    QLocalServer m_server;
    QList<QLocalSocket *> m_clients;
    QHash<QLocalSocket *, QByteArray> m_buffers;
    QHash<QString, Handler> m_handlers;
    QList<Deferred> m_deferred;
    QList<QPair<QString, QJsonObject>> m_log;
};

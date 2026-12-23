// JSON-RPC 2.0 over the Core Unix socket (docs/api.md): one JSON object per line, answers matched by id,
// pushed `event` notifications after events.subscribe, automatic reconnect.
#pragma once

#include <QJsonValue>
#include <QLocalSocket>
#include <QObject>
#include <QStringList>
#include <QPointer>
#include <QTimer>
#include <functional>

#include "wire.h"

namespace sy {

struct RpcResult {
    bool ok = false;
    QJsonValue result;
    int errorCode = 0;
    QString errorMessage;
    QJsonValue errorData; // the `data` of an error, when it has one
    bool sent = false;    // the connection was lost after the request had gone out
};

class CoreClient : public QObject {
    Q_OBJECT
public:
    enum class State { Disconnected, Connecting, Connected };
    Q_ENUM(State)
    using Callback = std::function<void(const RpcResult &)>;

    explicit CoreClient(QObject *parent = nullptr);
    ~CoreClient() override;

    /// $SWITCHYARD_SOCKET, else $XDG_RUNTIME_DIR/switchyard.sock.
    static QString defaultSocketPath();

    void setSocketPath(const QString &path) { m_path = path; }
    QString socketPath() const { return m_path; }
    void setReconnectDelays(int initialMs, int maxMs) { m_initialDelay = initialMs; m_maxDelay = maxMs; }

    State state() const { return m_state; }
    QString coreVersion() const { return m_version; }
    /// What Core said it can do in its last ping ("direct_terminal", ...). Empty for an older Core; unknown names are ignored.
    bool hasCapability(const QString &name) const { return m_capabilities.contains(name); }
    /// Why the last connection attempt failed, for the disconnected screen. Empty while connected.
    QString lastError() const { return m_lastError; }

    void start();
    void stop();

    /// `callback` runs once, in the context's thread, and never after `context` is destroyed. When not
    /// connected it runs immediately with error_code::Disconnected.
    quint64 call(const QString &method, const QJsonObject &params, QObject *context, Callback callback);

signals:
    void stateChanged(sy::CoreClient::State state);
    /// Handshake finished (ping + events.subscribe). Emitted again after every reconnect: re-list everything.
    void ready();
    void eventReceived(const sy::Event &event);

private:
    void connectNow();
    void onConnected();
    void onReadyRead();
    void onDisconnected();
    void onSocketError();
    void handleLine(const QByteArray &line);
    void setState(State state);
    void failAllPending(const QString &why);
    void scheduleReconnect();
    quint64 send(const QString &method, const QJsonObject &params, QObject *context, Callback callback, bool handshake);

    struct Pending { QPointer<QObject> context; bool hasContext; Callback callback; };

    QString m_path;
    QLocalSocket m_socket;
    QTimer m_retryTimer;
    State m_state = State::Disconnected;
    bool m_running = false;
    QByteArray m_buffer;
    QHash<quint64, Pending> m_pending;
    quint64 m_nextId = 1;
    int m_initialDelay = 500, m_maxDelay = 5000, m_delay = 500;
    QString m_version, m_lastError;
    QStringList m_capabilities;
};

} // namespace sy

Q_DECLARE_METATYPE(sy::Event)

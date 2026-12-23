// One JSON-RPC call on a connection of its own (docs/api.md "Connectors": closing it is how a check is cancelled).
#pragma once
#include <QLocalSocket>
#include <QTimer>

#include "coreclient.h"

namespace sy {

class OneShotCall : public QObject {
    Q_OBJECT
public:
    /// Sends at once. `done` is emitted once, later; never after this object is destroyed, which closes the connection.
    OneShotCall(const QString &socketPath, const QString &method, const QJsonObject &params, int timeoutMs, QObject *parent = nullptr);
    ~OneShotCall() override;

signals:
    void done(const sy::RpcResult &result);

private:
    void finish(const RpcResult &result);
    void fail(const QString &why);
    void read();

    QLocalSocket m_socket;
    QTimer m_timer;
    QByteArray m_request, m_buffer;
    bool m_done = false;
};

} // namespace sy

#include "oneshotcall.h"

#include <QJsonDocument>

namespace sy {

OneShotCall::OneShotCall(const QString &socketPath, const QString &method, const QJsonObject &params, int timeoutMs, QObject *parent)
    : QObject(parent)
{
    m_request = QJsonDocument(QJsonObject{{"jsonrpc", "2.0"}, {"id", 1}, {"method", method}, {"params", params}}).toJson(QJsonDocument::Compact) + '\n';
    connect(&m_socket, &QLocalSocket::connected, this, [this] {
        m_socket.write(m_request);
        m_request.fill('\0'); // it can hold a token
        m_request.clear();
    });
    connect(&m_socket, &QLocalSocket::readyRead, this, &OneShotCall::read);
    connect(&m_socket, &QLocalSocket::disconnected, this, [this] { read(); fail(QStringLiteral("Connection to Switchyard Core was lost")); });
    connect(&m_socket, &QLocalSocket::errorOccurred, this, [this] { fail(QStringLiteral("Could not reach Switchyard Core: ") + m_socket.errorString()); });
    m_timer.setSingleShot(true);
    connect(&m_timer, &QTimer::timeout, this, [this] { fail(QStringLiteral("Switchyard Core did not answer in time")); });
    m_timer.start(timeoutMs);
    // On the next turn of the loop, so that a failure to connect reaches a `done` that is connected by then.
    QTimer::singleShot(0, this, [this, socketPath] { m_socket.connectToServer(socketPath); });
}

OneShotCall::~OneShotCall()
{
    m_socket.disconnect(this);
    m_socket.abort();
    m_request.fill('\0');
}

void OneShotCall::read()
{
    if (m_done) return;
    m_buffer += m_socket.readAll();
    QJsonObject message;
    // Only the answer to this call counts; anything else on the line is passed over.
    for (qsizetype newline; (newline = m_buffer.indexOf('\n')) >= 0 && message.value("id").toInt() != 1;) {
        message = QJsonDocument::fromJson(m_buffer.left(newline)).object();
        m_buffer.remove(0, newline + 1);
    }
    if (message.value("id").toInt() != 1) return;
    RpcResult result;
    if (message.contains("error")) {
        const auto error = message.value("error").toObject();
        result.errorCode = error.value("code").toInt(error_code::Internal);
        result.errorMessage = error.value("message").toString();
        result.errorData = error.value("data");
    } else {
        result.ok = message.contains("result");
        result.result = message.value("result");
        if (!result.ok) result.errorMessage = QStringLiteral("Core sent an answer that cannot be read");
    }
    finish(result);
}

void OneShotCall::fail(const QString &why)
{
    RpcResult result;
    result.errorCode = error_code::Disconnected;
    result.errorMessage = why;
    finish(result);
}

void OneShotCall::finish(const RpcResult &result)
{
    if (m_done) return;
    m_done = true;
    m_timer.stop();
    m_socket.disconnect(this);
    m_socket.abort();
    emit done(result); // the receiver may delete this later, not now
}

} // namespace sy

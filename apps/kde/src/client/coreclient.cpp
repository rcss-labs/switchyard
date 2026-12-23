#include "coreclient.h"

#include <QDir>
#include <QJsonDocument>

namespace sy {

namespace {
constexpr qsizetype kMaxLine = 64 * 1024 * 1024; // diffs can be large; anything past this is a broken peer
}

CoreClient::CoreClient(QObject *parent) : QObject(parent)
{
    qRegisterMetaType<sy::Event>();
    qRegisterMetaType<sy::CoreClient::State>();
    m_path = defaultSocketPath();
    m_retryTimer.setSingleShot(true);
    connect(&m_retryTimer, &QTimer::timeout, this, &CoreClient::connectNow);
    connect(&m_socket, &QLocalSocket::connected, this, &CoreClient::onConnected);
    connect(&m_socket, &QLocalSocket::readyRead, this, &CoreClient::onReadyRead);
    connect(&m_socket, &QLocalSocket::disconnected, this, &CoreClient::onDisconnected);
    connect(&m_socket, &QLocalSocket::errorOccurred, this, &CoreClient::onSocketError);
}

CoreClient::~CoreClient()
{
    // Members are destroyed after this body; make sure the socket's abort() cannot call back into us.
    m_running = false;
    m_socket.disconnect(this);
    m_pending.clear();
}

QString CoreClient::defaultSocketPath()
{
    const QByteArray custom = qgetenv("SWITCHYARD_SOCKET");
    if (!custom.isEmpty()) return QString::fromLocal8Bit(custom);
    const QByteArray runtime = qgetenv("XDG_RUNTIME_DIR");
    if (!runtime.isEmpty()) return QDir(QString::fromLocal8Bit(runtime)).filePath("switchyard.sock");
    return QDir::temp().filePath(QStringLiteral("switchyard.sock")); // no runtime dir: will simply fail to connect
}

void CoreClient::start()
{
    m_running = true;
    m_delay = m_initialDelay;
    connectNow();
}

void CoreClient::stop()
{
    m_running = false;
    m_retryTimer.stop();
    if (m_socket.state() != QLocalSocket::UnconnectedState) m_socket.abort();
    failAllPending(QStringLiteral("client stopped"));
    setState(State::Disconnected);
}

void CoreClient::connectNow()
{
    if (!m_running || m_socket.state() != QLocalSocket::UnconnectedState) return;
    setState(State::Connecting);
    m_socket.connectToServer(m_path);
}

void CoreClient::onConnected()
{
    m_buffer.clear();
    // The connection counts as usable only after ping and events.subscribe both succeed.
    send(method::SystemPing, {}, this, [this](const RpcResult &ping) {
        if (!ping.ok) { m_lastError = ping.errorMessage; m_socket.abort(); return; }
        m_version = ping.result.toObject().value("version").toString();
        m_capabilities.clear(); // what the last connection said; an older Core says nothing
        for (const auto &c : ping.result.toObject().value("capabilities").toArray()) m_capabilities << c.toString();
        send(method::EventsSubscribe, {}, this, [this](const RpcResult &sub) {
            if (!sub.ok) { m_lastError = sub.errorMessage; m_socket.abort(); return; }
            m_lastError.clear();
            m_delay = m_initialDelay;
            setState(State::Connected);
            emit ready();
        }, true);
    }, true);
}

void CoreClient::onReadyRead()
{
    m_buffer += m_socket.readAll();
    int newline;
    while ((newline = m_buffer.indexOf('\n')) >= 0) {
        const QByteArray line = m_buffer.left(newline);
        m_buffer.remove(0, newline + 1);
        if (!line.trimmed().isEmpty()) handleLine(line);
    }
    if (m_buffer.size() > kMaxLine) {
        m_lastError = QStringLiteral("Core sent an oversized message");
        m_socket.abort();
    }
}

void CoreClient::handleLine(const QByteArray &line)
{
    QJsonParseError parseError;
    const auto doc = QJsonDocument::fromJson(line, &parseError);
    if (parseError.error != QJsonParseError::NoError || !doc.isObject()) return;
    const QJsonObject message = doc.object();

    if (message.value("method").toString() == QLatin1String("event")) {
        if (const auto event = Event::fromJson(message.value("params").toObject())) emit eventReceived(*event);
        return;
    }
    const QJsonValue idValue = message.value("id");
    if (!idValue.isDouble()) return; // null id: the daemon could not parse a request of ours
    const quint64 id = quint64(idValue.toDouble());
    const auto it = m_pending.find(id);
    if (it == m_pending.end()) return;
    const Pending pending = it.value();
    m_pending.erase(it);

    RpcResult result;
    if (message.contains("error")) {
        const auto error = message.value("error").toObject();
        result.errorCode = error.value("code").toInt(error_code::Internal);
        result.errorMessage = error.value("message").toString();
        result.errorData = error.value("data");
    } else {
        result.ok = true;
        result.result = message.value("result");
    }
    if (!pending.hasContext || pending.context) pending.callback(result);
}

void CoreClient::onDisconnected()
{
    failAllPending(QStringLiteral("Connection to Switchyard Core was lost"));
    setState(State::Disconnected);
    scheduleReconnect();
}

void CoreClient::onSocketError()
{
    m_lastError = m_socket.errorString();
    // A refused or missing socket never reaches `disconnected`. The error can fire before the socket
    // reports Unconnected, so decide on the next loop turn.
    QTimer::singleShot(0, this, [this] {
        if (!m_running || m_socket.state() != QLocalSocket::UnconnectedState) return;
        setState(State::Disconnected);
        scheduleReconnect();
    });
}

void CoreClient::scheduleReconnect()
{
    if (!m_running || m_retryTimer.isActive()) return;
    m_retryTimer.start(m_delay);
    m_delay = qMin(m_delay * 2, m_maxDelay);
}

void CoreClient::setState(State state)
{
    if (m_state == state) return;
    m_state = state;
    emit stateChanged(state);
}

void CoreClient::failAllPending(const QString &why)
{
    auto pending = std::exchange(m_pending, {});
    RpcResult failure;
    failure.errorCode = error_code::Disconnected;
    failure.errorMessage = why;
    failure.sent = true;
    for (const auto &p : std::as_const(pending))
        if (!p.hasContext || p.context) p.callback(failure);
}

quint64 CoreClient::call(const QString &method, const QJsonObject &params, QObject *context, Callback callback)
{
    if (m_state != State::Connected) {
        RpcResult failure;
        failure.errorCode = error_code::Disconnected;
        failure.errorMessage = m_lastError.isEmpty() ? QStringLiteral("Not connected to Switchyard Core") : m_lastError;
        callback(failure);
        return 0;
    }
    return send(method, params, context, std::move(callback), false);
}

quint64 CoreClient::send(const QString &method, const QJsonObject &params, QObject *context, Callback callback, bool)
{
    const quint64 id = m_nextId++;
    m_pending.insert(id, {QPointer<QObject>(context), context != nullptr, std::move(callback)});
    QJsonObject request{{"jsonrpc", "2.0"}, {"id", double(id)}, {"method", method}};
    if (!params.isEmpty()) request.insert("params", params);
    m_socket.write(QJsonDocument(request).toJson(QJsonDocument::Compact) + '\n');
    return id;
}

} // namespace sy

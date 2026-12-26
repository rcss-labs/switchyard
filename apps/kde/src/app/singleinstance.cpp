#include "singleinstance.h"

#include <QCryptographicHash>
#include <QDBusConnectionInterface>
#include <QDBusMessage>
#include <QDeadlineTimer>
#include <QDir>
#include <QEventLoop>
#include <QFileInfo>
#include <QTimer>
#include <algorithm>

SingleInstance::SingleInstance(const QDBusConnection &bus, const QString &socketPath, QObject *parent)
    : QObject(parent), m_bus(bus), m_name(serviceName(socketPath)) {}

SingleInstance::~SingleInstance() { release(); }

QString SingleInstance::serviceName(const QString &socketPath)
{
    // Another socket is another Core: its app may run beside this one.
    const QString path = QDir::cleanPath(QFileInfo(socketPath).absoluteFilePath());
    const auto digest = QCryptographicHash::hash(path.toUtf8(), QCryptographicHash::Sha256).toHex().left(16);
    return QStringLiteral("com.rcsslabs.switchyard.instance_") + QString::fromLatin1(digest);
}

bool SingleInstance::start(const QString &token, const QString &place, const QString &text)
{
    if (!m_bus.isConnected()) return true; // no session bus, so nothing to share with: run
    QDeadlineTimer deadline(m_waitMs);
    do {
        if (take()) return true;
        const auto ask = [&](const QString &method, const QVariantList &arguments) {
            auto call = QDBusMessage::createMethodCall(m_name, objectPath(), interfaceName(), method);
            call.setArguments(arguments);
            return m_bus.call(call, QDBus::BlockWithGui, std::max(1, int(deadline.remainingTime())));
        };
        auto reply = place.isEmpty() ? ask(QStringLiteral("Show"), {token}) : ask(QStringLiteral("Open"), {place, text, token});
        // A running app of an older version does not know Open: its window is shown all the same.
        if (!place.isEmpty() && reply.errorName() == QLatin1String("org.freedesktop.DBus.Error.UnknownMethod"))
            reply = ask(QStringLiteral("Show"), {token});
        if (reply.type() == QDBusMessage::ReplyMessage) return false;
        // The holder is on its way out, or hung: wait a little for the name.
        QEventLoop pause;
        QTimer::singleShot(100, &pause, &QEventLoop::quit);
        pause.exec();
    } while (!deadline.hasExpired());
    return true; // one that never answers must not keep the app from opening
}

bool SingleInstance::take()
{
    if (!m_bus.isConnected() || !m_bus.interface()) return false;
    // The object first: whoever sees the name can already call it.
    m_bus.registerObject(objectPath(), this, QDBusConnection::ExportScriptableSlots);
    const auto reply = m_bus.interface()->registerService(m_name, QDBusConnectionInterface::DontQueueService,
                                                          QDBusConnectionInterface::DontAllowReplacement);
    m_held = reply.isValid() && reply.value() == QDBusConnectionInterface::ServiceRegistered;
    if (!m_held) m_bus.unregisterObject(objectPath());
    return m_held;
}

void SingleInstance::release()
{
    if (!m_held) return;
    m_held = false;
    m_bus.unregisterObject(objectPath());
    m_bus.interface()->unregisterService(m_name);
}

void SingleInstance::reclaim()
{
    if (!m_held) take();
}

namespace {
/// It goes into the environment for the window system, so only what a token looks like gets through.
QString plainToken(const QString &token)
{
    const bool plain = token.size() <= 512 && std::all_of(token.begin(), token.end(), [](QChar c) { return c > QLatin1Char(' ') && c <= QLatin1Char('~'); });
    return plain ? token : QString();
}
} // namespace

void SingleInstance::Show(const QString &token) { Q_EMIT showRequested(plainToken(token)); }

void SingleInstance::Open(const QString &place, const QString &text, const QString &token)
{
    Q_EMIT openRequested(parsePlace(place), cleanText(text), plainToken(token));
}

#pragma once

#include <QDBusConnection>
#include <QProcess>

/// A session bus of the test's own, so that nothing on the desktop (or in another test) is heard or disturbed.
class PrivateBus {
public:
    PrivateBus()
    {
        m_daemon.start(QStringLiteral("dbus-daemon"), {QStringLiteral("--session"), QStringLiteral("--nofork"), QStringLiteral("--print-address=1")});
        if (m_daemon.waitForReadyRead(10000)) m_address = QString::fromLatin1(m_daemon.readLine()).trimmed();
    }
    ~PrivateBus()
    {
        for (const QString &name : std::as_const(m_names)) QDBusConnection::disconnectFromBus(name);
        m_daemon.kill();
        m_daemon.waitForFinished();
    }
    bool running() const { return !m_address.isEmpty(); }
    /// A connection of its own, as another process would have.
    QDBusConnection connection()
    {
        static int next = 0;
        m_names << QStringLiteral("private-%1").arg(++next);
        return QDBusConnection::connectToBus(m_address, m_names.constLast());
    }

private:
    QProcess m_daemon;
    QString m_address;
    QStringList m_names;
};

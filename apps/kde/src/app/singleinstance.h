#pragma once

#include <QDBusConnection>
#include <QObject>

/// One running app for each Core socket. A later start asks the running one to show its window and ends.
class SingleInstance : public QObject {
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "com.rcsslabs.switchyard.Instance")
public:
    SingleInstance(const QDBusConnection &bus, const QString &socketPath, QObject *parent = nullptr);
    ~SingleInstance() override;
    static QString serviceName(const QString &socketPath);
    static QString objectPath() { return QStringLiteral("/com/rcsslabs/switchyard"); }
    static QString interfaceName() { return QStringLiteral("com.rcsslabs.switchyard.Instance"); }
    /// True when this process is the one to run; false when another was asked to show itself (`token` is the
    /// activation token this start was given, which lets the other window come to the front on Wayland).
    bool start(const QString &token);
    /// Gives the name up, so that the next start runs: before a restart and on the way out.
    void release();
    /// Takes it back without asking anybody: the restart could not be started.
    void reclaim();
    /// How long a holder of the name that does not answer is waited for.
    void setWaitMs(int ms) { m_waitMs = ms; }

public Q_SLOTS:
    /// The only thing another process can ask.
    Q_SCRIPTABLE void Show(const QString &token);

Q_SIGNALS:
    void showRequested(const QString &token);

private:
    bool take();

    QDBusConnection m_bus;
    QString m_name;
    bool m_held = false;
    int m_waitMs = 5000;
};

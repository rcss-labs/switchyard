#pragma once

#include <QDBusConnection>
#include <QObject>

#include "place.h"

/// One running app for each Core socket. A later start asks the running one to show its window, or to open a place, and ends.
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
    /// activation token this start was given, which lets the other window come to the front on Wayland) or, when
    /// there is a `place`, to open it (`text` is for the New agent form).
    bool start(const QString &token, const QString &place = {}, const QString &text = {});
    /// Gives the name up, so that the next start runs: before a restart and on the way out.
    void release();
    /// Takes it back without asking anybody: the restart could not be started.
    void reclaim();
    /// How long a holder of the name that does not answer is waited for.
    void setWaitMs(int ms) { m_waitMs = ms; }

public Q_SLOTS:
    /// Show and Open are all another process can ask. Neither acts: they bring a screen up.
    Q_SCRIPTABLE void Show(const QString &token);
    Q_SCRIPTABLE void Open(const QString &place, const QString &text, const QString &token);

Q_SIGNALS:
    void showRequested(const QString &token);
    /// `text` is cleaned and `token` checked already.
    void openRequested(const Place &place, const QString &text, const QString &token);

private:
    bool take();

    QDBusConnection m_bus;
    QString m_name;
    bool m_held = false;
    int m_waitMs = 5000;
};

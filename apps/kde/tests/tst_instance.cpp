#include <QElapsedTimer>
#include <QSignalSpy>
#include <QTest>
#include <QTimer>
#include <QDBusConnectionInterface>
#include <QDBusMessage>

#include "app/singleinstance.h"
#include "privatebus.h"

/// One Switchyard per Core socket, over a private session bus.
class TstInstance : public QObject {
    Q_OBJECT
    static QDBusMessage send(const QDBusConnection &from, const QString &to, const QString &member, const QVariantList &arguments)
    {
        auto call = QDBusMessage::createMethodCall(to, SingleInstance::objectPath(), SingleInstance::interfaceName(), member);
        call.setArguments(arguments);
        return from.call(call, QDBus::BlockWithGui, 3000);
    }

private Q_SLOTS:
    void aSecondStartAsksTheRunningOneToShowItselfAndDoesNotRun()
    {
        PrivateBus bus;
        QVERIFY(bus.running());
        SingleInstance first(bus.connection(), "/run/user/1000/switchyard.sock");
        QSignalSpy asked(&first, &SingleInstance::showRequested);
        QVERIFY(first.start({}));
        SingleInstance second(bus.connection(), "/run/user/1000/switchyard.sock");
        QVERIFY2(!second.start("kwin-42"), "a second copy would run");
        QCOMPARE(asked.size(), 1);
        QCOMPARE(asked.at(0).at(0).toString(), QString("kwin-42"));
        // The same socket written another way is the same Core.
        SingleInstance third(bus.connection(), "/run/user/1000/./switchyard.sock");
        QVERIFY(!third.start({}));
    }

    void anotherSocketIsAnotherInstance()
    {
        PrivateBus bus;
        QVERIFY(bus.running());
        SingleInstance first(bus.connection(), "/tmp/a.sock");
        SingleInstance other(bus.connection(), "/tmp/b.sock");
        QSignalSpy asked(&first, &SingleInstance::showRequested);
        QVERIFY(first.start({}));
        QVERIFY(other.start({}));
        QCOMPARE(asked.size(), 0);
    }

    void withoutASessionBusItStartsNormally()
    {
        const auto none = QDBusConnection::connectToBus(QStringLiteral("unix:path=/nonexistent/bus"), "no-bus");
        QVERIFY(!none.isConnected());
        SingleInstance alone(none, "/tmp/a.sock");
        QVERIFY(alone.start({}));
        alone.release();
        alone.reclaim();
        QDBusConnection::disconnectFromBus("no-bus");
    }

    // A restart after an update: the new run starts before the old one has gone.
    void aReleasedNameGoesToTheNextStartAndCanBeTakenBack()
    {
        PrivateBus bus;
        SingleInstance old(bus.connection(), "/tmp/a.sock");
        QVERIFY(old.start({}));
        old.release();
        {
            SingleInstance next(bus.connection(), "/tmp/a.sock");
            QVERIFY(next.start({}));
        }
        old.reclaim(); // as when the new one could not start
        SingleInstance after(bus.connection(), "/tmp/a.sock");
        QVERIFY(!after.start({}));
    }

    void aHolderThatDoesNotAnswerIsWaitedForAndThenNotAllowedToBlockTheStart()
    {
        PrivateBus bus;
        auto holder = bus.connection();
        const QString name = SingleInstance::serviceName("/tmp/a.sock");
        QVERIFY(holder.registerService(name)); // the name, and nothing behind it: an app on its way out
        SingleInstance next(bus.connection(), "/tmp/a.sock");
        QTimer::singleShot(300, this, [&] { holder.unregisterService(name); });
        QElapsedTimer waited;
        waited.start();
        QVERIFY(next.start({}));
        QVERIFY(waited.elapsed() >= 300);
        SingleInstance third(bus.connection(), "/tmp/a.sock");
        QVERIFY2(!third.start({}), "the name was not taken after its holder let go");

        next.release();
        QVERIFY(holder.registerService(name)); // and one that never lets go
        SingleInstance stuck(bus.connection(), "/tmp/a.sock");
        stuck.setWaitMs(500);
        QVERIFY(stuck.start({}));
    }

    void nothingButShowingTheWindowCanBeAskedAndABadTokenIsDropped()
    {
        PrivateBus bus;
        const QString name = SingleInstance::serviceName("/tmp/a.sock");
        SingleInstance running(bus.connection(), "/tmp/a.sock");
        QSignalSpy asked(&running, &SingleInstance::showRequested);
        QVERIFY(running.start({}));
        const auto from = bus.connection();
        for (const QString &bad : {QString("a\nb"), QString("a b"), QString(5000, 'x'), QString::fromUtf8("\xC3\xA9")}) {
            QCOMPARE(send(from, name, "Show", {bad}).type(), QDBusMessage::ReplyMessage);
            QCOMPARE(asked.takeLast().at(0).toString(), QString());
        }
        QCOMPARE(send(from, name, "Show", {42}).type(), QDBusMessage::ErrorMessage);
        for (const char *member : {"release", "reclaim", "deleteLater", "setWaitMs"})
            QCOMPARE(send(from, name, member, {}).type(), QDBusMessage::ErrorMessage);
        QCOMPARE(asked.size(), 0);
    }
};

QTEST_GUILESS_MAIN(TstInstance)
#include "tst_instance.moc"

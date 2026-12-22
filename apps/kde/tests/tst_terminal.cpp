// Spike result as a test: the Konsole KPart really embeds in a QWidget app, runs a program, and keeps it
// running while another agent's terminal is shown.
#include <QApplication>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QtTest>

#include "app/terminalhost.h"

class TstTerminal : public QObject {
    Q_OBJECT
private slots:
    void konsolePartIsInstalled() { QCOMPARE(TerminalHost::unavailableReason(), QString()); }

    void startsTheGivenProgramInsideAKonsolePart()
    {
        TerminalHost host;
        host.resize(800, 500);
        host.show();
        QCOMPARE(host.ensureTerminal("a", {"sleep", "30"}), QString());
        QVERIFY(QTest::qWaitFor([&] { return host.processId("a") > 0; }, 5000));
        QVERIFY(host.isProcessAlive("a"));
        QVERIFY(host.hasTerminal("a"));
    }

    void switchingAgentsKeepsBothProgramsRunning()
    {
        TerminalHost host;
        host.resize(800, 500);
        host.show();
        QCOMPARE(host.ensureTerminal("a", {"sleep", "30"}), QString());
        QCOMPARE(host.ensureTerminal("b", {"sleep", "31"}), QString());
        QVERIFY(QTest::qWaitFor([&] { return host.processId("a") > 0 && host.processId("b") > 0; }, 5000));
        const int pidA = host.processId("a"), pidB = host.processId("b");
        QVERIFY(pidA != pidB);
        for (int i = 0; i < 4; ++i) {
            host.showTerminal(i % 2 ? "a" : "b");
            QTest::qWait(50);
        }
        QCOMPARE(host.processId("a"), pidA); // same process: not restarted
        QCOMPARE(host.processId("b"), pidB);
        QVERIFY(host.isProcessAlive("a"));
        QVERIFY(host.isProcessAlive("b"));
    }

    void ensureTerminalTwiceDoesNotStartASecondProgram()
    {
        TerminalHost host;
        QCOMPARE(host.ensureTerminal("a", {"sleep", "30"}), QString());
        QVERIFY(QTest::qWaitFor([&] { return host.processId("a") > 0; }, 5000));
        const int pid = host.processId("a");
        QCOMPARE(host.ensureTerminal("a", {"sleep", "99"}), QString());
        QCOMPARE(host.processId("a"), pid);
        QCOMPARE(host.agents().size(), 1);
    }

    void reportsWhenTheProgramExits()
    {
        TerminalHost host;
        host.show();
        QSignalSpy exited(&host, &TerminalHost::terminalExited);
        QCOMPARE(host.ensureTerminal("a", {"sh", "-c", "exit 0"}), QString());
        QVERIFY(QTest::qWaitFor([&] { return exited.count() == 1; }, 8000));
        QCOMPARE(exited.at(0).at(0).toString(), QString("a"));
    }

    // An agent keeps working while its terminal is not on screen: a terminal made for it while nobody looks, or after
    // the window was closed to the tray. A program that prints more than a pty holds only gets to its end if
    // something reads what it prints, so the marker file proves the output is read with no view on screen.
    static QStringList chattyProgram(const QString &marker)
    {
        return {"sh", "-c", "i=0; while [ $i -lt 30000 ]; do echo \"line $i of the output of a busy agent\"; i=$((i+1)); done; echo finished > '" + marker + "'; exec sleep 30"};
    }

    void aTerminalThatWasNeverShownRunsItsProgramAndItsOutputIsRead()
    {
        QTemporaryDir dir;
        const QString marker = dir.filePath("finished");
        TerminalHost host; // never shown, never given a size
        QCOMPARE(host.ensureTerminal("a", chattyProgram(marker)), QString());
        QVERIFY2(QTest::qWaitFor([&] { return QFile::exists(marker); }, 20000), "the program stopped: its output was not read");
        QVERIFY(host.isProcessAlive("a"));
    }

    void aTerminalOfAWindowHiddenToTheTrayKeepsRunning()
    {
        QTemporaryDir dir;
        const QString marker = dir.filePath("finished");
        TerminalHost host;
        host.resize(800, 500);
        host.show();
        QCOMPARE(host.ensureTerminal("a", {"sleep", "30"}), QString());
        host.hide(); // the main window is hidden
        QCOMPARE(host.ensureTerminal("b", chattyProgram(marker)), QString()); // made later, while hidden
        QVERIFY2(QTest::qWaitFor([&] { return QFile::exists(marker); }, 20000), "the program stopped: its output was not read");
        QVERIFY(host.isProcessAlive("a") && host.isProcessAlive("b"));
    }

    void emptyAttachCommandIsAnError()
    {
        TerminalHost host;
        QVERIFY(!host.ensureTerminal("a", {}).isEmpty());
        QVERIFY(!host.hasTerminal("a"));
    }

    void droppingATerminalEndsItsProgramAndKeepsTheOthers()
    {
        TerminalHost host;
        host.show();
        QCOMPARE(host.ensureTerminal("a", {"sleep", "30"}), QString());
        QCOMPARE(host.ensureTerminal("b", {"sleep", "30"}), QString());
        QVERIFY(QTest::qWaitFor([&] { return host.processId("a") > 0 && host.processId("b") > 0; }, 5000));
        host.dropTerminal("a");
        QVERIFY(!host.hasTerminal("a"));
        QVERIFY(host.isProcessAlive("b"));
    }
};

QTEST_MAIN(TstTerminal)
#include "tst_terminal.moc"

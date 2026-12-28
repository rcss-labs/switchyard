// Spike result as a test: the Konsole KPart really embeds in a QWidget app, runs a program, and keeps it
// running while another agent's terminal is shown.
#include <QApplication>
#include <QClipboard>
#include <QMimeData>
#include <QDir>
#include <QElapsedTimer>
#include <QFile>
#include <QImage>
#include <QLabel>
#include <QRegularExpression>
#include <QScrollBar>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QtTest>

#include "app/terminalhost.h"
#include "app/themeapplier.h"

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

    // A terminal of no agent: the owner's shell in a folder, with nothing of an agent in its environment.
    // Returns the shell's working folder and its environment, as the shell started by `argv` sees them.
    static QPair<QString, QMap<QString, QString>> shellSees(const QStringList &argv, const QString &dir)
    {
        TerminalHost host;
        host.resize(800, 500);
        host.show();
        QPair<QString, QMap<QString, QString>> seen;
        if (!host.ensureTerminal("t", argv).isEmpty() || !QTest::qWaitFor([&] { return host.processId("t") > 0; }, 5000)) return seen;
        const QString out = dir + "/out";
        QTest::qWait(500); // the shell reads its input once it has started
        host.sendInput("t", "{ pwd; env; } > '" + out + ".tmp'; mv '" + out + ".tmp' '" + out + "'\r");
        if (!QTest::qWaitFor([&] { return QFile::exists(out); }, 10000)) return seen;
        QFile file(out);
        if (!file.open(QIODevice::ReadOnly)) return seen;
        const QStringList lines = QString::fromUtf8(file.readAll()).split('\n', Qt::SkipEmptyParts);
        seen.first = lines.value(0);
        for (const QString &line : lines.mid(1))
            if (const int eq = line.indexOf('='); eq > 0) seen.second.insert(line.left(eq), line.mid(eq + 1));
        return seen;
    }

    void aPlainShellRunsInItsFolderWithoutTheVariablesOfAnAgent()
    {
        QTemporaryDir dir;
        qunsetenv("SWITCHYARD_SESSION_ID");
        qputenv("SWITCHYARD_SOCKET", "/the/socket");
        qputenv("SWITCHYARD_CLIENT_ID", "client");
        qputenv("SWITCHYARD_ANYTHING", "leaked");
        const auto seen = shellSees(TerminalHost::shellArgv(dir.path()), dir.path());
        qunsetenv("SWITCHYARD_SOCKET");
        qunsetenv("SWITCHYARD_CLIENT_ID");
        qunsetenv("SWITCHYARD_ANYTHING");
        QCOMPARE(QDir(seen.first).canonicalPath(), QDir(dir.path()).canonicalPath());
        QVERIFY(!seen.second.isEmpty());
        QCOMPARE(seen.second.value("SWITCHYARD_SOCKET"), QString("/the/socket")); // the owner's own yard may need it
        QVERIFY(!seen.second.contains("SWITCHYARD_CLIENT_ID"));
        QVERIFY(!seen.second.contains("SWITCHYARD_ANYTHING"));
        QVERIFY(!seen.second.contains("SWITCHYARD_SESSION_ID"));
    }

    // The app was opened from an agent's terminal: the credentials of that agent have names of their own.
    void aShellOfAnAppOpenedFromAnAgentGetsOnlyWhatAShellAndADesktopNeed()
    {
        QTemporaryDir dir;
        qputenv("SWITCHYARD_SESSION_ID", "s1");
        qputenv("SWITCHYARD_SOCKET", "/the/socket");
        qputenv("AWS_CONFIG_FILE", "/private/aws-config");
        qputenv("GITHUB_TOKEN", "secret-token");
        qputenv("XDG_RUNTIME_DIR", "/run/user/1000");
        const auto seen = shellSees(TerminalHost::shellArgv(dir.path()), dir.path());
        for (const char *name : {"SWITCHYARD_SESSION_ID", "SWITCHYARD_SOCKET", "AWS_CONFIG_FILE", "GITHUB_TOKEN", "XDG_RUNTIME_DIR"}) qunsetenv(name);
        QVERIFY(!seen.second.isEmpty());
        QVERIFY(!seen.second.contains("SWITCHYARD_SESSION_ID"));
        QVERIFY(!seen.second.contains("AWS_CONFIG_FILE"));
        QVERIFY(!seen.second.contains("GITHUB_TOKEN"));
        QCOMPARE(seen.second.value("SWITCHYARD_SOCKET"), QString("/the/socket"));
        QCOMPARE(seen.second.value("XDG_RUNTIME_DIR"), QString("/run/user/1000"));
        QVERIFY(seen.second.contains("HOME") && seen.second.contains("PATH"));
    }

    void theAppCanTellWhetherAProgramRunsInAShell()
    {
        TerminalHost host;
        host.resize(800, 500);
        host.show();
        QCOMPARE(host.ensureTerminal("t", TerminalHost::shellArgv(QDir::tempPath())), QString());
        QVERIFY(QTest::qWaitFor([&] { return host.programRuns("t") == std::optional<bool>(false); }, 8000));
        QVERIFY(host.sendInput("t", "sleep 300\r"));
        QVERIFY(QTest::qWaitFor([&] { return host.programRuns("t") == std::optional<bool>(true); }, 8000));
        QVERIFY(!host.programRuns("nobody").has_value()); // no terminal: it cannot tell
    }

    // Konsole expands $NAME in the arguments of a program: the folder reaches the shell as it is.
    void aFolderWithADollarSignOrASpaceIsOpenedAsItIs()
    {
        QTemporaryDir dir;
        const QString odd = dir.filePath("$HOME and `x` $(y) 'q' \"z\" ");
        QVERIFY(QDir().mkpath(odd));
        const auto seen = shellSees(TerminalHost::shellArgv(odd), dir.path()); // the answer is written beside it
        QCOMPARE(QDir(seen.first).canonicalPath(), QDir(odd).canonicalPath());
    }

    // Konsole puts these in the environment of the program itself, after what the app takes out.
    void theVariablesOfTheTerminalItselfAreNeverTakenOut()
    {
        for (const char *name : {"SWITCHYARD_SESSION_ID", "TERM", "COLORTERM", "COLORFGBG", "KONSOLE_VERSION", "AWS_CONFIG_FILE"}) qputenv(name, "x");
        const QStringList argv = TerminalHost::shellArgv(QDir::tempPath());
        for (const char *name : {"SWITCHYARD_SESSION_ID", "TERM", "COLORTERM", "COLORFGBG", "KONSOLE_VERSION", "AWS_CONFIG_FILE"}) qunsetenv(name);
        QVERIFY(argv.contains("AWS_CONFIG_FILE"));
        for (const char *name : {"TERM", "COLORTERM", "COLORFGBG", "KONSOLE_VERSION"}) QVERIFY2(!argv.contains(name), name);
    }

    // A job in the background, or one stopped with Ctrl+Z, is not in front: Konsole says -1, and it still dies with the shell.
    void aJobInTheBackgroundCountsAsAProgramInAShell()
    {
        TerminalHost host;
        host.resize(800, 500);
        host.show();
        QCOMPARE(host.ensureTerminal("t", TerminalHost::shellArgv(QDir::tempPath())), QString());
        QVERIFY(QTest::qWaitFor([&] { return host.programRuns("t") == std::optional<bool>(false); }, 8000));
        QVERIFY(host.sendInput("t", "sleep 300 &\r"));
        QVERIFY(QTest::qWaitFor([&] { return host.programRuns("t") == std::optional<bool>(true); }, 8000));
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

    // A picture of the screen costs a full drawing of it: none while nothing is drawn, a new one after output.
    void theLastScreenIsPicturedOnlyAfterSomethingWasDrawn()
    {
        TerminalHost host;
        host.resize(640, 400);
        host.show();
        QCOMPARE(host.ensureTerminal("a", {"cat"}), QString());
        QTRY_VERIFY(host.picturesTaken() > 0);
        QTest::qWait(1500);
        int taken = host.picturesTaken();
        QTest::qWait(1500);
        QCOMPARE(host.picturesTaken(), taken);
        QVERIFY(host.sendInput("a", "more words\r"));
        QTRY_VERIFY(host.picturesTaken() > taken);
        // Minimised: nobody sees it.
        host.showMinimized();
        QTest::qWait(1000);
        taken = host.picturesTaken();
        QVERIFY(host.sendInput("a", "unseen words\r"));
        QTest::qWait(1000);
        QCOMPARE(host.picturesTaken(), taken);
    }

    // Asking about a terminal whose program has just ended must not reach into Konsole, whose session is gone by then.
    void askingAboutAProgramThatJustEndedIsSafe()
    {
        TerminalHost host;
        host.show();
        for (int round = 0; round < 5; ++round) {
            const QString id = QString("quick%1").arg(round);
            QCOMPARE(host.ensureTerminal(id, {"sh", "-c", "sleep 0.2"}), QString());
            for (int i = 0; i < 150; ++i) { host.isProcessAlive(id); QTest::qWait(5); }
            QVERIFY(host.processId(id) > 0);
        }
    }

    // The last screen of a program that ended stays in view: the owner reads what the agent said before it stopped.
    void theLastScreenOfAProgramThatEndedStaysInView()
    {
        TerminalHost host;
        host.resize(700, 400);
        host.show();
        QSignalSpy exited(&host, &TerminalHost::terminalExited);
        QCOMPARE(host.ensureTerminal("a", {"sh", "-c", "echo the-last-words; sleep 2"}), QString());
        QVERIFY(QTest::qWaitFor([&] { return exited.count() == 1; }, 10000));
        QVERIFY(host.hasLastScreen("a"));
        QVERIFY(host.hasTerminal("a")); // the page is still there, until the owner opens it again or the agent goes
        QTest::qWait(300);
        const QImage shot = host.grab().toImage().convertToFormat(QImage::Format_RGB32);
        const QRgb owners = qRgb(12, 34, 56);
        bool text = false; // something other than the background is drawn: the text of the last screen
        for (int y = 0; y < shot.height() / 4 && !text; ++y)
            for (int x = 0; x < shot.width() / 2 && !text; ++x) text = shot.pixel(x, y) != owners;
        QVERIFY(text);
        host.dropTerminal("a");
        QVERIFY(!host.hasLastScreen("a"));
    }

    // Konsole tells the size of the window ("Size: 96 x 40") for a moment after every resize; this window is not a
    // terminal emulator, and the figure says nothing to its owner.
    void theSizeHintOfKonsoleIsNotShown()
    {
        TerminalHost host;
        host.resize(700, 400);
        host.show();
        QCOMPARE(host.ensureTerminal("a", {"sleep", "30"}), QString());
        QVERIFY(QTest::qWaitFor([&] { return host.processId("a") > 0; }, 5000));
        QTest::qWait(400);
        for (int w = 640; w <= 800; w += 40) { host.resize(w, 400 + (w - 640) / 4); QTest::qWait(150); }
        for (auto *label : host.findChildren<QLabel *>())
            if (label->isVisible()) QVERIFY2(!label->text().contains(QRegularExpression("^\\D{0,24}\\d+\\s*[x\u00d7]\\s*\\d+\\s*$")), qPrintable(label->text()));
    }

    // Files and pictures dropped or pasted on the terminal are taken for the agent; words stay the terminal's own.
    void filesDroppedOrPastedOnTheTerminalAreTakenAndWordsAreNot()
    {
        TerminalHost host;
        host.resize(800, 500);
        host.show();
        QCOMPARE(host.ensureTerminal("a", {"sh", "-c", "exec sleep 30"}), QString());
        QVERIFY(QTest::qWaitFor([&] { return host.processId("a") > 0 && host.display("a"); }, 5000));
        QStringList given;
        bool wanted = true;
        host.takesFiles = [&](const QString &) { return wanted; };
        connect(&host, &TerminalHost::filesGiven, this, [&](const QString &agent, const QMimeData *data) {
            given << agent + (data->hasImage() ? " picture" : " files");
        });
        auto drop = [&](const QMimeData &data) {
            QDragEnterEvent enter(QPoint(10, 10), Qt::CopyAction, &data, Qt::LeftButton, Qt::NoModifier);
            QCoreApplication::sendEvent(host.display("a"), &enter);
            QDropEvent event(QPointF(10, 10), Qt::CopyAction, &data, Qt::LeftButton, Qt::NoModifier);
            QCoreApplication::sendEvent(host.display("a"), &event);
        };
        QMimeData files;
        files.setUrls({QUrl::fromLocalFile("/etc/hostname")});
        drop(files);
        QCOMPARE(given, QStringList{"a files"});
        QMimeData words;
        words.setText("hello");
        drop(words);
        QCOMPARE(given.size(), 1);

        auto paste = [&] {
            QKeyEvent override(QEvent::ShortcutOverride, Qt::Key_V, Qt::ControlModifier | Qt::ShiftModifier);
            override.ignore();
            QCoreApplication::sendEvent(host.display("a"), &override);
            const bool ours = override.isAccepted();
            QKeyEvent press(QEvent::KeyPress, Qt::Key_V, Qt::ControlModifier | Qt::ShiftModifier);
            QCoreApplication::sendEvent(host.display("a"), &press);
            return ours;
        };
        QImage picture(4, 4, QImage::Format_RGB32);
        picture.fill(Qt::red);
        QApplication::clipboard()->setImage(picture);
        paste();
        QCOMPARE(given, (QStringList{"a files", "a picture"}));
        QApplication::clipboard()->setText("just words");
        paste();
        QCOMPARE(given.size(), 2);
        wanted = false; // an older Core: everything is Konsole's
        drop(files);
        QCOMPARE(given.size(), 2);
    }

    // The line Core asks to have typed after a limit goes only into a prompt line that is empty, so the terminal keeps
    // track of what was put into it: by the owner, or by the app for them.
    void theTerminalKnowsWhetherSomethingStandsInItsLine()
    {
        TerminalHost host;
        host.resize(800, 500);
        host.show();
        const QDateTime before = QDateTime::currentDateTimeUtc().addSecs(-1);
        QCOMPARE(host.ensureTerminal("a", {"cat"}), QString());
        QVERIFY(QTest::qWaitFor([&] { return host.processId("a") > 0 && host.display("a"); }, 5000));
        QVERIFY(host.use("a").started > before && !host.use("a").inputAt.isValid());
        const auto press = [&](int key, const QString &text, Qt::KeyboardModifiers modifiers = Qt::NoModifier) {
            QKeyEvent event(QEvent::KeyPress, key, modifiers, text);
            QCoreApplication::sendEvent(host.display("a"), &event);
        };
        press(Qt::Key_Shift, {}, Qt::ShiftModifier);
        QCOMPARE(host.use("a").inputs, 0u);
        press(Qt::Key_A, "a");
        QVERIFY(host.use("a").inputAt.isValid() && !host.use("a").lastWasReturn && host.use("a").inputs > 0);
        press(Qt::Key_Return, "\r", Qt::ShiftModifier); // a new line, not a sent one
        QVERIFY(!host.use("a").lastWasReturn);
        press(Qt::Key_Return, "\r");
        QVERIFY(host.use("a").lastWasReturn);
        // What the app types for a dialog is not the owner's, and does not count.
        const quint64 count = host.use("a").inputs;
        const QDateTime at = host.use("a").inputAt;
        host.type("a", "y");
        host.type("a", "\x1b");
        host.type("a", "\r");
        QCOMPARE(host.use("a").inputAt, at);
        // Text the app pastes stands in the line until a Return.
        host.type("a", "\x1b[200~words\x1b[201~");
        QVERIFY(!host.use("a").lastWasReturn);
        QCOMPARE(host.use("a").inputs, count + 1); // counted: it may land while something else is being typed
        host.type("a", "\r");
        QVERIFY(host.use("a").lastWasReturn);
        QCOMPARE(host.use("a").inputs, count + 1);
        QInputMethodEvent composing("x", {});
        QCoreApplication::sendEvent(host.display("a"), &composing);
        QVERIFY(!host.use("a").lastWasReturn && host.use("a").inputs > count + 1);
    }

    // A Return empties the line only where it sends the line.
    void aReturnThatSendsNoLineDoesNotEmptyIt()
    {
        TerminalHost host;
        bool dialog = false;
        host.asks = [&dialog](const QString &) { return dialog; };
        host.resize(800, 500);
        host.show();
        QCOMPARE(host.ensureTerminal("a", {"cat"}), QString());
        QVERIFY(QTest::qWaitFor([&] { return host.processId("a") > 0 && host.display("a"); }, 5000));
        const auto press = [&](int key, const QString &text) {
            QKeyEvent override(QEvent::ShortcutOverride, key, Qt::NoModifier, text), event(QEvent::KeyPress, key, Qt::NoModifier, text);
            QCoreApplication::sendEvent(host.display("a"), &override);
            QCoreApplication::sendEvent(host.display("a"), &event);
        };
        const auto enter = [&] { press(Qt::Key_Return, "\r"); };
        const auto empty = [&] { return host.use("a").lastWasReturn; };
        // The app's Return answers a dialog: it does not send what the owner had typed.
        press(Qt::Key_A, "a");
        host.type("a", "\r");
        QVERIFY(!empty());
        // In a dialog, the owner's Return and the app's pick an entry.
        dialog = true;
        enter();
        QVERIFY(!empty());
        host.type("a", "\x1b[200~no\x1b[201~");
        host.type("a", "\r");
        QVERIFY(!empty());
        dialog = false;
        enter();
        QVERIFY(empty());
        // After a backslash, Return is a new line of the same message.
        press(Qt::Key_Backslash, "\\");
        enter();
        QVERIFY(!empty());
        press(Qt::Key_B, "b");
        enter();
        QVERIFY(empty());
        host.type("a", "\x1b[200~ends in \\\x1b[201~");
        host.type("a", "\r");
        QVERIFY(!empty());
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

    // The terminal is Konsole's own, not ours: the owner's default profile decides colours and the scroll bar,
    // and the host adds no frame, margin or colour of its own around it.
    /// "Show in terminal" runs on the user interface's thread.
    void theAskedPlaceIsFoundQuicklyInALongScrollback()
    {
        TerminalHost host;
        host.resize(800, 500);
        host.show();
        QCOMPARE(host.ensureTerminal("a", {"sh", "-c", "echo 'Should I apply it to the dev account?'; seq -f 'line %g of the output of a long build' 100000; "
                                                      "echo 'Which region should it be in?'; echo done-printing; exec sleep 60"}), QString());
        QTRY_VERIFY_WITH_TIMEOUT(host.screen("a").join('\n').contains("done-printing"), 60000);
        QElapsedTimer timer;
        timer.start();
        host.showAsked("a", "Which region should it be in?");
        const qint64 recent = timer.restart();
        host.showAsked("a", "Should I apply it to the dev account?");
        const qint64 farUp = timer.elapsed();
        qInfo() << "rows" << host.rows("a").size() << "recent" << recent << "ms, far up" << farUp << "ms";
        QVERIFY2(recent < 2000, qPrintable(QString::number(recent)));
        QVERIFY2(farUp < 2000, qPrintable(QString::number(farUp)));
    }

    /// Read every 50 ms while an answer waits for its dialog, on the user interface's thread.
    void theScreenOfAHiddenTerminalIsReadWithoutItsScrollback()
    {
        TerminalHost host;
        host.resize(800, 500);
        host.show();
        QCOMPARE(host.ensureTerminal("a", {"sh", "-c", "seq -f 'line %g of the output of a long build' 100000; echo done-printing; "
                                                      "printf '\\n\\n\\n'; exec sleep 60"}), QString());
        QTRY_VERIFY_WITH_TIMEOUT(host.screen("a").join('\n').contains("done-printing"), 60000);
        const int page = host.scrollBar("a")->pageStep();
        host.hide();
        QElapsedTimer timer;
        timer.start();
        QStringList screen;
        for (int i = 0; i < 20; ++i) screen = host.screen("a");
        const qint64 took = timer.elapsed();
        qInfo() << "rows held" << host.rows("a").size() << "; 20 reads of a hidden screen" << took << "ms";
        QCOMPARE(screen.size(), page);
        QCOMPARE(screen.last().trimmed(), QString("done-printing"));
        QVERIFY2(took < 500, qPrintable(QString::number(took)));
    }

    void showsTheOwnersDefaultKonsoleProfileWithNothingOfOursAroundIt_data()
    {
        QTest::addColumn<QString>("ourTheme");
        QTest::newRow("before the app's colours") << QString();
        QTest::newRow("in the app's dark colours") << QStringLiteral("dark");
        QTest::newRow("in the app's light colours") << QStringLiteral("light");
    }

    void showsTheOwnersDefaultKonsoleProfileWithNothingOfOursAroundIt()
    {
        QFETCH(QString, ourTheme);
        SystemAppearance desktop;
        SwitchyardSchemeApplier colours(&desktop);
        if (!ourTheme.isEmpty()) colours.apply(ourTheme);
        TerminalHost host;
        host.resize(600, 400);
        host.show();
        QCOMPARE(host.ensureTerminal("a", {"sleep", "30"}), QString());
        QVERIFY(QTest::qWaitFor([&] { return host.processId("a") > 0; }, 5000));
        QTest::qWait(600); // the first paint
        const QImage shot = host.grab().toImage().convertToFormat(QImage::Format_RGB32);
        const QRgb owners = qRgb(12, 34, 56); // the background of the colour scheme in the owner's profile
        QCOMPARE(shot.pixel(shot.width() / 2, shot.height() / 2), owners);
        QCOMPARE(shot.pixel(0, 0), owners);                                  // no frame, no margin of ours
        QCOMPARE(shot.pixel(shot.width() - 1, shot.height() / 2), owners);   // the profile hides the scroll bar
        QCOMPARE(shot.pixel(shot.width() - 1, shot.height() - 1), owners);
        QCOMPARE(shot.pixel(0, shot.height() - 1), owners);
    }
};

// The owner's Konsole settings must exist before anything reads them, so they are made before the application.
int main(int argc, char **argv)
{
    QTemporaryDir home;
    if (!home.isValid()) return 1;
    const auto write = [&](const QString &relative, const QByteArray &text) {
        const QString path = home.filePath(relative);
        QDir().mkpath(QFileInfo(path).absolutePath());
        QFile file(path);
        if (!file.open(QIODevice::WriteOnly)) return false;
        file.write(text);
        return true;
    };
    const bool ok =
        write("config/konsolerc", "[Desktop Entry]\nDefaultProfile=Owner.profile\n")
        && write("data/konsole/Owner.profile",
                 "[Appearance]\nColorScheme=Owner\nFont=Hack,14,-1,5,50,0,0,0,0,0\n\n[General]\nName=Owner\nParent=FALLBACK/\n\n[Scrolling]\nScrollBarPosition=2\nHistoryMode=2\n")
        && write("data/konsole/Owner.colorscheme",
                 "[Background]\nColor=12,34,56\n\n[Foreground]\nColor=250,250,250\n\n[General]\nDescription=Owner\nOpacity=1\n");
    if (!ok) return 1;
    qputenv("XDG_CONFIG_HOME", home.filePath("config").toUtf8());
    qputenv("XDG_DATA_HOME", home.filePath("data").toUtf8());
    QApplication app(argc, argv);
    TstTerminal test;
    return QTest::qExec(&test, argc, argv);
}
#include "tst_terminal.moc"

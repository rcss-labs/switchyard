// Pictures and files for an agent (spec 0.1.12, 31).
#include <QBuffer>
#include <QImage>
#include <QMimeData>

#include "coreenv.h"
#include "models/attachments.h"
#include "models/questionscontroller.h"

using namespace sy;

struct StubTerminals : AnswerTerminals {
    quint64 serial = 1;
    QList<QPair<QString, QString>> typed;
    quint64 typable(const QString &) const override { return serial; }
    void type(const QString &agent, const QString &bytes) override { typed << qMakePair(agent, bytes); }
    QStringList screen(const QString &) const override { return {}; }
    void showAsked(const QString &, const QString &) override {}
};

static QString write(const QTemporaryDir &dir, const QString &name, const QByteArray &content)
{
    QFile f(dir.filePath(name));
    f.open(QIODevice::WriteOnly);
    f.write(content);
    return f.fileName();
}

class TstAttachments : public QObject {
    Q_OBJECT
    static QString info(AttachmentSet &set, int i) { return set.files().value(i).toMap().value("info").toString(); }
private slots:
    void aChipSaysWhatTheFileIsAndWhyItCannotGo()
    {
        QTemporaryDir dir;
        QImage picture(390, 844, QImage::Format_RGB32);
        picture.fill(Qt::white);
        QVERIFY(picture.save(dir.filePath("button.png")));
        AttachmentSet set;
        set.add({dir.filePath("button.png"), write(dir, "phone.log", QByteArray("a line\n").repeated(212)), write(dir, "-i.bin", QByteArray(3000, '\0'))});
        QCOMPARE(info(set, 0), QString("390 \u00d7 844"));
        QCOMPARE(info(set, 1), QString("212 lines"));
        QCOMPARE(info(set, 2), QString("3 KB"));
        set.add({dir.filePath("phone.log")}); // the same file once
        QCOMPARE(set.files().size(), 3);
        QFile big(dir.filePath("big.log"));
        QVERIFY(big.open(QIODevice::WriteOnly) && big.resize(26 * 1024 * 1024));
        big.close();
        set.add({big.fileName()});
        QCOMPARE(set.files()[3].toMap().value("problem").toString(), QString("Too large: 25 MB a file"));
        QCOMPARE(set.paths().size(), 3); // nothing of that file is copied
        set.remove(3);
        for (int i = 0; i < 18; ++i) set.add({write(dir, QStringLiteral("n%1.txt").arg(i), "x")});
        QCOMPARE(set.paths().size(), 20);
        QCOMPARE(set.files().last().toMap().value("problem").toString(), QString("Only 20 files go with one message"));
    }

    void aClipboardPictureIsAFileUntilItIsNoLongerWanted()
    {
        QMimeData text;
        text.setText("some words");
        QVERIFY(!carriesFiles(&text));
        QImage picture(10, 10, QImage::Format_RGB32);
        picture.fill(Qt::red);
        QMimeData image;
        image.setImageData(picture);
        QVERIFY(carriesFiles(&image));
        QMimeData both; // cells of a spreadsheet: the words are meant
        both.setImageData(picture);
        both.setText("1\t2");
        QVERIFY(!carriesFiles(&both));
        QMimeData web;
        web.setUrls({QUrl("https://example.com/a.png")});
        QVERIFY(!carriesFiles(&web));

        AttachmentSet set;
        QVERIFY(!set.take(&text));
        QVERIFY(set.take(&image));
        QCOMPARE(set.paths().size(), 1);
        const QString copy = set.paths()[0];
        QVERIFY(QFileInfo::exists(copy));
        set.remove(0);
        QVERIFY(!QFileInfo::exists(copy));
    }

    void droppedFilesArePastedIntoThatAgentsTerminalAndNothingIsSent()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); });
        QVERIFY(env.connected());
        AttachmentsController *a = env.controller.attachments();
        StubTerminals terminals;
        a->setTerminals(&terminals);
        QTemporaryDir dir;
        const QString file = write(dir, "a b.log", "x\n");
        QMimeData drop;
        drop.setUrls({QUrl::fromLocalFile(file)});
        QVERIFY(a->wants("s3"));
        a->give("s3", &drop);
        QTRY_COMPARE(terminals.typed.size(), 1);
        QCOMPARE(terminals.typed[0].first, QString("s3"));
        QVERIFY(terminals.typed[0].second.startsWith("\x1b[200~'"));
        QVERIFY(terminals.typed[0].second.endsWith("\x1b[201~")); // no Return after it
        QCOMPARE(env.daemon.attachCalls[0].value("paths").toArray()[0].toString(), file);

        env.daemon.attachFailure = {error_code::Conflict, "Update Switchyard on devbox"};
        a->give("s3", &drop);
        QTRY_COMPARE(a->problem("s3"), QString("Update Switchyard on devbox"));
        QCOMPARE(terminals.typed.size(), 1);
        env.daemon.attachFailure.reset();
        a->give("s3", &drop);
        QTRY_COMPARE(terminals.typed.size(), 2);
        QCOMPARE(a->problem("s3"), QString()); // the note went with its cause

        // The terminal was replaced while the file was copied: nothing goes into the other one.
        env.daemon.attachDeferred = true;
        a->give("s3", &drop);
        QTRY_COMPARE(env.server.countOf("sessions.attach"), 4);
        terminals.serial = 2;
        QVERIFY(env.server.release("sessions.attach", FakeReply::ok(env.daemon.attached({file}))));
        QTRY_VERIFY(!a->problem("s3").isEmpty());
        QCOMPARE(terminals.typed.size(), 2);
    }

    void aFolderStaysWithTheTerminal()
    {
        QTemporaryDir dir;
        QVERIFY(QDir(dir.path()).mkdir("logs"));
        const QString file = write(dir, "phone.log", "x\n");
        QMimeData folder;
        folder.setUrls({QUrl::fromLocalFile(dir.filePath("logs"))});
        QVERIFY(!carriesFiles(&folder)); // pasted by the terminal itself, as before files could be attached
        QMimeData mixed;
        mixed.setUrls({QUrl::fromLocalFile(file), QUrl::fromLocalFile(dir.filePath("logs"))});
        QVERIFY(!carriesFiles(&mixed));
        AttachmentSet set;
        QVERIFY(!set.addUrls(folder.urls()));
        QVERIFY(set.addUrls(mixed.urls())); // a form takes the file of them
        QCOMPARE(set.paths(), QStringList{file});
        QVERIFY(!set.addUrls({QUrl::fromLocalFile(file)})); // nothing new: no chip was added
        QMimeData again;
        again.setUrls({QUrl::fromLocalFile(file)});
        QVERIFY(set.take(&again)); // pasted twice, it is still not pasted as text
        QCOMPARE(set.paths().size(), 1);
    }

    void nothingIsPastedWhileTheAgentShowsADialog()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); });
        QVERIFY(env.connected());
        AttachmentsController *a = env.controller.attachments();
        StubTerminals terminals;
        a->setTerminals(&terminals);
        QTemporaryDir dir;
        QMimeData drop;
        drop.setUrls({QUrl::fromLocalFile(write(dir, "y.log", "x\n"))});
        env.daemon.attachDeferred = true;
        a->give("s3", &drop);
        QTRY_COMPARE(env.server.countOf("sessions.attach"), 1);
        // A dialog opens while the file is copied: a key of the path would answer it.
        Question question;
        question.id = "p1";
        question.kind = "permission";
        question.title = "Wants to run a command";
        Session asking = env.daemon.sessions.value("s3");
        asking.state = SessionState::WaitingOnMe;
        asking.waitingReason = WaitingReason::Question;
        asking.question = question;
        env.daemon.pushSession(asking);
        QTRY_VERIFY(env.controller.session("s3")->question.has_value());
        QVERIFY(env.server.release("sessions.attach", FakeReply::ok(env.daemon.attached(drop.urls().isEmpty() ? QStringList() : QStringList{drop.urls()[0].toLocalFile()}))));
        QTRY_COMPARE(a->problem("s3"), QString("Answer that first"));
        QVERIFY(terminals.typed.isEmpty());
    }

    void anOlderCoreLeavesTheTerminalAlone()
    {
        CoreEnv env([](FakeDaemon &d) { d.seedCare(); d.capabilities.removeAll("attachments"); });
        QVERIFY(env.connected());
        StubTerminals terminals;
        env.controller.attachments()->setTerminals(&terminals);
        QVERIFY(!env.controller.attachments()->wants("s3"));
    }
};

QTEST_MAIN(TstAttachments)
#include "tst_attachments.moc"

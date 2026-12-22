// The state behind the repository field of "New agent" and "Send to agent": when to ask Core, which answers count,
// and what ends up in `extra_folders`. Core is a stub whose answers the test gives by hand.
#include <QJsonDocument>
#include <QSignalSpy>
#include <QtTest>

#include "models/suggest.h"

using namespace sy;

static QJsonObject obj(const char *json) { return QJsonDocument::fromJson(json).object(); }

struct Core {
    struct Pending { QString method; QJsonObject params; std::function<void(const RpcResult &)> done; };
    QList<Pending> asked;
    int answered = 0;
    RpcFunction rpc()
    {
        return [this](const QString &method, const QJsonObject &params, std::function<void(const RpcResult &)> done) { asked.append({method, params, std::move(done)}); };
    }
    void answer(int index, const QJsonObject &result) { RpcResult r; r.ok = true; r.result = result; asked[index].done(r); }
    void fail(int index, int code, const QString &message) { RpcResult r; r.errorCode = code; r.errorMessage = message; asked[index].done(r); }
};

static const char *kTwoRepos = R"({"primary":{"path":"/r/infra","name":"infra"},"also":[{"path":"/r/ci","name":"ci"},{"path":"/r/docs","name":"docs"}],
    "confidence":"high","reason":"The ticket is about the infra repository","method":"agent","problem":null})";

class TstSuggest : public QObject {
    Q_OBJECT
private slots:
    void anInboxItemIsAskedAtOnceAndFillsTheField()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        QSignalSpy filled(&c, &WorkspaceSuggestController::repositorySuggested);
        c.startForItem("i1", "claude");
        QCOMPARE(core.asked.size(), 1);
        QCOMPARE(core.asked[0].method, QString("workspace.suggest"));
        QCOMPARE(core.asked[0].params.value("source_item_id").toString(), QString("i1"));
        QCOMPARE(core.asked[0].params.value("agent").toString(), QString("claude"));
        QVERIFY(c.looking());
        core.answer(0, obj(kTwoRepos));
        QVERIFY(!c.looking());
        QCOMPARE(filled.size(), 1);
        QCOMPARE(filled.at(0).at(0).toString(), QString("/r/infra"));
        QCOMPARE(c.reason(), QString("The ticket is about the infra repository"));
        QVERIFY(c.hint().isEmpty());
        QCOMPARE(c.also().size(), 2);
        QCOMPARE(c.also().at(0).toMap().value("checked").toBool(), false); // offered, never ticked for the owner
    }

    void typedTextIsAskedOnlyAfterThePauseAndWithEnoughText()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        c.setPauseMs(30);
        c.textEdited("too short", "claude");
        QTest::qWait(80);
        QCOMPARE(core.asked.size(), 0);
        QVERIFY(!c.looking());
        c.textEdited("Move the dev database to DocumentDB please", "claude");
        QTest::qWait(10);
        c.textEdited("Move the dev database to DocumentDB please, today", "claude"); // typing again restarts the pause
        QTest::qWait(15);
        QCOMPARE(core.asked.size(), 0);
        QTRY_COMPARE(core.asked.size(), 1);
        QCOMPARE(core.asked[0].params.value("text").toString(), QString("Move the dev database to DocumentDB please, today"));
        QVERIFY(!core.asked[0].params.contains("source_item_id"));
    }

    void anAnswerForOlderTextIsDropped()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        c.setPauseMs(10);
        QSignalSpy filled(&c, &WorkspaceSuggestController::repositorySuggested);
        c.textEdited("Move the dev database to DocumentDB", "claude");
        QTRY_COMPARE(core.asked.size(), 1);
        c.textEdited("Rotate the base image of the build agents", "claude");
        core.answer(0, obj(kTwoRepos)); // for the text that is no longer there
        QCOMPARE(filled.size(), 0);
        QVERIFY(c.reason().isEmpty());
        QTRY_COMPARE(core.asked.size(), 2);
        core.answer(1, obj(R"({"primary":{"path":"/r/ci","name":"ci"},"also":[],"confidence":"medium","reason":"build agents","method":"agent","problem":null})"));
        QCOMPARE(filled.size(), 1);
        QCOMPARE(filled.at(0).at(0).toString(), QString("/r/ci"));
    }

    void textThatBecomesTooShortCancelsWhatIsPending()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        c.setPauseMs(10);
        QSignalSpy filled(&c, &WorkspaceSuggestController::repositorySuggested);
        c.textEdited("Move the dev database to DocumentDB", "claude");
        QTRY_COMPARE(core.asked.size(), 1);
        c.textEdited("Move", "claude");
        QVERIFY(!c.looking());
        core.answer(0, obj(kTwoRepos));
        QCOMPARE(filled.size(), 0);
    }

    void anAnswerAfterTheOwnerChoseChangesNothing()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        QSignalSpy filled(&c, &WorkspaceSuggestController::repositorySuggested);
        c.startForItem("i1", "claude");
        c.ownerChose();
        core.answer(0, obj(kTwoRepos));
        QCOMPARE(filled.size(), 0);
        QVERIFY(c.reason().isEmpty());
        QVERIFY(c.also().isEmpty());
        QVERIFY(!c.looking());
    }

    void choosingKeepsTheTicksTheOwnerAlreadyMade()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        c.startForItem("i1", "claude");
        core.answer(0, obj(kTwoRepos));
        c.setAlsoChecked(0, true);
        c.ownerChose(); // the owner picks another main repository
        QVERIFY(c.reason().isEmpty()); // the reason was for the repository that was filled in
        QCOMPARE(c.extraFolders("/r/other"), QStringList({"/r/ci"}));
    }

    void anAnswerAfterTheWindowClosedChangesNothing()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        QSignalSpy filled(&c, &WorkspaceSuggestController::repositorySuggested);
        c.startForItem("i1", "claude");
        c.reset();
        core.answer(0, obj(kTwoRepos));
        QCOMPARE(filled.size(), 0);
        QVERIFY(c.also().isEmpty());
    }

    void aChoiceOfTheOwnerIsNotOverwrittenByALaterQuestionEither()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        c.setPauseMs(10);
        QSignalSpy filled(&c, &WorkspaceSuggestController::repositorySuggested);
        c.textEdited("Move the dev database to DocumentDB", "claude");
        QTRY_COMPARE(core.asked.size(), 1);
        core.answer(0, obj(kTwoRepos));
        QCOMPARE(filled.size(), 1);
        c.ownerChose();
        c.textEdited("Move the dev database to DocumentDB now", "claude");
        QTest::qWait(60);
        QCOMPARE(core.asked.size(), 1); // nothing to find out any more
    }

    void lowOrNoConfidenceOnlyShowsAHint()
    {
        for (const char *confidence : {"low", "none"}) {
            Core core;
            WorkspaceSuggestController c(core.rpc());
            QSignalSpy filled(&c, &WorkspaceSuggestController::repositorySuggested);
            c.startForItem("i1", "claude");
            core.answer(0, QJsonObject{{"primary", QJsonObject{{"path", "/r/infra"}, {"name", "infra"}}},
                                       {"also", QJsonArray{QJsonObject{{"path", "/r/ci"}, {"name", "ci"}}}},
                                       {"confidence", confidence}, {"reason", "maybe"}, {"method", "agent"}, {"problem", QJsonValue::Null}});
            QCOMPARE(filled.size(), 0);
            QCOMPARE(c.hint(), QString("Not sure which repository this needs. It could be infra or ci."));
            QVERIFY(c.also().isEmpty()); // other repositories are offered only next to a repository that was filled in
        }
    }

    void nothingToGuessFromIsJustNotSure()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        c.startForItem("i1", "claude");
        core.answer(0, obj(R"({"primary":null,"also":[],"confidence":"none","reason":"","method":"none","problem":null})"));
        QCOMPARE(c.hint(), QString("Not sure which repository this needs"));
        QVERIFY(c.problem().isEmpty());
    }

    void aProblemIsOneQuietLineAndNothingIsFilled()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        QSignalSpy filled(&c, &WorkspaceSuggestController::repositorySuggested);
        c.startForItem("i1", "claude");
        core.answer(0, obj(R"({"primary":null,"also":[],"confidence":"none","reason":"","method":"none","problem":"Claude Code did not answer in 25 seconds"})"));
        QCOMPARE(filled.size(), 0);
        QCOMPARE(c.problem(), QString("Claude Code did not answer in 25 seconds"));
        QVERIFY(!c.looking());
    }

    void aCoreWithoutTheMethodGivesNoSuggestionAndNoMessage()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        c.startForItem("i1", "claude");
        core.fail(0, -32601, "method not found");
        QVERIFY(!c.looking());
        QVERIFY(c.problem().isEmpty());
        QVERIFY(c.hint().isEmpty());
        QVERIFY(c.reason().isEmpty());
    }

    void anotherFailureIsAQuietLineToo()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        c.startForItem("i1", "claude");
        core.fail(0, -32001, "item not found");
        QCOMPARE(c.problem(), QString("item not found"));
    }

    void theReasonIsOnePlainLineOfAtMostTwoHundredCharacters()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        c.startForItem("i1", "claude");
        core.answer(0, QJsonObject{{"primary", QJsonObject{{"path", "/r/infra"}, {"name", "infra"}}}, {"also", QJsonArray()}, {"confidence", "high"},
                                   {"reason", QString("first line\nsecond <b>line</b> ") + QString(400, 'x')}, {"method", "agent"}, {"problem", QJsonValue::Null}});
        QVERIFY(!c.reason().contains('\n'));
        QVERIFY(c.reason().size() <= 200);
        QVERIFY(c.reason().startsWith("first line second <b>line</b>")); // kept as text, never turned into markup
    }

    void theMainRepositoryIsNeverOfferedAsAnExtraOne()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        c.startForItem("i1", "claude");
        core.answer(0, obj(R"({"primary":{"path":"/r/infra","name":"infra"},"also":[{"path":"/r/infra","name":"infra"},{"path":"/r/ci","name":"ci"}],
            "confidence":"high","reason":"","method":"link","problem":null})"));
        QCOMPARE(c.also().size(), 1);
        QCOMPARE(c.also().at(0).toMap().value("path").toString(), QString("/r/ci"));
    }

    void onlyTickedRepositoriesAndAddedFoldersBecomeExtraFolders()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        c.startForItem("i1", "claude");
        core.answer(0, obj(kTwoRepos));
        QCOMPARE(c.extraFolders("/r/infra"), QStringList()); // nothing ticked, nothing sent
        c.setAlsoChecked(1, true);
        c.addFolder("/home/me/notes");
        c.addFolder("/home/me/notes"); // twice is once
        QCOMPARE(c.extraFolders("/r/infra"), QStringList({"/r/docs", "/home/me/notes"}));
        // The owner changed the main repository to a ticked one: it cannot be an extra folder of itself.
        QCOMPARE(c.extraFolders("/r/docs"), QStringList({"/home/me/notes"}));
        c.setAlsoChecked(1, false);
        QCOMPARE(c.extraFolders("/r/infra"), QStringList({"/home/me/notes"}));
        c.removeAdded(0);
        QCOMPARE(c.extraFolders("/r/infra"), QStringList());
    }

    void aNewAnswerReplacesTheOfferedRepositoriesButKeepsAddedFolders()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        c.setPauseMs(10);
        c.textEdited("Move the dev database to DocumentDB", "claude");
        QTRY_COMPARE(core.asked.size(), 1);
        core.answer(0, obj(kTwoRepos));
        c.setAlsoChecked(0, true);
        c.addFolder("/home/me/notes");
        c.textEdited("Rotate the base image of the build agents", "claude");
        QTRY_COMPARE(core.asked.size(), 2);
        core.answer(1, obj(R"({"primary":{"path":"/r/ci","name":"ci"},"also":[{"path":"/r/docs","name":"docs"}],"confidence":"high","reason":"","method":"agent","problem":null})"));
        QCOMPARE(c.also().size(), 1);
        QCOMPARE(c.also().at(0).toMap().value("checked").toBool(), false);
        QCOMPARE(c.extraFolders("/r/ci"), QStringList({"/home/me/notes"}));
    }

    void aRemoteHostAsksForNothingAndSendsOnlyTheFoldersNamedForIt()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        QSignalSpy filled(&c, &WorkspaceSuggestController::repositorySuggested);
        c.startForItem("i1", "claude");
        core.answer(0, obj(kTwoRepos));
        c.setAlsoChecked(0, true);
        c.addFolder("/home/me/notes");
        c.startForItem("i1", "claude"); // a second question is on its way when the owner picks the remote host
        c.setHost("build-box");
        QVERIFY(!c.looking());
        core.answer(1, obj(kTwoRepos)); // dropped
        QCOMPARE(filled.size(), 1);
        QVERIFY(c.also().isEmpty() && c.reason().isEmpty());
        QCOMPARE(c.extraFolders("/r/x"), QStringList());
        c.setTyped(" ~/other ");
        QCOMPARE(c.extraFolders("/r/x"), QStringList({"~/other"})); // typed, Add not pressed
        c.addTyped();
        QCOMPARE(c.typed(), QString());
        QCOMPARE(c.added().size(), 1);
        QCOMPARE(c.extraFolders("/r/x"), QStringList({"~/other"}));
        c.setHost("another-box");
        QCOMPARE(c.extraFolders("/r/x"), QStringList());
        c.startForItem("i1", "claude");
        QCOMPARE(core.asked.size(), 2); // nothing asked for another computer
    }

    void switchingBackToThisComputerAsksAgain()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        c.setHost("build-box");
        c.startForItem("i1", "claude");
        QCOMPARE(core.asked.size(), 0);
        c.setHost("local");
        QCOMPARE(core.asked.size(), 1);
        QCOMPARE(core.asked[0].params.value("source_item_id").toString(), QString("i1"));
        c.addFolder("/home/me/notes");
        QCOMPARE(c.extraFolders("/r/x"), QStringList({"/home/me/notes"}));
    }

    void resettingForgetsEverything()
    {
        Core core;
        WorkspaceSuggestController c(core.rpc());
        c.startForItem("i1", "claude");
        core.answer(0, obj(kTwoRepos));
        c.addFolder("/home/me/notes");
        c.reset();
        QVERIFY(c.also().isEmpty() && c.reason().isEmpty() && c.added().isEmpty() && !c.looking());
        c.startForItem("i2", "claude"); // a new window: a choice made in the old one does not count
        QCOMPARE(core.asked.size(), 2);
    }
};

QTEST_MAIN(TstSuggest)
#include "tst_suggest.moc"

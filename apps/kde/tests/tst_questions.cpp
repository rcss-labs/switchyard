// Answering an agent's question from the orange bar, without a window: the same cases as the Mac app's
// QuestionModelTests, QuestionStoreTests and ScrollbackSearchTests.
#include <QElapsedTimer>
#include <QJsonDocument>
#include <QSignalSpy>
#include <QtTest>

#include "models/question.h"
#include "models/questionscontroller.h"
#include "models/questionspage.h"
#include "models/noticeplan.h"

using namespace sy;

static Session waitingSession(const std::optional<Question> &question, WaitingReason reason = WaitingReason::Terminal, const QString &id = "s")
{
    Session s;
    s.id = id; s.name = id; s.state = SessionState::WaitingOnMe; s.waitingReason = reason; s.question = question;
    return s;
}
static Question permission(const QString &id = "p1")
{
    Question q;
    q.id = id; q.kind = "permission"; q.title = "Wants to run a command"; q.text = "Lists the files"; q.detail = "ls -la"; q.yesNo = true; q.brief = true;
    return q;
}
static Question plan() { Question q; q.id = "q2"; q.kind = "plan"; q.title = "Has a plan for you"; q.text = "1. Do it"; return q; }
static Question oneChoice()
{
    Question q;
    q.id = "q3"; q.kind = "choice"; q.title = q.text = "Which database?";
    q.questions = {{"Which database?", "Database", false, {{"DocumentDB", ""}, {"Mongo", ""}}}};
    return q;
}
static Question twoChoices()
{
    Question q;
    q.id = "q4"; q.kind = "choice"; q.title = q.text = "Which region?";
    q.questions = {{"Which region?", "", false, {{"eu-west-1", ""}, {"us-east-1", ""}}},
                   {"What to add?", "", true, {{"Alarms", ""}, {"Backups", ""}, {"Logs", ""}}}};
    return q;
}
static Question message(const QString &id = "m1")
{
    Question q;
    q.id = id; q.kind = "message"; q.title = q.text = "Should I apply it?"; q.yesNo = true;
    return q;
}

static AgentAsk asked(const std::optional<Question> &q, WaitingReason reason = WaitingReason::Terminal, const QString &last = {})
{
    Session s = waitingSession(q, reason);
    s.lastMessage = last;
    return askOf(s).value_or(AgentAsk{});
}
static AnswerDraft typedDraft(const QString &text) { AnswerDraft d; d.text = text; return d; }
static AnswerControls controls(const AgentAsk &ask, AgentKind agent = AgentKind::Claude, bool canType = true, bool terminalOnly = false,
                               bool busy = false, const AnswerDraft &draft = {})
{
    return AnswerControls::of(ask, agent, canType, terminalOnly, busy, draft);
}
static QStringList titles(const AnswerControls &c) { QStringList out; for (const auto &b : c.buttons) out << b.title; return out; }
static bool allEnabled(const AnswerControls &c) { return std::all_of(c.buttons.begin(), c.buttons.end(), [](const auto &b) { return b.enabled; }); }
static bool noneEnabled(const AnswerControls &c) { return std::none_of(c.buttons.begin(), c.buttons.end(), [](const auto &b) { return b.enabled; }); }

/// Records what would be typed into the agents' terminals.
struct RecordingTerminals : AnswerTerminals {
    QHash<QString, quint64> here{{"s1", 1}, {"s2", 2}, {"s3", 3}};
    QHash<QString, QStringList> typed;
    QStringList shown;
    std::function<void()> onType;
    quint64 typable(const QString &agent) const override { return here.value(agent, 0); }
    void type(const QString &agent, const QString &bytes) override { typed[agent] << bytes; if (onType) onType(); }
    void showAsked(const QString &agent, const QString &needle) override { shown << agent + ":" + needle; }
    QHash<QString, QStringList> screens;
    QStringList screen(const QString &agent) const override { return screens.value(agent); }
};

/// A Core that answers as docs/api.md says, at once.
struct StubCore {
    QHash<QString, Session> sessions;
    QHash<QString, QList<Question>> next;
    QuestionsController *controller = nullptr;
    QList<QPair<QString, QJsonObject>> answers; // {session/question, answer}
    bool older = false, holdsPrompt = false, silent = false, lost = false;
    QList<std::function<void(const RpcResult &)>> held;
    std::optional<QPair<int, QString>> failure;

    void set(const Session &s) { sessions.insert(s.id, s); if (controller) controller->sessionChanged(s); }
    void ask(const QString &id, const Question &q, const QList<Question> &then = {})
    {
        next[id] = then;
        Session s = sessions.value(id);
        s.state = SessionState::WaitingOnMe;
        s.question = q;
        s.waitingReason = q.kind == "message" ? WaitingReason::Question : WaitingReason::Terminal;
        set(s);
    }
    void finishTurn(const QString &id, const QString &saying)
    {
        Session s = sessions.value(id);
        s.state = SessionState::WaitingOnMe;
        s.waitingReason = WaitingReason::Question;
        s.question.reset();
        s.lastMessage = saying;
        set(s);
    }
    RpcFunction rpc()
    {
        return [this](const QString &method, const QJsonObject &p, std::function<void(const RpcResult &)> done) {
            RpcResult r;
            auto fail = [&](int code, const QString &text) { r.errorCode = code; r.errorMessage = text; done(r); };
            if (older) return fail(error_code::MethodNotFound, "unknown method");
            if (p.isEmpty()) return fail(error_code::InvalidParams, "missing id");
            const QString id = p.value("id").toString(), question = p.value("question_id").toString();
            const QJsonObject answer = p.value("answer").toObject();
            if (silent) { held << done; return; }
            if (lost) { r.sent = true; return fail(error_code::Disconnected, "Connection to Switchyard Core was lost"); }
            if (failure) { const auto f = *failure; failure.reset(); return fail(f.first, f.second); }
            Session s = sessions.value(id);
            if (!question.isEmpty() && (!s.question || s.question->id != question)) return fail(error_code::QuestionGone, "that question is not open any more");
            answers << qMakePair(id + "/" + question, answer);
            const bool codex = s.agent == AgentKind::Codex;
            QJsonArray steps;
            const bool message = !s.question || s.question->kind == "message";
            const bool text = answer.contains("text");
            if (message && !answer.contains("in_terminal")) steps = {QJsonObject{{"paste", answer.value("text").toString("yes")}}, QJsonObject{{"key", "enter"}}};
            else if (text) {
                if (codex) steps << QJsonObject{{"key", "escape"}};
                steps << QJsonObject{{"wait", "prompt"}} << QJsonObject{{"paste", answer.value("text")}} << QJsonObject{{"key", "enter"}};
            } else if (codex && answer.contains("yes")) steps = {QJsonObject{{"key", "y"}}};
            else if (codex && answer.contains("no")) steps = {QJsonObject{{"key", "escape"}}};
            r.ok = true;
            r.result = QJsonObject{{"type", steps}};
            done(r);
            // The question is gone, and the next one follows.
            if (s.question) {
                s.question.reset();
                if (!next[id].isEmpty()) { s.question = next[id].takeFirst(); }
                else { s.state = SessionState::Running; s.waitingReason.reset(); }
                set(s);
                if (text && !message && !holdsPrompt) finishTurn(id, "Stopped.");
            }
        };
    }
};

struct Setup {
    StubCore core;
    RecordingTerminals terminals;
    QuestionsController c;
    explicit Setup(bool older = false) : c(core.rpc(), [this](const QString &id) { return core.sessions.contains(id) ? std::optional<Session>(core.sessions.value(id)) : std::nullopt; })
    {
        core.older = older;
        core.controller = &c;
        c.setTerminals(&terminals);
        c.setEnterDelay(10);
        c.setSettleDelay(20);
        c.setPromptLimit(2000);
        for (const QString id : {"s1", "s2", "s3"}) {
            Session s;
            s.id = id; s.name = id; s.state = SessionState::Running;
            core.set(s);
        }
        c.probe();
    }
    void open(const QString &id) { c.setAgent(id); c.toggle(); }
};

static const QString enter = "\r", escape = "\x1b";
static QString paste(const QString &text) { return "\x1b[200~" + text + "\x1b[201~"; }

static const QStringList codexDialog{"  Would you like to run the following command?", "", "  $ ls -la", "",
                                     "  Yes, proceed (y)", "  No, and tell Codex what to do differently (esc)", "",
                                     "  Press enter to confirm or esc to cancel", ""};

static Question codexPermission(const QString &id = "p1")
{
    Question q = permission(id);
    q.dialog = "esc to cancel";
    q.dialogCommand = "ls -la";
    return q;
}

/// s2 is Codex and asks before its dialog is on the screen.
static void askCodex(Setup &t, const Question &q = codexPermission(), const QList<Question> &then = {})
{
    Session s = t.core.sessions.value("s2");
    s.agent = AgentKind::Codex;
    t.core.set(s);
    t.core.ask("s2", q, then);
    t.open("s2");
}

class TstQuestions : public QObject {
    Q_OBJECT
private slots:
    void aSessionCarriesItsQuestion()
    {
        const auto s = Session::fromJson(QJsonDocument::fromJson(R"({"id":"s","question":{"id":"q","kind":"choice","title":"Which?","text":"Which?","yes_no":false,"questions":[{"question":"Which?","header":"H","multi":true,"options":[{"label":"A","description":"a"}]}],"from":"Explore","dialog":"esc to cancel","dialog_command":"ls","position":2,"count":3,"asked_at":"2026-01-01T00:00:00Z"}})").object());
        QVERIFY(s && s->question);
        const Question q = *s->question;
        QCOMPARE(q.kind, QString("choice"));
        QCOMPARE(q.from, QString("Explore"));
        QCOMPARE(q.dialog, QString("esc to cancel"));
        QCOMPARE(q.dialogCommand, QString("ls"));
        QCOMPARE(q.position, 2);
        QCOMPARE(q.count, 3);
        QVERIFY(q.askedAt.isValid());
        QCOMPARE(q.questions, (QList<ChoiceQuestion>{{"Which?", "H", true, {{"A", "a"}}}}));
        QVERIFY(Session::fromJson(s->toJson())->question == s->question);
    }

    void aQuestionFromANewerCoreNeverHidesTheAgent()
    {
        auto session = [](const char *q) { return Session::fromJson(QJsonDocument::fromJson(QByteArray(R"({"id":"s","question":)") + q + "}").object()); };
        const auto poll = session(R"({"id":"q","kind":"poll","title":"t","text":"x"})");
        QVERIFY(poll && poll->question);
        Session s = *poll;
        s.state = SessionState::WaitingOnMe;
        s.waitingReason = WaitingReason::Terminal;
        QVERIFY(askOf(s)->kind == AgentAsk::Kind::Unknown);
        const auto odd = session(R"({"kind":1})");
        QVERIFY(odd && !odd->question);
    }

    void stepsAreReadAsCoreSendsThem()
    {
        using T = TerminalStep::Type;
        const auto steps = stepsFromJson(QJsonDocument::fromJson(R"([{"key":"escape"},{"wait":"prompt"},{"paste":"do this\ninstead"},{"key":"enter"},{"key":"y"}])").array());
        QVERIFY(steps);
        QVERIFY(*steps == (QList<TerminalStep>{{T::Key, "escape"}, {T::WaitForPrompt, {}}, {T::Paste, "do this\ninstead"}, {T::Key, "enter"}, {T::Key, "y"}}));
        for (const char *bad : {R"([{"key":"y"},{"click":1}])", R"([{"key":"tab"}])", R"([{"wait":"moon"}])"})
            QVERIFY2(!stepsFromJson(QJsonDocument::fromJson(bad).array()), bad);
    }

    void aPasteCannotSendOrEndItself()
    {
        QCOMPARE(pasteInput("one\ntwo"), paste("one\rtwo"));
        QCOMPARE(pasteInput("a\x1b[201~\x03" "b\tc\r\nd\u009b" "e"), paste("a[201~b\tc\rde"));
        QCOMPARE(keyInput("y"), QString("y"));
        QCOMPARE(keyInput("escape"), escape);
        QCOMPARE(keyInput("enter"), enter);
    }

    void answersAreWrittenAsTheContractSays()
    {
        auto json = [](const QJsonObject &o) { return QString::fromUtf8(QJsonDocument(o).toJson(QJsonDocument::Compact)); };
        QCOMPARE(json(answer::yes()), QString(R"({"yes":{}})"));
        QCOMPARE(json(answer::yes(true)), QString(R"({"yes":{"mode":"auto"}})"));
        QCOMPARE(json(answer::no()), QString(R"({"no":{}})"));
        QCOMPARE(json(answer::choices({{"Q?", "A, B"}})), QString(R"({"choices":{"Q?":"A, B"}})"));
        QCOMPARE(json(answer::text("hi")), QString(R"({"text":"hi"})"));
        QCOMPARE(json(answer::inTerminal()), QString(R"({"in_terminal":{}})"));
    }

    void theBarSaysWhatTheAgentWants()
    {
        for (const Question &q : {permission(), plan(), oneChoice(), message()}) QCOMPARE(asked(q).title, q.title);
        QCOMPARE(waitingWords(waitingSession(permission())), QString("Wants to run a command"));
        QCOMPARE(waitingWords(waitingSession({}, WaitingReason::Question)), QString("Finished, your turn"));
        QCOMPARE(waitingWords(waitingSession({}, WaitingReason::Terminal)), QString("Asks something in its terminal"));
        QCOMPARE(waitingWords(waitingSession({}, WaitingReason::Interrupted)), QString("Stopped in the middle of its work"));
        Session none = waitingSession({});
        none.waitingReason.reset();
        QCOMPARE(waitingWords(none), QString("Waiting for you"));
        QCOMPARE(waitingShortWords(waitingSession(oneChoice())), QString("Asks you"));
        QCOMPARE(waitingShortWords(waitingSession(message())), QString("Asks you"));
        QCOMPARE(waitingShortWords(waitingSession(plan())), QString("Has a plan for you"));
        QVERIFY(!askOf(waitingSession({}, WaitingReason::Interrupted)));
        Session running = waitingSession({});
        running.state = SessionState::Running;
        QVERIFY(!askOf(running));
    }

    void theDropdownShowsWhatIsAskedOnce()
    {
        Question q = permission();
        q.from = "Explore"; q.position = 2; q.count = 3;
        const AgentAsk a = asked(q);
        QCOMPARE(a.text, QString("Lists the files"));
        QCOMPARE(a.detail, QString("ls -la"));
        QCOMPARE(a.place, QString("2 of 3"));
        QCOMPARE(a.asker, QString("Explore"));
        q.text = q.title;
        QVERIFY(asked(q).text.isEmpty());
        QVERIFY(asked(permission()).place.isEmpty());
        QVERIFY2(asked(oneChoice()).text.isEmpty(), "each question is shown with its options");
        const AgentAsk finished = asked({}, WaitingReason::Question, "All done.");
        QVERIFY(finished.kind == AgentAsk::Kind::Finished && finished.text == "All done." && finished.questionId.isEmpty());
        QVERIFY(asked({}, WaitingReason::Terminal).kind == AgentAsk::Kind::Terminal);
        QCOMPARE(asked(permission()).key, QString("p1"));
        QCOMPARE(asked({}, WaitingReason::Question).key, QString("finished"));
    }

    void aPermissionOffersYesNoAndAnotherWay()
    {
        const auto c = controls(asked(permission()));
        QCOMPARE(titles(c), (QStringList{"Yes", "No"}));
        QVERIFY(c.buttons[0].answer == answer::yes() && c.buttons[1].answer == answer::no());
        QVERIFY(c.buttons[0].primary && !c.buttons[1].primary && allEnabled(c));
        QCOMPARE(c.placeholder, QString("No, do this instead\u2026"));
        QVERIFY(c.fieldEnabled && !c.send->enabled);
        const auto t = controls(asked(permission()), AgentKind::Claude, true, false, false, typedDraft("  use ls\x1b[31m\r\nplease \n"));
        QVERIFY(t.send->enabled && t.send->answer == answer::text("use ls[31m\nplease"));
    }

    void aPartialPermissionHasNoYesAndSaysTheTerminalAnswersIt()
    {
        Question partial = permission();
        partial.incomplete = true;
        partial.yesNo = false;
        const auto c = controls(asked(partial));
        QCOMPARE(titles(c), QStringList{"No"});
        QVERIFY(c.buttons[0].answer == answer::no() && c.buttons[0].enabled);
        QCOMPARE(c.reason, QString("Answer Yes in the terminal."));
        Question withYesNo = partial;
        withYesNo.yesNo = true;
        QCOMPARE(titles(controls(asked(withYesNo))), QStringList{"No"});
    }

    void anOrdinaryPermissionKeepsYesWhateverYesNoSays()
    {
        Question q = permission();
        q.yesNo = false;
        const auto c = controls(asked(q));
        QCOMPARE(titles(c), (QStringList{"Yes", "No"}));
        QVERIFY(c.reason.isEmpty());
    }

    void aPlanOffersTheTwoWaysToGoOn()
    {
        const auto c = controls(asked(plan()));
        QCOMPARE(titles(c), (QStringList{"Yes, auto mode", "Yes, ask me about edits"}));
        QVERIFY(c.buttons[0].answer == answer::yes(true) && c.buttons[1].answer == answer::yes());
        QVERIFY(c.buttons[0].primary && !c.buttons[1].primary);
        QCOMPARE(c.placeholder, QString("What should change?"));
    }

    void aMessageHasYesAndNoOnlyWhenTheyAnswerIt()
    {
        QCOMPARE(titles(controls(asked(message(), WaitingReason::Question))), (QStringList{"Yes", "No"}));
        Question open = message();
        open.yesNo = false;
        const auto c = controls(asked(open, WaitingReason::Question));
        QVERIFY(c.buttons.isEmpty() && c.placeholder == "Your answer\u2026" && c.send->primary);
        QCOMPARE(controls(asked({}, WaitingReason::Question)).placeholder, QString("Write the next message\u2026"));
        const auto terminal = controls(asked({}, WaitingReason::Terminal));
        QVERIFY(terminal.buttons.isEmpty() && !terminal.hasField && !terminal.send);
    }

    void oneQuestionWithOneChoiceIsSentByTheClick()
    {
        const auto c = controls(asked(oneChoice()));
        QVERIFY(c.sendsOnPick && c.choicesEnabled && !c.hasField && c.buttons.isEmpty());
        AnswerDraft d;
        QVERIFY(!controls(asked(oneChoice()), AgentKind::Claude, true, false, false, d).send->enabled);
        d.pick("DocumentDB", 0, false);
        d.setOwn("Aurora instead", 0, false);
        QVERIFY2(d.choices(oneChoice().questions) == (QJsonObject{{"Which database?", "Aurora instead"}}), "an own answer takes the choice's place");
        d.pick("Mongo", 0, false);
        QVERIFY(d.choices(oneChoice().questions) == (QJsonObject{{"Which database?", "Mongo"}}));
    }

    void severalQuestionsAreSentWhenAllAreAnswered()
    {
        const AgentAsk a = asked(twoChoices());
        QVERIFY(!controls(a).sendsOnPick);
        AnswerDraft d;
        d.pick("eu-west-1", 0, false);
        QVERIFY(!controls(a, AgentKind::Claude, true, false, false, d).send->enabled);
        for (const QString label : {"Logs", "Alarms", "Backups", "Backups"}) d.pick(label, 1, true);
        d.setOwn(" dashboards ", 1, true);
        // The options' own order, however they were clicked.
        const auto c = controls(a, AgentKind::Claude, true, false, false, d);
        QVERIFY(c.send->enabled && c.send->answer == answer::choices({{"Which region?", "eu-west-1"}, {"What to add?", "Alarms, Logs, dashboards"}}));
    }

    void withTheTerminalElsewhereOnlyWhatNeedsNoTypingWorks()
    {
        const auto claude = controls(asked(permission()), AgentKind::Claude, false, false, false, typedDraft("x"));
        QVERIFY(allEnabled(claude) && !claude.fieldEnabled && !claude.send->enabled && !claude.reason.isEmpty());
        const auto codex = controls(asked(permission()), AgentKind::Codex, false, false, false, typedDraft("x"));
        QVERIFY(noneEnabled(codex) && !codex.fieldEnabled && !codex.reason.isEmpty());
        QVERIFY(controls(asked(oneChoice()), AgentKind::Claude, false).choicesEnabled);
        const auto msg = controls(asked(message(), WaitingReason::Question), AgentKind::Claude, false, false, false, typedDraft("x"));
        QVERIFY(noneEnabled(msg) && !msg.fieldEnabled);
        QVERIFY(controls(asked(permission())).reason.isEmpty());
    }

    void nothingCanBeClickedTwiceOrWithoutAHook()
    {
        for (const auto &c : {controls(asked(permission()), AgentKind::Claude, true, false, true, typedDraft("x")),
                              controls(asked(permission()), AgentKind::Claude, true, true, false, typedDraft("x"))})
            QVERIFY(noneEnabled(c) && !c.fieldEnabled && !(c.send && c.send->enabled) && !c.choicesEnabled);
        QVERIFY2(controls(asked(permission()), AgentKind::Claude, true, true).buttons.isEmpty(), "only Show in terminal is offered");
        Question q; q.id = "u"; q.kind = "poll"; q.title = "t"; q.text = "x";
        const auto unknown = controls(asked(q));
        QVERIFY(unknown.buttons.isEmpty() && !unknown.hasField);
    }

    // ---- the terminal's scrollback ----------------------------------------------------------------------

    void aQuestionIsFoundWhereItLastBegins()
    {
        const QStringList screen{"> fix the alarm", "\u23fa I changed the module. Should I apply it to dev now?", "  (that was the first time)", "",
                                 "\u23fa Both plans are clean.", "  Should I apply it to", "  dev now?", "", "> "};
        QCOMPARE(findRow("Should I apply it to dev now?", screen).value_or(-1), 5);
        // Wrapping, indentation and Markdown do not hide it.
        QCOMPARE(findRow("Both **plans** are `clean`. Should I apply it to dev now?", screen).value_or(-1), 4);
        // The CLI may print the end of a sentence another way; the beginning is enough.
        QCOMPARE(findRow("Both plans are clean. Should I apply it to [the dev account](https://example.com/x) now?", screen).value_or(-1), 4);
        QVERIFY(!findRow("Which region do you want?", screen));
        QVERIFY(!findRow("??", screen));
        QVERIFY(!findRow("Both plans", {""}));
    }

    void aLongScrollbackIsSearched()
    {
        QStringList rows;
        for (int i = 0; i < 20000; ++i) rows << QString("line %1").arg(i);
        rows[12345] = "Is this the row?";
        QElapsedTimer clock;
        clock.start();
        QCOMPARE(findRow("Is this the row?", rows).value_or(-1), 12345);
        QVERIFY(clock.elapsed() < 500);
    }

    // ---- the flow ---------------------------------------------------------------------------------------

    void anOlderCoreHasNoDropdown()
    {
        Setup t(true);
        QVERIFY(!t.c.supported());
        t.core.ask("s1", permission());
        t.open("s1");
        QVERIFY(!t.c.open());
        QVERIFY(t.c.bar().value("visible").toBool());
    }

    void onlyAWaitingAgentOpensAndAnotherOneCloses()
    {
        Setup t;
        QVERIFY(t.c.supported());
        t.core.ask("s1", permission());
        t.open("s1");
        QVERIFY(t.c.open());
        t.c.setAgent("s3");
        QVERIFY(!t.c.open());
        t.c.toggle();
        QVERIFY2(!t.c.open(), "a working agent asks nothing");
    }

    void aClickSendsTheAnswerWithTheQuestionsId()
    {
        Setup t;
        t.core.ask("s1", permission());
        t.open("s1");
        t.c.clickButton(0);
        QCOMPARE(t.core.answers.size(), 1);
        QCOMPARE(t.core.answers[0].first, QString("s1/p1"));
        QVERIFY(t.core.answers[0].second == answer::yes());
        QVERIFY2(t.terminals.typed.isEmpty(), "Claude is answered through its hook");
        QVERIFY(!t.c.open());
    }

    void textToAPermissionIsTypedAfterTheAgentIsBackAtItsPrompt()
    {
        Setup t;
        t.core.ask("s1", permission());
        t.open("s1");
        t.core.holdsPrompt = true;
        t.c.setText("use find\ninstead");
        t.c.send();
        QTest::qWait(300);
        QVERIFY2(t.terminals.typed.value("s1").isEmpty(), "not before the prompt is there");
        QVERIFY(t.c.busy("s1"));
        t.core.finishTurn("s1", "Stopped.");
        QTRY_VERIFY(!t.c.busy("s1"));
        QCOMPARE(t.terminals.typed.value("s1"), (QStringList{paste("use find\rinstead"), enter}));
        QVERIFY(t.c.draft("s1", "p1").isEmpty());
    }

    void nothingIsTypedWhenThePromptDoesNotCome()
    {
        Setup t;
        t.core.ask("s1", permission());
        t.open("s1");
        t.c.setPromptLimit(200);
        t.core.holdsPrompt = true;
        QSignalSpy failed(&t.c, &QuestionsController::failed);
        t.c.setText("use find");
        t.c.send();
        QTRY_VERIFY(!t.c.busy("s1"));
        QVERIFY(t.terminals.typed.value("s1").isEmpty());
        // The agent counts as working by now, so there is no dropdown to say it in.
        QCOMPARE(failed.count(), 1);
        QVERIFY(failed[0][1].toString().contains("The text was not sent"));
        QVERIFY(t.c.notice().contains("The text was not sent"));
        t.core.finishTurn("s1", "Stopped.");
        QVERIFY2(t.c.draft("s1", "finished").text == "use find", "what was typed is not lost");
        QCOMPARE(t.c.phase("s1", "finished"), QString("failed"));
    }

    /// Enter in a dialog that opened meanwhile would accept it.
    void textIsNotTypedIntoAnotherQuestion()
    {
        Setup t;
        t.core.ask("s1", permission());
        t.open("s1");
        t.c.setEnterDelay(200);
        t.terminals.onType = [&] {
            t.terminals.onType = nullptr;
            t.core.ask("s1", permission("p2"));
        };
        t.c.setText("go on");
        t.c.send();
        QTRY_VERIFY(!t.c.busy("s1"));
        QCOMPARE(t.terminals.typed.value("s1"), QStringList{paste("go on")});
    }

    void nothingIsTypedIntoAnotherTerminal()
    {
        Setup t;
        t.core.ask("s1", message());
        t.open("s1");
        t.terminals.onType = [&] { t.terminals.here["s1"] = 9; }; // replaced
        QSignalSpy failed(&t.c, &QuestionsController::failed);
        t.c.setText("yes please");
        t.c.send();
        QTRY_VERIFY(!t.c.busy("s1"));
        QCOMPARE(t.terminals.typed.value("s1"), QStringList{paste("yes please")});
        QVERIFY(t.terminals.typed.value("s2").isEmpty());
        QCOMPARE(failed.count(), 1);
    }

    /// The owner looks at another agent while the steps run: they still go to the agent that was asked.
    void switchingAgentsDoesNotMoveTheTyping()
    {
        Setup t;
        t.core.ask("s1", message());
        t.open("s1");
        t.terminals.onType = [&] { t.c.setAgent("s2"); };
        t.c.setText("fine");
        t.c.send();
        QTRY_VERIFY(!t.c.busy("s1"));
        QCOMPARE(t.terminals.typed.value("s1"), (QStringList{paste("fine"), enter}));
        QVERIFY(t.terminals.typed.value("s2").isEmpty());
    }

    void codexIsAnsweredWithItsOwnKeys()
    {
        Setup t;
        Session codex = t.core.sessions.value("s2");
        codex.agent = AgentKind::Codex;
        t.core.set(codex);
        t.core.ask("s2", permission());
        t.open("s2");
        t.c.clickButton(0);
        QTRY_VERIFY(!t.c.busy("s2"));
        QCOMPARE(t.terminals.typed.value("s2"), QStringList{"y"});
    }

    void anAnswerThatIsTooLateIsNotAppliedToTheNextQuestion()
    {
        Setup t;
        t.core.ask("s1", permission());
        t.open("s1");
        t.core.failure = {{error_code::QuestionGone, "that question is not open any more"}};
        QSignalSpy failed(&t.c, &QuestionsController::failed);
        t.c.clickButton(0);
        QVERIFY(t.terminals.typed.isEmpty());
        QVERIFY(!t.c.open());
        QVERIFY(failed.count() == 1 && failed[0][1].toString().contains("already"));
    }

    void withoutAWaitingHookOnlyTheTerminalIsOffered()
    {
        Setup t;
        t.core.ask("s1", permission());
        t.open("s1");
        t.core.failure = {{error_code::NoHook, "no hook is waiting"}};
        t.c.clickButton(0);
        QCOMPARE(t.c.phase("s1", "p1"), QString("terminalOnly"));
        QVERIFY(t.c.open());
        QVERIFY(t.c.controls().value("buttons").toList().isEmpty());
        QCOMPARE(t.c.controls().value("noteKind").toString(), QString("terminalOnly"));
    }

    void aRefusedAnswerCanBeSentAgain()
    {
        Setup t;
        t.core.ask("s1", permission());
        t.open("s1");
        t.core.failure = {{error_code::InvalidParams, "the answer does not fit"}};
        t.c.clickButton(0);
        QCOMPARE(t.c.phase("s1", "p1"), QString("failed"));
        QCOMPARE(t.c.phaseSentence("s1", "p1"), QString("The answer was not sent: the answer does not fit"));
        QVERIFY(!t.c.busy("s1"));
        QVERIFY(t.c.open());
    }

    static Question numbered(const QString &id, int position, int count)
    {
        Question q = permission(id);
        q.position = position;
        q.count = count;
        return q;
    }

    void anAnswerFromTheDropdownShowsTheNextQuestionAndTheLastOneCloses()
    {
        Setup t;
        t.core.ask("s1", numbered("p1", 1, 3), {numbered("p2", 2, 3), numbered("p3", 3, 3)});
        t.open("s1");
        t.c.clickButton(1);
        QVERIFY(t.c.open());
        QCOMPARE(t.c.ask("s1")->place, QString("2 of 3"));
        QCOMPARE(t.c.phase("s1", "p2"), QString("ready"));
        QTest::qWait(60);
        t.c.clickButton(1);
        QVERIFY(t.c.open());
        QTest::qWait(60);
        t.c.clickButton(1);
        QVERIFY2(!t.c.open(), "nothing else waits");
        QCOMPARE(t.core.answers.size(), 3);
    }

    /// A double click or a held Return must not answer the question that just came.
    void theNextQuestionTakesNoAnswerAtOnce()
    {
        Setup t;
        t.c.setSettleDelay(300);
        t.core.ask("s1", numbered("p1", 1, 2), {numbered("p2", 2, 2)});
        t.open("s1");
        t.c.clickButton(0); // the first one needs no wait
        t.c.clickButton(0);
        QCOMPARE(t.core.answers.size(), 1);
        for (const auto &b : t.c.controls().value("buttons").toList()) QVERIFY(!b.toMap().value("enabled").toBool());
        QVERIFY(!t.c.controls().value("fieldEnabled").toBool());
        QVERIFY(!t.c.controls().value("sendEnabled").toBool());
        QTRY_VERIFY(t.c.controls().value("fieldEnabled").toBool());
        t.c.clickButton(0);
        QCOMPARE(t.core.answers.size(), 2);
    }

    void nothingTypedOrPickedCarriesOverToTheNextQuestion()
    {
        Setup t;
        Question first = twoChoices(), second = twoChoices();
        second.id = "q5";
        t.core.ask("s1", first, {second});
        t.open("s1");
        t.c.pickOption(0, 0);
        t.c.pickOption(1, 1);
        t.c.setOwn(1, "dashboards");
        t.c.send();
        QVERIFY(t.c.open());
        QVERIFY(!t.c.picked(0, "eu-west-1") && !t.c.picked(1, "Backups"));
        QCOMPARE(t.c.draftOwn(1), QString());

        t.core.ask("s2", permission(), {permission("p2")});
        t.open("s2");
        t.core.holdsPrompt = true;
        t.c.setText("use find");
        t.c.send();
        QVERIFY(t.c.open());
        QCOMPARE(t.c.draftText(), QString());
        QTRY_VERIFY(!t.c.busy("s2"));
        // The text could not be typed over the next dialog; it is not put into that question's field either.
        QVERIFY(t.c.phaseSentence("s2", "p2").contains("The text was not sent"));
        QCOMPARE(t.c.draftText(), QString());
        QCOMPARE(t.c.draft("s2", "finished").text, QString("use find")); // it waits for the finished turn
    }

    void aQuestionThatComesAfterTheDropdownClosedDoesNotOpenIt()
    {
        Setup t;
        t.core.ask("s1", permission());
        t.open("s1");
        t.c.clickButton(0);
        QVERIFY(!t.c.open());
        t.core.ask("s1", permission("p2"));
        QVERIFY(!t.c.open());
    }

    void aQuestionAnsweredSomewhereElseClosesTheDropdown()
    {
        Setup t;
        t.core.ask("s1", numbered("p1", 1, 2));
        t.open("s1");
        t.core.ask("s1", numbered("p2", 2, 2)); // answered in the terminal
        QVERIFY(!t.c.open());
    }

    void aFailureReadInTheDropdownDoesNotFollowToTheNextQuestion()
    {
        Setup t;
        t.core.ask("s1", permission());
        t.open("s1");
        t.core.failure = {{-32603, "Core is not connected"}};
        t.c.clickButton(0);
        QVERIFY2(t.c.open(), "it is shown where the click was");
        t.core.ask("s1", message()); // the question goes, as when Core starts again
        QCOMPARE(t.c.phase("s1", "m1"), QString("ready"));
    }

    void whatWasTypedStaysWithItsQuestion()
    {
        Setup t;
        t.core.ask("s1", permission());
        t.open("s1");
        t.c.setText("half a sentence");
        t.c.close();
        t.c.setAgent("s2");
        t.c.setAgent("s1");
        QCOMPARE(t.c.draftText(), QString("half a sentence"));
        QVERIFY(t.c.draft("s1", "p2").text.isEmpty() && t.c.draft("s2", "p1").text.isEmpty());
    }

    void aFinishedTurnTakesTheNextMessage()
    {
        Setup t;
        t.core.finishTurn("s1", "All done.");
        QCOMPARE(t.c.ask("s1")->text, QString("All done."));
        t.open("s1");
        t.c.setText("now the tests");
        t.c.send();
        QTRY_VERIFY(!t.c.busy("s1"));
        QCOMPARE(t.core.answers[0].first, QString("s1/"));
        QCOMPARE(t.terminals.typed.value("s1"), (QStringList{paste("now the tests"), enter}));
        QCOMPARE(t.c.phase("s1", "finished"), QString("ready"));
    }

    void aKeyInTheTerminalEndsOnlyADialogCoreCannotSee()
    {
        for (const QString kind : {"permission", "plan", "choice", "message"}) {
            Setup t;
            Question q; q.id = "k"; q.kind = kind; q.title = "t"; q.text = "x";
            t.core.ask("s1", q);
            t.core.failure.reset();
            t.c.ownerAnsweredInTerminal("s1");
            t.c.ownerAnsweredInTerminal("s1");
            const bool expected = kind == "permission" || kind == "plan";
            QCOMPARE(t.core.answers.size(), expected ? 1 : 0);
            if (expected) QVERIFY(t.core.answers[0].second == answer::inTerminal());
        }
    }

    // ---- before a key is typed (Codex) ------------------------------------------------------------------

    void aDialogIsSeenOnlyInTheLastLinesOfTheScreen()
    {
        QVERIFY(showsDialog(codexDialog, "esc to cancel", "ls -la"));
        QVERIFY(showsDialog({"Press enter to confirm or ESC to", "  cancel  "}, "esc to cancel"));
        QVERIFY2(showsDialog({"esc to cancel", "", "a", "", "b", "c", "d", "", ""}, "esc to cancel"), "empty lines do not count");
        QVERIFY(!showsDialog({"esc to cancel", "a", "b", "c", "d", "e"}, "esc to cancel"));
        QVERIFY(!showsDialog({}, "esc to cancel"));
        QVERIFY(!showsDialog(codexDialog, ""));
    }

    static QStringList dialogOf(const QStringList &command)
    {
        return QStringList{"  Would you like to run the following command?", ""} + command + QStringList{"", "  Press enter to confirm or esc to cancel"};
    }

    void theCommandInTheDialogIsTheQuestionsOwn_data()
    {
        QTest::addColumn<QStringList>("command");
        QTest::addColumn<QString>("dialogCommand");
        QTest::addColumn<bool>("fits");
        QTest::newRow("its own") << QStringList{"  $ ls -la"} << "ls -la" << true;
        QTest::newRow("another") << QStringList{"  $ rm -r build"} << "ls -la" << false;
        QTest::newRow("cut short") << QStringList{"  $ aws s3 sync ./build/site s3://acme-st\u2026"} << "aws s3 sync ./build/site s3://acme-static.example.com --delete" << false;
        const QString longer = "echo " + QString("abcdefghij").repeated(20);
        QTest::newRow("its first 120 characters") << QStringList{"  $ " + longer.left(90), "    " + longer.mid(90, 50)} << longer << true;
        QTest::newRow("longer on the screen") << QStringList{"  $ rm -rf build/cache"} << "rm -rf build" << false;
        QTest::newRow("shorter on the screen") << QStringList{"  $ rm -rf build"} << "rm -rf build/cache" << false;
        QTest::newRow("its own only further up") << QStringList{"  $ ls -la", "  total 0", "  $ rm -r build"} << "ls -la" << false;
        QTest::newRow("wrapped") << QStringList{"  $ aws s3 sync ./build/site s3://acme-", "    static.example.com --delete"} << "aws s3 sync ./build/site s3://acme-static.example.com --delete" << true;
        QTest::newRow("several lines") << QStringList{"  $ set -e", "    make clean", "    make"} << "set -e" << true;
        QTest::newRow("several lines of another") << QStringList{"  $ set -x", "    make"} << "set -e" << false;
        QTest::newRow("one of two") << QStringList{"  $ cat notes", "  $ ls -la"} << "ls -la" << true;
        QTest::newRow("no command line") << QStringList{"  envs/dev/eks.tf (+2 -1)"} << "ls -la" << false;
        QTest::newRow("another directory") << QStringList{"  $ ./tmp/clean"} << "/tmp/clean" << false;
        QTest::newRow("its own directory") << QStringList{"  $ ./tmp/clean"} << "./tmp/clean" << true;
        QTest::newRow("another flag sign") << QStringList{"  $ ls -la"} << "ls +la" << false;
        QTest::newRow("an edit while a command's dialog is up") << QStringList{"  $ rm -r build"} << "" << false;
        QTest::newRow("a command without words") << QStringList{"  $ :"} << "ls -la" << false;
    }
    void theCommandInTheDialogIsTheQuestionsOwn()
    {
        QFETCH(QStringList, command);
        QFETCH(QString, dialogCommand);
        QFETCH(bool, fits);
        QCOMPARE(showsDialog(dialogOf(command), "esc to cancel", dialogCommand), fits);
    }

    static QStringList editDialog()
    {
        return {"  $ rm -r build", "  removed", "", "  Would you like to make the following edits?", "",
                "  envs/dev/eks.tf (+2 -1)", "", "  Press enter to confirm or esc to cancel"};
    }

    void theHeaderSaysWhichDialogIsUp()
    {
        const QString edit = "  Would you like to make the following edits?", run = "  Would you like to run the following command?";
        const QString confirm = "  Press enter to confirm or esc to cancel";
        // A command's question while an edit's dialog is up, also with the same command further up.
        QVERIFY(!showsDialog({run, "  $ ls -la", "  done", edit, "  a.tf (+1 -1)", confirm}, "esc to cancel", "ls -la"));
        QVERIFY(!showsDialog({"  $ ls -la", edit, "  a.tf (+1 -1)", confirm}, "esc to cancel", "ls -la"));
        // An older line of the same command above the header of another one.
        QVERIFY(!showsDialog({"  $ ls -la", run, "  Reason: look around", confirm}, "esc to cancel", "ls -la"));
        // An edit's question while a command's dialog is up, and the other way round after an old command.
        QVERIFY(!showsDialog({edit, "  a.tf", run, "  $ ls -la", confirm}, "esc to cancel", ""));
        QVERIFY(showsDialog({run, "  $ ls -la", "  done", edit, "  a.tf (+1 -1)", confirm}, "esc to cancel", ""));
        // A long command pushed the header and its "$ " line off the screen.
        QVERIFY(showsDialog({"    --include=build --delete", "    --exclude=cache", confirm}, "esc to cancel", "aws s3 sync . s3://acme"));
        // A header that a narrow terminal wrapped.
        QVERIFY(showsDialog({"  Would you like to run the following", "  command?", "  $ ls -la", confirm}, "esc to cancel", "ls -la"));
    }

    /// Its detail is a path, and Core names no command for it.
    void anEditIsAnsweredWhileAnOldCommandLineShows()
    {
        Setup t;
        t.terminals.screens["s2"] = editDialog();
        Question edit = codexPermission();
        edit.detail = "/home/sam/infra/envs/dev/eks.tf";
        edit.dialogCommand.clear();
        askCodex(t, edit);
        t.c.clickButton(0);
        QCOMPARE(t.core.answers.size(), 1);
    }

    // ---- an answer belongs to the question that was on screen ------------------------------------------

    void aClickForAQuestionThatIsGoneSendsNothing()
    {
        Setup t;
        t.core.ask("s1", permission("p1"));
        t.open("s1");
        const QString clicked = t.c.card().value("key").toString();
        QVERIFY(!clicked.isEmpty());
        // Another one takes its place between the click and the call.
        t.core.ask("s1", permission("p2"));
        t.open("s1");
        t.c.setText("use find");
        t.c.clickButton(0, clicked);
        t.c.send(clicked);
        t.core.ask("s1", oneChoice());
        t.c.pickOption(0, 0, clicked);
        QVERIFY(t.core.answers.isEmpty());
        t.c.pickOption(0, 0, t.c.card().value("key").toString());
        QCOMPARE(t.core.answers.size(), 1);
    }

    void aQuestionThatChangedDuringTheWaitGetsNothing()
    {
        Setup t;
        askCodex(t);
        t.c.clickButton(0);
        // The session has changed already; the event for it is still to come.
        t.core.sessions["s2"].question = codexPermission("p2");
        t.terminals.screens["s2"] = codexDialog;
        QTRY_VERIFY(!t.c.busy("s2"));
        QVERIFY(t.core.answers.isEmpty() && t.terminals.typed.isEmpty());
        QCOMPARE(t.c.notice(), QString());
        QCOMPARE(t.c.controls().value("note").toString(), QString("The answer was not sent: the agent asks something else now."));
    }

    void anAnswerThatMayHaveArrivedIsSaidToBeUnknown()
    {
        {
            Setup t;
            t.c.setAnswerLimit(50);
            t.core.ask("s1", message());
            t.open("s1");
            t.c.setText("apply it");
            t.core.silent = true;
            t.c.send();
            QTRY_VERIFY(!t.c.busy("s1"));
            const QString sentence = "Switchyard Core did not answer in time. It is not known whether the answer arrived.";
            QCOMPARE(t.c.phaseSentence("s1", "m1"), sentence);
            QCOMPARE(t.c.draftText(), QString("apply it"));
            // What comes after that types nothing.
            RpcResult late;
            late.ok = true;
            late.result = QJsonObject{{"type", QJsonArray{QJsonObject{{"key", "enter"}}}}};
            t.core.held.takeFirst()(late);
            QVERIFY(t.terminals.typed.isEmpty());
            QCOMPARE(t.c.phaseSentence("s1", "m1"), sentence);
        }
        {
            Setup t;
            t.core.ask("s1", permission("p1"));
            t.open("s1");
            t.core.lost = true;
            t.c.clickButton(0);
            QCOMPARE(t.c.phaseSentence("s1", "p1"),
                     QString("The connection to Switchyard Core was lost. It is not known whether the answer arrived."));
        }
    }

    /// Core took an answer, could not hand it out and asks again under the same id.
    void aQuestionThatComesBackCanBeAnsweredAgain()
    {
        {
            Setup t;
            t.c.setEnterDelay(300);
            t.core.ask("s1", message());
            t.open("s1");
            t.c.setText("apply it");
            t.c.send();
            QVERIFY(t.c.busy("s1"));
            t.core.ask("s1", message()); // back before the typing has ended
            QTRY_VERIFY(!t.c.busy("s1"));
            QCOMPARE(t.c.phase("s1", "m1"), QString("ready"));
        }
        {
            Setup t;
            t.core.ask("s1", permission("p1"));
            t.c.ownerAnsweredInTerminal("s1");
            t.core.ask("s1", permission("p1"));
            t.c.ownerAnsweredInTerminal("s1");
            QCOMPARE(t.core.answers.size(), 2);
        }
    }

    /// The dropdown the owner closed stays closed: the bar says that something was not sent.
    void aFailureDoesNotOpenTheDropdownAgain()
    {
        Setup t;
        t.core.ask("s1", message());
        t.open("s1");
        t.c.setText("apply it");
        t.core.silent = true;
        t.c.send();
        t.c.close();
        t.core.silent = false;
        RpcResult refused;
        refused.errorCode = error_code::Internal;
        refused.errorMessage = "boom";
        t.core.held.takeFirst()(refused);
        QVERIFY(!t.c.open());
        QCOMPARE(t.c.bar().value("title").toString(), QString("The answer was not sent"));
        t.c.toggle();
        QCOMPARE(t.c.controls().value("note").toString(), QString("The answer was not sent: boom"));
        QCOMPARE(t.c.draftText(), QString("apply it"));
        t.c.close();
        QCOMPARE(t.c.bar().value("title").toString(), QString("Should I apply it?"));
    }

    void aFailedReportOfAKeyInTheTerminalIsTriedAgain()
    {
        Setup t;
        t.core.ask("s1", permission("p1"));
        t.core.failure = {error_code::Internal, "boom"};
        t.c.ownerAnsweredInTerminal("s1");
        t.c.ownerAnsweredInTerminal("s1");
        QCOMPARE(t.core.answers.size(), 1);
    }

    void whatBelongsToASessionThatIsGoneIsForgotten()
    {
        Setup t;
        for (const QString id : {"s1", "s2"}) {
            t.core.ask(id, message());
            t.open(id);
            t.c.setText("half");
        }
        t.c.keepOnly({"s2"}); // the list after a reconnect
        QVERIFY(t.c.draft("s1", "m1").isEmpty());
        QVERIFY(!t.c.draft("s2", "m1").isEmpty());
    }

    void theWaitForThePromptIsOnTheSameClock()
    {
        Setup t;
        qint64 now = 1000;
        t.c.setClock([&] { return now; });
        t.c.setPromptLimit(60000);
        t.core.holdsPrompt = true;
        t.core.ask("s1", permission("p1"), {permission("p2")});
        t.open("s1");
        t.c.setText("use find");
        t.c.send();
        QTest::qWait(150);
        QVERIFY(t.c.busy("s1"));
        now += 61000;
        QTRY_VERIFY_WITH_TIMEOUT(!t.c.busy("s1"), 2000);
    }

    void theAskedPlaceIsReadFromTheBottom()
    {
        QStringList rows;
        for (int i = 0; i < 10000; ++i) rows << QString("line %1 of the output").arg(i);
        rows[9700] = "Should I apply it to the dev account?";
        rows[30] = "Which region should it be in?";
        rows[7999] = "Is the name of the";
        rows[8000] = "cluster right?";
        QList<QPair<int, int>> read;
        auto range = [&](int first, int end) { read << qMakePair(first, end); return rows.mid(first, end - first); };
        QCOMPARE(findRowFromBottom("Should I apply it to the dev account?", int(rows.size()), range, 1000), std::optional<int>(9700));
        QCOMPARE(read.size(), 1);
        QCOMPARE(read[0], qMakePair(9000, 10000));
        QCOMPARE(findRowFromBottom("Is the name of the cluster right?", int(rows.size()), range, 1000), std::optional<int>(7999));
        QCOMPARE(findRowFromBottom("Which region should it be in?", int(rows.size()), range, 1000), std::optional<int>(30));
        QCOMPARE(findRowFromBottom("nothing that was ever printed here", int(rows.size()), range, 1000), std::optional<int>());
        QCOMPARE(findRowFromBottom("abc", int(rows.size()), range, 1000), std::optional<int>());
    }

    void theDraftsOfAnEndedSessionAreDropped()
    {
        Setup t;
        for (const QString id : {"s1", "s2", "s3"}) {
            t.core.ask(id, message());
            t.open(id);
            t.c.setText("half");
        }
        Session s = t.core.sessions.value("s1");
        s.state = SessionState::Done;
        t.core.set(s);
        s = t.core.sessions.value("s2");
        s.state = SessionState::Failed;
        t.core.set(s);
        t.c.forget("s3"); // removed
        for (const QString id : {"s1", "s2", "s3"}) QVERIFY2(t.c.draft(id, "m1").isEmpty(), qPrintable(id));
    }

    void anotherCommandsDialogIsNotAnswered()
    {
        Setup t;
        qint64 now = 1000;
        t.c.setClock([&] { return now; });
        t.terminals.screens["s2"] = dialogOf({"  $ rm -r build"});
        askCodex(t);
        t.c.clickButton(0);
        QTest::qWait(150);
        QVERIFY(t.core.answers.isEmpty());
        now += 15000;
        QTRY_VERIFY(!t.c.busy("s2"));
        QVERIFY(t.core.answers.isEmpty() && t.terminals.typed.isEmpty());
        QCOMPARE(t.c.phaseSentence("s2", "p1"), QString("The question has not appeared in the terminal yet. Nothing was sent."));
    }

    void theRightDialogFollowsAfterAMoment()
    {
        Setup t;
        t.terminals.screens["s2"] = dialogOf({"  $ rm -r build"});
        askCodex(t);
        t.c.clickButton(0);
        QTest::qWait(150);
        QVERIFY(t.core.answers.isEmpty());
        t.terminals.screens["s2"] = codexDialog;
        QTRY_COMPARE(t.core.answers.size(), 1);
    }

    void theOwnersKeyInAnotherQuestionsDialogEndsNothing()
    {
        Setup t;
        t.terminals.screens["s2"] = dialogOf({"  $ rm -r build"});
        askCodex(t);
        t.c.ownerAnsweredInTerminal("s2");
        QVERIFY(t.core.answers.isEmpty());
        t.terminals.screens["s2"] = codexDialog;
        t.c.ownerAnsweredInTerminal("s2");
        QCOMPARE(t.core.answers.size(), 1);
    }

    void aDialogThatIsThereIsAnsweredAtOnce()
    {
        Setup t;
        t.terminals.screens["s2"] = codexDialog;
        askCodex(t);
        t.c.clickButton(0);
        QCOMPARE(t.core.answers.size(), 1);
        QTRY_COMPARE(t.terminals.typed.value("s2"), QStringList{"y"});
    }

    void theAnswerWaitsForTheDialog()
    {
        Setup t;
        qint64 now = 1000;
        t.c.setClock([&] { return now; });
        t.terminals.screens["s2"] = {"> list the files", "  Running hooks"};
        askCodex(t);
        t.c.clickButton(0);
        now += 9000;
        QTest::qWait(150);
        QVERIFY2(t.core.answers.isEmpty(), "a key before the dialog is lost");
        QVERIFY(t.c.busy("s2"));
        QCOMPARE(t.c.controls().value("note").toString(), QString("Sending\u2026"));
        t.terminals.screens["s2"] = {"  Press enter to confirm or esc to", "  cancel"};
        QTRY_COMPARE(t.core.answers.size(), 1);
        QTRY_COMPARE(t.terminals.typed.value("s2"), QStringList{"y"});
    }

    void aDialogThatNeverComesSendsNothing()
    {
        Setup t;
        qint64 now = 1000;
        t.c.setClock([&] { return now; });
        askCodex(t);
        t.c.setText("use find");
        t.c.send();
        now += 14900;
        QTest::qWait(150);
        QVERIFY(t.c.busy("s2"));
        now += 100;
        QTRY_VERIFY(!t.c.busy("s2"));
        QVERIFY(t.core.answers.isEmpty() && t.terminals.typed.isEmpty());
        QCOMPARE(t.c.phaseSentence("s2", "p1"), QString("The question has not appeared in the terminal yet. Nothing was sent."));
        QCOMPARE(t.c.draftText(), QString("use find"));
        QVERIFY(t.c.open());
        QVERIFY2(t.c.controls().value("sendEnabled").toBool(), "it can be tried again");
    }

    void theDialogFurtherUpDoesNotCount()
    {
        Setup t;
        t.terminals.screens["s2"] = codexDialog + QStringList{"> done", "  a", "  b", "  c", "  d"};
        askCodex(t);
        t.c.clickButton(0);
        QTest::qWait(150);
        QVERIFY(t.core.answers.isEmpty());
    }

    void nothingIsSentWhenTheQuestionEndsOrTheOwnerLeaves()
    {
        {
            Setup t;
            askCodex(t, codexPermission(), {});
            t.c.clickButton(0);
            t.core.ask("s2", codexPermission("p2")); // the first one was answered in the terminal
            t.terminals.screens["s2"] = codexDialog;
            QTest::qWait(150);
            QVERIFY(t.core.answers.isEmpty() && t.terminals.typed.isEmpty());
            QVERIFY(!t.c.busy("s2"));
            QVERIFY2(!t.c.open(), "it did not end here");
        }
        {
            Setup t;
            askCodex(t);
            t.c.clickButton(0);
            t.c.setAgent("s1");
            t.c.setAgent("s2");
            t.terminals.screens["s2"] = codexDialog;
            QTest::qWait(150);
            QVERIFY(t.core.answers.isEmpty() && t.terminals.typed.isEmpty());
            QVERIFY(!t.c.busy("s2"));
            QCOMPARE(t.c.phase("s2", "p1"), QString("ready"));
        }
    }

    void theOwnersKeyCountsOnlyWhileTheDialogIsUp()
    {
        Setup t;
        askCodex(t);
        t.c.ownerAnsweredInTerminal("s2");
        QVERIFY(t.core.answers.isEmpty());
        t.terminals.screens["s2"] = codexDialog;
        t.c.ownerAnsweredInTerminal("s2");
        QCOMPARE(t.core.answers.size(), 1);
        QVERIFY(t.core.answers[0].second == answer::inTerminal());
    }

    void theNextCodexQuestionWaitsForItsDialogToo()
    {
        Setup t;
        t.terminals.screens["s2"] = codexDialog;
        askCodex(t, codexPermission(), {codexPermission("p2")});
        t.terminals.onType = [&] { t.terminals.screens["s2"] = {"> ran it"}; };
        t.c.clickButton(0);
        QVERIFY(t.c.open());
        QTRY_VERIFY(!t.c.busy("s2"));
        QTest::qWait(60);
        t.c.clickButton(0);
        QTest::qWait(150);
        QCOMPARE(t.core.answers.size(), 1);
        t.terminals.screens["s2"] = codexDialog;
        QTRY_COMPARE(t.core.answers.size(), 2);
    }

    void claudeIsAnsweredWithoutWaiting()
    {
        Setup t;
        t.core.ask("s1", permission());
        t.open("s1");
        t.c.clickButton(0);
        QCOMPARE(t.core.answers.size(), 1);
    }

    void showInTerminalLooksForTheMessagesQuestion()
    {
        Setup t;
        t.core.ask("s1", message());
        t.open("s1");
        t.c.showInTerminal();
        QVERIFY(!t.c.open());
        t.core.ask("s2", permission());
        t.open("s2");
        t.c.showInTerminal();
        QCOMPARE(t.terminals.shown, (QStringList{"s1:Should I apply it?", "s2:"}));
    }

    void thePageListsWhatIsOpenOldestFirstAndAnswersThroughTheSamePath()
    {
        Setup t;
        const QDateTime now = QDateTime::currentDateTimeUtc();
        QuestionsPage page(t.c, [&] { return t.core.sessions.values(); }, [](const Session &s) { return QVariantMap{{"name", s.name}}; });
        QObject::connect(&t.c, &QuestionsController::changed, &page, &QuestionsPage::refresh);
        auto at = [&](Question q, int age) { q.askedAt = now.addSecs(-age); return q; };
        auto open = [&] { return page.current().value("agentId").toString(); };
        auto lines = [&] { QStringList out; for (const auto &l : page.lines()) out << l.toMap().value("agentId").toString(); return out; };
        auto titles = [&] { QStringList out; for (const auto &b : page.buttons()) out << b.toMap().value("title").toString() + ":" + b.toMap().value("hint").toString(); return out; };
        t.core.ask("s1", at(permission("p1"), 10));
        t.core.ask("s2", at(plan(), 60));
        t.core.finishTurn("s3", "Done.");
        page.refresh();
        QCOMPARE(page.count(), 2);
        QCOMPARE(open(), QString("s2"));
        QCOMPARE(lines(), QStringList{"s1"});
        QCOMPARE(page.finished(), QStringList{"s3"});
        QCOMPARE(titles(), QStringList({"Yes, auto mode:", "Yes, ask me about edits:Y", "No:N"}));
        const QString stale = page.card().value("key").toString();

        // Skipped: to the end, nothing sent.
        page.skip();
        QCOMPARE(open(), QString("s1"));
        QCOMPARE(lines(), QStringList{"s2"});
        QVERIFY(t.core.answers.isEmpty());
        page.press(true, stale); // pressed for the question that was there before
        QVERIFY(t.core.answers.isEmpty());

        page.press(true, page.card().value("key").toString());
        QCOMPARE(t.core.answers.size(), 1);
        QCOMPARE(t.core.answers[0].first, QString("s1/p1"));
        page.refresh(); // the app does it when a session changes
        QCOMPARE(open(), QString("s2"));
        page.press(false);
        QCOMPARE(t.core.answers[1].first, QString("s2/q2"));
        QVERIFY(t.core.answers[1].second.contains("no"));
        page.refresh();
        QCOMPARE(page.count(), 0);
        QVERIFY(page.current().isEmpty());

        // A line says what it is about.
        t.core.ask("s1", at(permission("p5"), 1));
        t.core.ask("s2", at(oneChoice(), 9));
        t.core.ask("s3", at(permission("p6"), 5));
        page.refresh();
        QStringList about;
        for (const auto &l : page.lines()) about << l.toMap().value("title").toString();
        about << page.card().value("title").toString();
        QVERIFY2(about.contains("Wants to run a command: ls -la"), qPrintable(about.join(" | ")));
        page.openLine("s3");
        about.clear();
        for (const auto &l : page.lines()) about << l.toMap().value("title").toString();
        QVERIFY2(about.contains("Which database?"), qPrintable(about.join(" | ")));

        // The open card shows the command itself, so its heading does not repeat it.
        page.openLine("s1");
        QCOMPARE(page.current().value("title").toString(), QString("Wants to run a command"));

        // Claude's hook takes a yes without the terminal here; a typed text does not go.
        t.terminals.here.remove("s1");
        page.openLine("s1");
        QVERIFY(!page.openOnly());
        QVERIFY(page.controls().value("buttons").toList().first().toMap().value("enabled").toBool());
        QVERIFY(!page.controls().value("fieldEnabled").toBool());

        // What only a terminal takes: "Open agent", and no key answers.
        t.core.ask("s1", at(message("m9"), 1));
        page.refresh();
        page.openLine("s1");
        QVERIFY(page.openOnly());
        QVERIFY(page.buttons().isEmpty());
        page.press(true);
        QCOMPARE(t.core.answers.size(), 2);
    }

    void aPartialPermissionTakesNoYesFromTheKeys()
    {
        Setup t;
        QuestionsPage page(t.c, [&] { return t.core.sessions.values(); }, [](const Session &s) { return QVariantMap{{"name", s.name}}; });
        QObject::connect(&t.c, &QuestionsController::changed, &page, &QuestionsPage::refresh);
        Question partial = permission("p1");
        partial.incomplete = true;
        partial.yesNo = false;
        t.core.ask("s1", partial);
        page.refresh();
        QCOMPARE(int(page.buttons().size()), 1);
        QCOMPARE(page.buttons()[0].toMap().value("title").toString(), QString("No"));
        page.press(true);
        QVERIFY(t.core.answers.isEmpty());
        page.press(false);
        QCOMPARE(t.core.answers.size(), 1);
        QVERIFY(t.core.answers[0].second.contains("no"));
    }

    void everyAgentThatWaitsIsOnThePageAndOneWithoutAQuestionOnlyOpens()
    {
        Setup t;
        QuestionsPage page(t.c, [&] { return t.core.sessions.values(); }, [](const Session &s) { return QVariantMap{{"name", s.name}}; });
        QObject::connect(&t.c, &QuestionsController::changed, &page, &QuestionsPage::refresh);
        Session stopped = t.core.sessions.value("s1");
        stopped.state = SessionState::WaitingOnMe;
        stopped.waitingReason = WaitingReason::Interrupted;
        t.core.set(stopped);
        t.core.finishTurn("s3", "Done.");
        page.refresh();
        QCOMPARE(page.count(), 1);
        QVERIFY(page.current().isEmpty()); // no card: there is nothing to answer
        QCOMPARE(page.lines().size(), 1);
        QCOMPARE(page.lines().first().toMap().value("agentId").toString(), QString("s1"));
        QVERIFY(page.lines().first().toMap().value("openOnly").toBool());

        // A question asked later is the open one; the other stays a line.
        t.core.ask("s2", permission());
        page.refresh();
        QCOMPARE(page.count(), 2);
        QCOMPARE(page.current().value("agentId").toString(), QString("s2"));
        QCOMPARE(page.lines().size(), 1);
        page.openLine("s1");
        QCOMPARE(page.current().value("agentId").toString(), QString("s2"));
    }

    void digitsPickOptionsOfAChoice()
    {
        Setup t;
        QuestionsPage page(t.c, [&] { return t.core.sessions.values(); }, [](const Session &) { return QVariantMap{}; });
        QObject::connect(&t.c, &QuestionsController::changed, &page, &QuestionsPage::refresh);
        t.core.ask("s1", twoChoices());
        page.refresh();
        page.pick(1);
        page.pick(2);
        QVERIFY(t.core.answers.isEmpty());
        QVERIFY(page.controls().value("sendEnabled").toBool());
        t.c.sendFor("s1", page.card().value("key").toString());
        const auto chosen = t.core.answers.value(0).second.value("choices").toObject();
        QCOMPARE(chosen.value("Which region?").toString(), QString("us-east-1"));
        QCOMPARE(chosen.value("What to add?").toString(), QString("Logs"));
    }


    void aNotificationOfAPartialPermissionHasNoYes()
    {
        Question partial = permission();
        partial.incomplete = true;
        partial.yesNo = true;
        const NoticePlan plan = noticePlan(waitingSession(partial), "p1", "body", true);
        QStringList labels;
        for (const auto &b : plan.buttons) labels << b.label;
        QVERIFY(labels.contains("No"));
        QVERIFY(!labels.contains("Yes"));
        QVERIFY(plan.body.contains("Answer Yes in the terminal."));
    }

    void aNotificationOfAPermissionThatIsNotBriefHasNoYes()
    {
        Question wide = permission();
        wide.detail = QString(300, QChar('x'));
        wide.brief = false;
        const NoticePlan plan = noticePlan(waitingSession(wide), "p1", "body", true);
        QStringList labels;
        for (const auto &b : plan.buttons) labels << b.label;
        QCOMPARE(labels, (QStringList{"No", "Open"}));
        QVERIFY(!plan.reply);
        QVERIFY(plan.body.endsWith("\nOpen Switchyard to answer Yes."));
    }

    void aNotificationOffersWhatTheQuestionCanBeAnsweredWith()
    {
        auto labels = [](const NoticePlan &p) { QStringList out; for (const auto &b : p.buttons) out << b.label; return out; };
        auto plan = [&](const Question &q, bool canType = true, const QString &id = {}) {
            return noticePlan(waitingSession(q), id.isEmpty() ? q.id : id, "body", canType);
        };
        const NoticePlan command = plan(permission());
        QCOMPARE(labels(command), QStringList({"Yes", "No"}));
        QVERIFY(command.reply && command.stays);
        QCOMPARE(command.body, QString("Wants to run a command: ls -la"));

        Question choice = oneChoice();
        choice.questions[0].options = {{"R&D", ""}, {"Ops", ""}, {"Both", ""}};
        QCOMPARE(labels(plan(choice)), QStringList({"R\uFF06D", "Ops", "Both"}));
        QCOMPARE(plan(choice).buttons[0].answer.value("choices").toObject().value("Which database?").toString(), QString("R&D"));
        choice.questions[0].options << QuestionOption{"Neither", ""};
        QCOMPARE(labels(plan(choice)), QStringList({"R\uFF06D", "Ops", "Open"}));
        QVERIFY(plan(choice).buttons[2].answer.isEmpty());
        QVERIFY(plan(twoChoices()).buttons.isEmpty());

        // Another app runs the terminal: what Claude's hook takes is still offered, a text is not.
        QCOMPARE(labels(plan(permission(), false)), QStringList({"Yes", "No"}));
        QVERIFY(!plan(permission(), false).reply);
        QCOMPARE(labels(plan(oneChoice(), false)), QStringList({"DocumentDB", "Mongo"}));
        QVERIFY(!plan(oneChoice(), false).reply);
        QCOMPARE(labels(plan(message(), false)), QStringList{"Open"});
        Session codex = waitingSession(permission());
        codex.agent = AgentKind::Codex;
        QCOMPARE(labels(noticePlan(codex, "p1", "body", false)), QStringList{"Open"});
        // The question is not that one any more: nothing to answer, and it goes by itself.
        const NoticePlan old = plan(permission("p2"), true, "p1");
        QVERIFY(old.buttons.isEmpty() && !old.reply && !old.stays);

        const Session finished = waitingSession(std::nullopt, WaitingReason::Question);
        const NoticePlan turn = noticePlan(finished, {}, "Finished, your turn", true);
        QVERIFY(turn.reply && turn.buttons.isEmpty() && !turn.stays);
        QVERIFY(stillAsked(finished, {}));
        QVERIFY(!stillAsked(waitingSession(permission("p2")), "p1"));
    }

};

QTEST_GUILESS_MAIN(TstQuestions)
#include "tst_questions.moc"

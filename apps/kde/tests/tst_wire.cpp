// The JSON below is written to match what serde produces for crates/proto (see rpc.rs and model.rs).
#include <QJsonArray>
#include <QJsonDocument>
#include <QtTest>

#include "client/wire.h"

using namespace sy;

static QJsonObject obj(const char *json) { return QJsonDocument::fromJson(json).object(); }

class TstWire : public QObject {
    Q_OBJECT
private slots:
    void anUnknownEngineInTheOrderAtALimitKeepsItsPlace()
    {
        const OnLimit limit = OnLimit::fromJson(QJsonObject{{"on", true}, {"order", QJsonArray{
            QJsonObject{{"agent", "gemini"}, {"use", true}}, QJsonObject{{"agent", "codex"}, {"use", true}},
            QJsonObject{{"agent", "claude"}, {"use", false}}}}});
        QVERIFY(limit.on);
        QCOMPARE(limit.order, (QList<EngineChoice>{{AgentKind(QStringLiteral("gemini")), true}, {AgentKind::Codex, true}, {AgentKind::Claude, false}}));
        QCOMPARE(limit.toJson().value("order").toArray().first().toObject().value("agent").toString(), QString("gemini"));
    }

    void aUsageEntryMayNameItsEngine()
    {
        const QJsonObject wire{{"day", "2026-12-28"}, {"session_id", "s1"}, {"model", "gpt-5-codex"}, {"agent", "codex"}};
        const UsageEntry entry = UsageEntry::fromJson(wire);
        QVERIFY(entry.agent && *entry.agent == AgentKind::Codex);
        QCOMPARE(entry.toJson().value("agent").toString(), QString("codex"));
        QVERIFY(!UsageEntry::fromJson(QJsonObject{{"day", "2026-12-28"}}).agent);
        QVERIFY(!UsageEntry::fromJson(QJsonObject{{"day", "2026-12-28"}}).toJson().contains("agent"));
    }

    void everyEnumRoundTripsItsWireNames()
    {
        QCOMPARE(toWire(SessionState::WaitingOnMe), QString("waiting_on_me"));
        QVERIFY(!fromWire<SessionState>("paused"));
    }

    void sessionParsesWithOptionalFieldsAbsentOrNull()
    {
        const auto s = Session::fromJson(obj(R"({"id":"s1","name":"Fix DocDB","agent":"codex","host":"local",
            "workspace_kind":"worktree","path":"/w","repo_path":null,"branch":"DO-1","state":"waiting_on_me",
            "waiting_reason":"question","created_at":"2026-05-01T10:00:00Z",
            "usage":{"input_tokens":10,"output_tokens":5,"cache_read_tokens":0,"cache_write_tokens":0,"estimated_cost_usd":0.25}})"));
        QVERIFY(s);
        QCOMPARE(s->agent, AgentKind::Codex);
        QCOMPARE(s->state, SessionState::WaitingOnMe);
        QCOMPARE(*s->waitingReason, WaitingReason::Question);
        QVERIFY(s->repoPath.isEmpty());
        QCOMPARE(s->usage.inputTokens, quint64(10));
        QCOMPARE(s->createdAt, QDateTime(QDate(2026, 5, 1), QTime(10, 0), QTimeZone::UTC));
    }

    void sessionWithoutIdIsRejected() { QVERIFY(!Session::fromJson(obj(R"({"name":"x"})"))); }

    void unknownStateFromANewerDaemonDoesNotCrash()
    {
        const auto s = Session::fromJson(obj(R"({"id":"s","state":"hibernating"})"));
        QVERIFY(s);
    }

    void valuesFromBeforeTheSafeguardsWereRemovedStillParse()
    {
        const auto s = Session::fromJson(obj(R"({"id":"s","policy":"balanced","overrides":{"aws_read":"ask"},"state":"planning",
            "waiting_reason":"approval","needs_project_consent":true,"plan_first":true})"));
        QVERIFY(s);
        QVERIFY(!s->waitingReason);
        QVERIFY(!Event::fromJson(obj(R"({"type":"approval_requested","data":{}})")));
    }

    void sessionSerialisesBackToTheSameFields()
    {
        const auto in = obj(R"({"id":"s1","name":"n","agent":"claude","host":"local","workspace_kind":"scratch",
            "path":"/p","state":"running",
            "created_at":"2026-05-01T10:00:00.000Z","usage":{"input_tokens":1,"output_tokens":2,
            "cache_read_tokens":3,"cache_write_tokens":4,"estimated_cost_usd":0.5}})");
        QCOMPARE(Session::fromJson(in)->toJson(), in);
    }

    void eventsAreTaggedWithTypeAndData()
    {
        const auto inbox = Event::fromJson(obj(R"({"type":"inbox_changed","data":{"unseen":3}})"));
        QCOMPARE(inbox->type, Event::Type::InboxChanged);
        QCOMPARE(inbox->unseen, 3u);
        const auto boards = Event::fromJson(obj(R"({"type":"boards_changed","data":{"id":7}})"));
        QVERIFY(boards && boards->type == Event::Type::BoardsChanged);
        const auto removed = Event::fromJson(obj(R"({"type":"session_removed","data":{"id":"s9"}})"));
        QCOMPARE(removed->id, QString("s9"));
        const auto notice = Event::fromJson(obj(R"({"type":"notice","data":{"kind":"agent_failed","title":"T","body":"B","session_id":null}})"));
        QCOMPARE(notice->noticeKind, NoticeKind::AgentFailed);
        QVERIFY(notice->sessionId.isEmpty());
        QVERIFY(!Event::fromJson(obj(R"({"type":"from_the_future","data":{}})")));
    }

    void createSessionOmitsEmptyOptionalFields()
    {
        CreateSessionRequest r;
        r.workspace = WorkspaceKind::Scratch;
        QCOMPARE(r.toJson(), obj(R"({"workspace":{"kind":"scratch"}})"));
        r.workspace = WorkspaceKind::Worktree;
        r.repoPath = "/repo";
        r.name = "Fix";
        QCOMPARE(r.toJson(), obj(R"({"name":"Fix","workspace":{"kind":"worktree","repo_path":"/repo"}})"));
    }

    void aSaveKeepsSettingsTheAppDoesNotKnow()
    {
        // Core fills a missing field with its default, so a field dropped here would be reset on the next save:
        // a_newer_switch (default true) would turn on again for an owner who turned it off.
        const auto s = Settings::fromJson(obj(R"({"a_newer_switch":false,"claude_path":"~/.local/bin/claude","from_the_future":{"a":1}})"));
        const auto out = s.toJson();
        QCOMPARE(out.value("a_newer_switch"), QJsonValue(false));
        QCOMPARE(out.value("claude_path").toString(), QString("~/.local/bin/claude"));
        QCOMPARE(out.value("from_the_future").toObject().value("a").toInt(), 1);
        QCOMPARE(out.value("codex_path").toString(), QString());
        QCOMPARE(out.value("a_newer_switch"), Settings::fromJson(out).toJson().value("a_newer_switch"));
    }

    void settingsFillDefaultsLikeSerde()
    {
        const auto s = Settings::fromJson(obj(R"({"poll_interval_seconds":60})"));
        QCOMPARE(s.pollIntervalSeconds, quint64(60));
        QVERIFY(s.finishDefaults.openDraftPr);
        QVERIFY(!s.finishDefaults.exportToObsidian);
        QCOMPARE(Settings::fromJson(s.toJson()).toJson(), s.toJson());
    }

    void aSuggestionIsReadLeniently()
    {
        const auto s = WorkspaceSuggestion::fromJson(obj(R"({"primary":{"path":"/r/infra","name":"infra"},"also":[{"path":"/r/ci","name":"ci"},{"name":"no path"}],
            "confidence":"medium","reason":"The ticket names the infra repo","method":"agent","problem":null})"));
        QCOMPARE(s.primary->path, QString("/r/infra"));
        QCOMPARE(s.also.size(), 1); // an entry without a path is dropped
        QCOMPARE(s.confidence, SuggestConfidence::Medium);
        // A confidence this app does not know is as good as none; nothing breaks on missing fields.
        QCOMPARE(WorkspaceSuggestion::fromJson(obj(R"({"confidence":"certain"})")).confidence, SuggestConfidence::None);
        const auto empty = WorkspaceSuggestion::fromJson(obj(R"({"primary":null,"also":null,"confidence":"none","reason":"","method":"none","problem":"no answer in time"})"));
        QVERIFY(!empty.primary);
        QCOMPARE(empty.problem, QString("no answer in time"));
    }

    void aSessionReadsTheOtherAgentsThatHaveItsFolder()
    {
        const auto base = QByteArray(R"({"id":"s","name":"n","agent":"claude","host":"local","workspace_kind":"scratch","path":"/p","tmux_target":"t",
            "state":"running","usage":{})");
        QVERIFY(Session::fromJson(obj((base + "}").constData()))->otherAgents.isEmpty());
        QCOMPARE(Session::fromJson(obj((base + R"(,"other_agents":["A","B"]})").constData()))->otherAgents, QStringList({"A", "B"}));
    }

    void aSessionSaysWhoOpenedIt()
    {
        const auto base = QByteArray(R"({"id":"s","name":"n","agent":"opencode","host":"local","workspace_kind":"scratch","path":"/p",
            "state":"running","usage":{})");
        QVERIFY(!Session::fromJson(obj((base + "}").constData()))->openedBy);
        QCOMPARE(Session::fromJson(obj((base + R"(,"opened_by":{"agent":"Rotate certificates","host":"local"}})")))->openedBy->agent,
                 QString("Rotate certificates"));
        // An object without an agent name: opened in the app, by the owner.
        QVERIFY(Session::fromJson(obj((base + R"(,"opened_by":{"host":"local"}})")))->openedBy->agent.isEmpty());
    }

    void anItemKeepsItsLayoutAsCoreSentIt()
    {
        const auto item = SourceItem::fromJson(obj(R"({"id":"i","source":"jira","detail":{"type_label":"Bug","chips":[{"text":"Open","tone":"new_tone"}],"later":1}})"));
        QCOMPARE(item->detail.value("type_label").toString(), QString("Bug"));
        QCOMPARE(item->toJson().value("detail").toObject(), item->detail);
        const auto older = SourceItem::fromJson(obj(R"({"id":"i","source":"jira"})"));
        QVERIFY(older->detail.isEmpty());
        QVERIFY(!older->toJson().contains("detail"));
    }

    void suggestWorkspaceIsOnByDefaultAndKeptWhenSaved()
    {
        QVERIFY(Settings::fromJson(obj(R"({"poll_interval_seconds":60})")).suggestWorkspace); // old stored settings load with it on
        auto s = Settings::fromJson(obj(R"({"suggest_workspace":false})"));
        QVERIFY(!s.suggestWorkspace);
        QCOMPARE(s.toJson().value("suggest_workspace").toBool(true), false);
        s.suggestWorkspace = true;
        QCOMPARE(s.toJson().value("suggest_workspace").toBool(false), true);
    }

    void aSessionKnowsWhereItsTerminalIsAndHowItWasInterrupted()
    {
        const QByteArray base = R"({"id":"s","name":"n","agent":"claude","host":"local","workspace_kind":"scratch","path":"/p","state":"waiting_on_me","usage":{})";
        const auto s = Session::fromJson(obj((base + R"(,"waiting_reason":"interrupted","terminal":"elsewhere","last_message":"Step 1 is done.",
            "last_event_at":"2026-12-22T10:00:00Z","interruption":{"cause":"app_quit","was_working":true,"at":"2026-12-22T09:59:00Z"}})").constData()));
        QCOMPARE(*s->waitingReason, WaitingReason::Interrupted);
        QCOMPARE(s->terminal, TerminalStatus::Elsewhere);
        QCOMPARE(s->lastMessage, QString("Step 1 is done."));
        QVERIFY(s->lastEventAt.isValid());
        QCOMPARE(s->interruption->cause, QString("app_quit"));
        QVERIFY(s->interruption->wasWorking);
        QCOMPARE(*Session::fromJson(obj((base + R"(,"waiting_reason":"terminal"})").constData()))->waitingReason, WaitingReason::Terminal);
        // An older Core sends none of it; a newer one may send values this app does not know.
        const auto old = Session::fromJson(obj((base + "}").constData()));
        QCOMPARE(old->terminal, TerminalStatus::None);
        QVERIFY(!old->interruption && old->lastMessage.isEmpty() && !old->lastEventAt.isValid());
        QCOMPARE(Session::fromJson(obj((base + R"(,"terminal":"hovering"})").constData()))->terminal, TerminalStatus::None);
        QVERIFY(!Session::fromJson(obj((base + R"(,"waiting_reason":"future_reason"})").constData()))->waitingReason); // plain "waiting"
    }

    void aHostWhoseRunnerIsTooOldNeedsAnUpdateAndAnUnknownStatusIsDisconnected()
    {
        const auto old = Host::fromJson(obj(R"({"name":"box","ssh_target":"u@box","status":"needs_update","daemon_version":"0.1.0","update_command":"yard host add box u@box"})"));
        QCOMPARE(old->status, HostStatus::NeedsUpdate);
        QCOMPARE(old->updateCommand, QString("yard host add box u@box"));
        QCOMPARE(old->toJson().value("update_command").toString(), QString("yard host add box u@box"));
        QVERIFY(Host::fromJson(obj(R"({"name":"box","ssh_target":"u@box","status":"connected"})"))->updateCommand.isEmpty());
        QCOMPARE(old->toJson().value("status").toString(), QString("needs_update"));
        QCOMPARE(Host::fromJson(obj(R"({"name":"box","ssh_target":"u@box","status":"from_the_future"})"))->status, HostStatus::Disconnected);
    }

    void terminalWantedIsAnEventWithASessionId()
    {
        const auto e = Event::fromJson(obj(R"({"type":"terminal_wanted","data":{"session_id":"s9"}})"));
        QVERIFY(e);
        QCOMPARE(e->type, Event::Type::TerminalWanted);
        QCOMPARE(e->id, QString("s9"));
        QVERIFY(!Event::fromJson(obj(R"({"type":"terminal_wanted","data":{}})"))); // nothing to start
    }

    void credentialKindsFromANewerCoreAreKeptAsTheyAre()
    {
        const auto future = CredentialBinding::fromJson(obj(R"({"name":"x","kind":"hardware_key","reference":"r","ttl_seconds":60,"visibility":"helper_only"})"));
        QVERIFY(future); // still listed, and saved back with the same kind
        QCOMPARE(future->toJson().value("kind").toString(), QString("hardware_key"));
        QVERIFY(!future->toJson().contains("visibility"));
    }

    void anUpdateStatusReadsEveryFieldAndSurvivesMissingOnes()
    {
        const auto full = UpdateStatus::fromJson(obj(R"({"current_version":"0.1.0","phase":"downloading","progress":42,
            "available":{"version":"0.2.0","notes":"- faster","url":"https:\/\/github.com\/o\/r\/releases\/tag\/v0.2.0","published_at":"2026-05-01T10:00:00Z","size":1048576},
            "error":"x","blocker":"b","last_checked":"2026-05-02T10:00:00Z"})"));
        QCOMPARE(full.currentVersion, QString("0.1.0"));
        QCOMPARE(full.phase, UpdatePhase::Downloading);
        QCOMPARE(full.progress, 42);
        QVERIFY(full.available);
        QCOMPARE(full.available->version, QString("0.2.0"));
        QCOMPARE(full.available->size, quint64(1048576));
        QCOMPARE(full.error, QString("x"));
        QCOMPARE(full.blocker, QString("b"));
        QVERIFY(full.lastChecked.isValid());
        const auto bare = UpdateStatus::fromJson(obj(R"({"current_version":"0.1.0"})"));
        QCOMPARE(bare.phase, UpdatePhase::Idle);
        QVERIFY(!bare.available && bare.error.isEmpty() && bare.blocker.isEmpty() && bare.progress < 0 && !bare.lastChecked.isValid());
        const auto nulls = UpdateStatus::fromJson(obj(R"({"phase":null,"available":null,"progress":null,"error":null,"blocker":null,"last_checked":null})"));
        QVERIFY(!nulls.available && nulls.error.isEmpty() && nulls.phase == UpdatePhase::Idle);
        const auto thin = UpdateStatus::fromJson(obj(R"({"available":{"version":"0.2.0"}})"));
        QVERIFY(thin.available && thin.available->notes.isEmpty() && thin.available->url.isEmpty());
        const auto noVersion = UpdateStatus::fromJson(obj(R"({"available":{"notes":"x"}})"));
        QVERIFY(!noVersion.available); // nothing to install without a version
    }

    void anUnknownUpdatePhaseCountsAsIdle()
    {
        QCOMPARE(UpdateStatus::fromJson(obj(R"({"phase":"verifying"})")).phase, UpdatePhase::Idle);
        QCOMPARE(UpdateStatus::fromJson(obj(R"({"phase":"installing"})")).phase, UpdatePhase::Installing);
    }

    void updateEventsAndNoticesAreRead()
    {
        const auto changed = Event::fromJson(obj(R"({"type":"update_changed","data":{"current_version":"0.1.0","phase":"installing"}})"));
        QVERIFY(changed && changed->type == Event::Type::UpdateChanged);
        QCOMPARE(changed->update.phase, UpdatePhase::Installing);
        const auto notice = Event::fromJson(obj(R"({"type":"notice","data":{"kind":"update_available","title":"T","body":"B","session_id":null}})"));
        QCOMPARE(notice->noticeKind, NoticeKind::UpdateAvailable);
    }

    /// A newer Core's question costs that question's buttons, never the list of agents.
    void anUnknownQuestionKindKeepsTheSession()
    {
        const auto s = Session::fromJson(QJsonDocument::fromJson(R"({"id":"s","name":"n","state":"waiting_on_me","waiting_reason":"terminal",
            "question":{"id":"q","kind":"rank_them","title":"Wants a ranking","text":"Rank","questions":{"new":"shape"},"yes_no":"maybe","position":"x"}})").object());
        QVERIFY(s);
        QCOMPARE(s->name, QString("n"));
        QVERIFY(s->question);
        QCOMPARE(s->question->kind, QString("rank_them"));
        QVERIFY(s->question->questions.isEmpty());
    }

    /// A permission whose parts are not all known says so; a question that does not say it is not incomplete.
    void aQuestionSaysWhenOnlyPartsOfItAreKnown()
    {
        const auto partial = Question::fromJson(obj(R"({"id":"p","kind":"permission","title":"t","incomplete":true})"));
        QVERIFY(partial && partial->incomplete);
        QVERIFY(partial->toJson().value("incomplete").toBool());
        const auto whole = Question::fromJson(obj(R"({"id":"p","kind":"permission","title":"t"})"));
        QVERIFY(whole && !whole->incomplete);
    }

    /// A permission that is one short line shown whole says so; a question without the flag is not brief.
    void aMissingBriefFlagDecodesAsFalse()
    {
        const auto brief = Question::fromJson(obj(R"({"id":"p","kind":"permission","title":"t","detail":"cargo test","brief":true})"));
        QVERIFY(brief && brief->brief);
        QVERIFY(brief->toJson().value("brief").toBool());
        const auto plain = Question::fromJson(obj(R"({"id":"p","kind":"permission","title":"t","detail":"cargo test"})"));
        QVERIFY(plain && !plain->brief);
        QVERIFY(!plain->toJson().contains("brief"));
    }

    void connectorEventsAndNoticesAreRead()
    {
        const auto changed = Event::fromJson(obj(R"({"type":"connectors_changed","data":{}})"));
        QVERIFY(changed && changed->type == Event::Type::ConnectorsChanged);
        const auto notice = Event::fromJson(obj(R"({"type":"notice","data":{"kind":"connector_refused","title":"GitHub is not connected any more","body":"B","session_id":null,"connector":"github"}})"));
        QVERIFY(notice && notice->noticeKind == NoticeKind::ConnectorRefused);
        QCOMPARE(notice->connector, "github");
    }

    void aNoticeOfAnUnknownKindIsIgnoredNotShownAsSomethingElse()
    {
        QVERIFY(!Event::fromJson(obj(R"({"type":"notice","data":{"kind":"from_the_future","title":"T","body":"B"}})")));
    }

    void theUpdateCheckSettingRoundTripsAndDefaultsOn()
    {
        QVERIFY(Settings::fromJson(obj(R"({})")).checkForUpdates);
        const auto off = Settings::fromJson(obj(R"({"check_for_updates":false})"));
        QVERIFY(!off.checkForUpdates);
        QCOMPARE(off.toJson().value("check_for_updates").toBool(true), false);
        QVERIFY(Settings::fromJson(off.toJson()).checkForUpdates == false);
    }

    void settings_carry_the_two_switches()
    {
        const auto stored = Settings::fromJson(obj(R"({"launcher":{"agents":false,"inbox":true,"later":1}})"));
        QVERIFY(stored.launcher.has_value());
        QVERIFY(!stored.launcher->agents);
        QVERIFY(stored.launcher->inbox);
        QCOMPARE(stored.toJson().value("launcher").toObject(), obj(R"({"agents":false,"inbox":true,"later":1})"));
        auto changed = stored;
        changed.launcher->agents = true;
        changed.launcher->inbox = false;
        QCOMPARE(changed.toJson().value("launcher").toObject(), obj(R"({"agents":true,"inbox":false,"later":1})"));
        // A field that is not there is read as Core means it: names on, Inbox titles off.
        const auto bare = Settings::fromJson(obj(R"({"launcher":{}})"));
        QVERIFY(bare.launcher && bare.launcher->agents && !bare.launcher->inbox);
    }

    void settings_of_an_older_core_have_none()
    {
        const auto older = Settings::fromJson(obj(R"({"poll_interval_seconds":60})"));
        QVERIFY(!older.launcher.has_value());
        QVERIFY(!older.toJson().contains("launcher"));
    }

    void yumdrakeSettingsAndItsSourceAreReadAndSaved()
    {
        const auto stored = Settings::fromJson({{"yumdrake_url", "https://yum.example.com"}, {"teach_open_agents", false},
                                                {"enabled_sources", QJsonArray{"jira", "yumdrake"}}});
        QCOMPARE(stored.yumdrakeUrl, QString("https://yum.example.com"));
        QVERIFY(stored.teachOpenAgents && !*stored.teachOpenAgents);
        QCOMPARE(stored.enabledSources, (QList<SourceKind>{SourceKind::Jira, SourceKind::Yumdrake}));
        const auto again = Settings::fromJson(stored.toJson());
        QCOMPARE(again.yumdrakeUrl, stored.yumdrakeUrl);
        QCOMPARE(again.teachOpenAgents, stored.teachOpenAgents);
        QCOMPARE(again.enabledSources, stored.enabledSources);
        // A Core from before has neither: the app offers no switch and sends none back.
        const auto older = Settings::fromJson(obj(R"({})"));
        QVERIFY(!older.teachOpenAgents);
        QVERIFY(!older.toJson().contains("teach_open_agents"));
        QVERIFY(!older.toJson().contains("yumdrake_url"));
    }

    void whoseYumdrakeFailuresIsSentOnlyToACoreThatHasTheChoice()
    {
        auto stored = Settings::fromJson(obj(R"({"yumdrake_everyone":true,"yumdrake_everyone_since":"2026-12-30T08:00:00Z"})"));
        QCOMPARE(stored.yumdrakeEveryone, std::optional<bool>(true));
        stored.yumdrakeEveryone = false;
        QCOMPARE(stored.toJson().value("yumdrake_everyone"), QJsonValue(false));
        // The moment is Core's own: passed through as it came.
        QCOMPARE(stored.toJson().value("yumdrake_everyone_since").toString(), QString("2026-12-30T08:00:00Z"));
        const auto older = Settings::fromJson(obj(R"({})"));
        QVERIFY(!older.yumdrakeEveryone);
        QVERIFY(!older.toJson().contains("yumdrake_everyone"));
        QVERIFY(!older.toJson().contains("yumdrake_everyone_since"));
    }

    void aYumdrakeItemAndTheNoticeOfAnOpenedAgentAreRead()
    {
        const auto item = SourceItem::fromJson(obj(R"({"id":"i","source":"yumdrake","external_id":"yum.example.com/2/4812"})"));
        QVERIFY(item && item->source == SourceKind::Yumdrake);
        QCOMPARE(shortId(item->source, item->externalId), QString("#4812"));
        QCOMPARE(shortId(SourceKind::Yumdrake, "localhost:18280/2/7"), QString("#7"));
        QCOMPARE(shortId(SourceKind::Jira, "DO-1"), QString("DO-1"));
        const auto notice = Event::fromJson(obj(R"({"type":"notice","data":{"kind":"agent_opened","title":"T","body":"","session_id":"s9"}})"));
        QVERIFY(notice && notice->noticeKind == NoticeKind::AgentOpened);
        QCOMPARE(notice->sessionId, QString("s9"));
    }

    void awsSettingsItsSourceAndItsItemsAreRead()
    {
        const auto stored = Settings::fromJson(obj(R"({"enabled_sources":["jira","aws"],"aws":{"tag_key":"team","later":true}})"));
        QCOMPARE(stored.enabledSources, (QList<SourceKind>{SourceKind::Jira, SourceKind::Aws}));
        const auto again = stored.toJson();
        QCOMPARE(again.value("aws").toObject(), (QJsonObject{{"tag_key", "team"}, {"later", true}}));
        QCOMPARE(again.value("enabled_sources").toArray(), (QJsonArray{"jira", "aws"}));
        QVERIFY(!Settings::fromJson(obj(R"({})")).toJson().contains("aws"));
        const auto item = SourceItem::fromJson(obj(R"({"id":"a","source":"aws","external_id":"arn:aws:cloudwatch:eu-west-1:111111111111:alarm:orders"})"));
        QVERIFY(item && item->source == SourceKind::Aws);
        // Its id holds the account: no number is shown.
        QCOMPARE(shortId(item->source, item->externalId), QString());
    }

    void usageHistoryKeepsMissingModelAndNullTimesApart()
    {
        const auto h = UsageHistory::fromJson(obj(R"({"from":"2026-11-23","to":"2026-12-22","times_since":"2026-12-22T08:00:00Z",
            "entries":[{"day":"2026-12-22","session_id":"s1","model":"claude-opus-5-5","usage":{"input_tokens":1,"output_tokens":2,"cache_read_tokens":3,"cache_write_tokens":4,"estimated_cost_usd":0.5}},
                       {"day":"2026-12-21","session_id":"s1","model":null,"usage":{"input_tokens":1,"output_tokens":1}}],
            "sessions":[{"id":"s1","name":"Move dev Mongo","agent":"claude","repo":"infra","state":"running","created_at":"2026-12-20T10:00:00Z",
                         "ended_at":null,"worked_seconds":5400,"waited_seconds":null,"pull_request":true},
                        {"id":"s2","name":"Gone","agent":"codex","repo":null,"state":null,"created_at":"2026-12-20T10:00:00Z"}]})"));
        QCOMPARE(h.from, QDate(2026, 11, 23));
        QVERIFY(h.timesSince.isValid());
        QCOMPARE(h.entries.size(), 2);
        QCOMPARE(h.entries[0].model, QString("claude-opus-5-5"));
        QVERIFY(h.entries[1].model.isEmpty());
        QCOMPARE(h.entries[0].usage.estimatedCostUsd, 0.5);
        QCOMPARE(*h.sessions[0].workedSeconds, quint64(5400));
        QVERIFY(!h.sessions[0].waitedSeconds); // null stays null, not 0
        QVERIFY(h.sessions[0].pullRequest);
        QVERIFY(!h.sessions[1].state);
        QVERIFY(h.sessions[1].repo.isEmpty());
        QVERIFY(!h.sessions[1].workedSeconds);
    }

    void machineStatusKeepsNullFiguresNull()
    {
        const auto m = MachineStatus::fromJson(obj(R"({"cores":12,"memory_total_bytes":38654705664,"disk_free_bytes":null,"interval_seconds":10,
            "history":[{"at":"2026-12-22T10:00:00Z","total":{"cpu_percent":47.0,"memory_bytes":1,"disk_bytes_per_second":null,"network_bytes_per_second":3.0},
                        "sessions":{"s1":{"cpu_percent":27.0,"memory_bytes":null}}}],
            "sessions":[{"session_id":"s1","processes":[{"name":"cargo","count":2,"cpu_percent":17.0,"memory_bytes":1}],"process_count":9,"folder_bytes":null}],
            "today":null})"));
        QCOMPARE(m.cores, 12u);
        QVERIFY(!m.diskFreeBytes);
        QCOMPARE(m.history.size(), 1);
        QCOMPARE(*m.history[0].total.cpuPercent, 47.0);
        QVERIFY(!m.history[0].total.diskBytesPerSecond);
        QCOMPARE(*m.history[0].total.networkBytesPerSecond, 3.0);
        QVERIFY(!m.history[0].sessions.value("s1").memoryBytes);
        QVERIFY(!m.history[0].sessions.value("s1").networkBytesPerSecond);
        QCOMPARE(m.sessions[0].processes[0].name, QString("cargo"));
        QVERIFY(!m.sessions[0].folderBytes);
        QVERIFY(!m.today);
    }

    void toolFileParsesProblemAndMissingFile()
    {
        const auto f = ToolFile::fromJson(obj(R"({"id":"claude/CLAUDE.md","agent":"claude","kind":"instructions","name":"CLAUDE.md",
            "path":"/h/.claude/CLAUDE.md","exists":false,"modified_at":null,"size":0,"problem":null})"));
        QCOMPARE(f.kind, ToolFileKind::Instructions);
        QVERIFY(!f.exists);
        QVERIFY(f.problem.isEmpty());
        const auto c = ToolFileContent::fromJson(obj(R"({"file":{"id":"x","agent":"codex","kind":"settings","name":"config.toml","path":"p","exists":true,"size":3},
            "content":"a=1","revision":"r1"})"));
        QCOMPARE(c.content, QString("a=1"));
        QCOMPARE(c.revision, QString("r1"));
        QVERIFY(ToolFileContent::fromJson(obj(R"({"file":{"id":"x"},"content":"","revision":null})")).revision.isEmpty());
    }

    void anOlderCoreHasNoDockerAndAnUnknownStateCountsAsNotRunning()
    {
        QVERIFY(!MachineStatus::fromJson(obj(R"({"cores":1})")).docker);
        const auto m = MachineStatus::fromJson(obj(R"({"docker":{"state":"paused_by_a_newer_core"}})"));
        QVERIFY(m.docker);
        QCOMPARE(m.docker->state, DockerState::NotRunning);
        QVERIFY(m.docker->containers.isEmpty());
        const auto stateOf = [](const QString &wire) { return MachineStatus::fromJson(QJsonObject{{"docker", QJsonObject{{"state", wire}}}}).docker->state; };
        QCOMPARE(stateOf("running"), DockerState::Running);
        QCOMPARE(stateOf("not_installed"), DockerState::NotInstalled);
        QCOMPARE(stateOf("not_running"), DockerState::NotRunning);
        QCOMPARE(stateOf("no_access"), DockerState::NoAccess);
    }

    void aContainerIsReadAsTheContractSaysAndRoundTrips()
    {
        const auto m = MachineStatus::fromJson(obj(R"({"docker":{"state":"running","name":"Docker Desktop","version":"29.3.1",
          "images_bytes":24600000000,"volumes_bytes":null,"containers":[
          {"id":"a81d55e0c9f2","name":"retry-api-1","image":"retry-api:dev","project":"retry","service":"api","session_id":"s1",
           "relation":"own_folder","health":"unhealthy","load":{"cpu_percent":3.0,"memory_bytes":408000000,"disk_bytes_per_second":200000.0,"network_bytes_per_second":400000.0},
           "memory_limit_bytes":1073741824,"cpu_history":[2.5,null,3.0],"ports":["8081 -> 8080"],"folder":"/w/retry","mounts":["/x -> /app"],"volumes":["v"],
           "started_at":"2026-12-22T10:00:00Z","restarts":3},
          {"id":"b","name":"odd","image":"i","relation":"from_the_future","health":"from_the_future"}]}})"));
        const auto &d = *m.docker;
        QCOMPARE(d.name, QString("Docker Desktop"));
        QCOMPARE(*d.imagesBytes, quint64(24600000000));
        QVERIFY(!d.volumesBytes);
        QCOMPARE(d.containers.size(), 2);
        const auto &c = d.containers[0];
        QCOMPARE(c.relation, ContainerRelation::OwnFolder);
        QCOMPARE(c.health, ContainerHealth::Unhealthy);
        QCOMPARE(c.sessionId, QString("s1"));
        QCOMPARE(*c.load.cpuPercent, 3.0);
        QCOMPARE(*c.memoryLimitBytes, quint64(1073741824));
        QCOMPARE(c.cpuHistory.size(), 3);
        QVERIFY(!c.cpuHistory[1]);
        QCOMPARE(c.restarts, 3u);
        QVERIFY(c.startedAt.isValid());
        QVERIFY(!d.containers[1].memoryLimitBytes);
        QCOMPARE(d.containers[1].relation, ContainerRelation::None); // an unknown value is none, never a guess
        QCOMPARE(d.containers[1].health, ContainerHealth::None);
        const auto again = MachineStatus::fromJson(m.toJson());
        QCOMPARE(again.docker->containers[0].ports, c.ports);
        QCOMPARE(again.docker->containers[0].cpuHistory.size(), 3);
        QCOMPARE(again.docker->containers[0].relation, ContainerRelation::OwnFolder);
    }

    void remoteControlIsAbsentFromAnOlderCoreAndKeptWhenSaved()
    {
        auto old = Settings::fromJson(obj(R"({"poll_interval_seconds":60})"));
        QVERIFY(!old.remoteControl);
        QVERIFY(!old.toJson().contains("remote_control")); // not invented for a Core that does not have it
        auto s = Settings::fromJson(obj(R"({"remote_control":false,"claude_path":"/x"})"));
        QCOMPARE(*s.remoteControl, false);
        QCOMPARE(s.toJson().value("remote_control").toBool(true), false);
        s.remoteControl = true;
        QCOMPARE(s.toJson().value("remote_control").toBool(false), true);
        QCOMPARE(s.toJson().value("claude_path").toString(), QString("/x"));
    }

    void createSessionSendsRemoteControlOnlyWhenAsked()
    {
        CreateSessionRequest r;
        QVERIFY(!r.toJson().contains("remote_control"));
        r.remoteControl = false;
        QCOMPARE(r.toJson().value("remote_control").toBool(true), false);
    }
};

QTEST_APPLESS_MAIN(TstWire)
#include "tst_wire.moc"

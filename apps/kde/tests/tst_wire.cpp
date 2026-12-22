// The JSON below is written to match what serde produces for crates/proto (see rpc.rs and model.rs).
#include <QJsonDocument>
#include <QtTest>

#include "client/wire.h"

using namespace sy;

static QJsonObject obj(const char *json) { return QJsonDocument::fromJson(json).object(); }

class TstWire : public QObject {
    Q_OBJECT
private slots:
    void everyEnumRoundTripsItsWireNames()
    {
        for (const auto &name : allWireValues<Capability>()) QCOMPARE(toWire(*fromWire<Capability>(name)), name);
        QCOMPARE(allWireValues<Capability>().size(), 18);
        QCOMPARE(toWire(CredentialKind::OnePassword), QString("one_password"));
        QCOMPARE(toWire(SessionState::WaitingOnMe), QString("waiting_on_me"));
        QVERIFY(!fromWire<SessionState>("paused"));
    }

    void sessionParsesWithOptionalFieldsAbsentOrNull()
    {
        const auto s = Session::fromJson(obj(R"({"id":"s1","name":"Fix DocDB","agent":"codex","host":"local",
            "workspace_kind":"worktree","path":"/w","repo_path":null,"branch":"DO-1","policy":"balanced","overrides":{"aws_write_nonprod":"allow"},"state":"waiting_on_me",
            "waiting_reason":"plan_ready","created_at":"2026-05-01T10:00:00Z",
            "usage":{"input_tokens":10,"output_tokens":5,"cache_read_tokens":0,"cache_write_tokens":0,"estimated_cost_usd":0.25}})"));
        QVERIFY(s);
        QCOMPARE(s->agent, AgentKind::Codex);
        QCOMPARE(s->state, SessionState::WaitingOnMe);
        QCOMPARE(*s->waitingReason, WaitingReason::PlanReady);
        QVERIFY(s->repoPath.isEmpty());
        QCOMPARE(s->overrides.value(Capability::AwsWriteNonprod), RuleMode::Allow);
        QCOMPARE(s->usage.inputTokens, quint64(10));
        QCOMPARE(s->createdAt, QDateTime(QDate(2026, 5, 1), QTime(10, 0), QTimeZone::UTC));
    }

    void sessionWithoutIdIsRejected() { QVERIFY(!Session::fromJson(obj(R"({"name":"x"})"))); }

    void unknownStateFromANewerDaemonDoesNotCrash()
    {
        const auto s = Session::fromJson(obj(R"({"id":"s","state":"hibernating"})"));
        QVERIFY(s);
    }

    void sessionSerialisesBackToTheSameFields()
    {
        const auto in = obj(R"({"id":"s1","name":"n","agent":"claude","host":"local","workspace_kind":"scratch",
            "path":"/p","policy":"balanced","overrides":{},"state":"running",
            "created_at":"2026-05-01T10:00:00.000Z","usage":{"input_tokens":1,"output_tokens":2,
            "cache_read_tokens":3,"cache_write_tokens":4,"estimated_cost_usd":0.5}})");
        QCOMPARE(Session::fromJson(in)->toJson(), in);
    }

    void eventsAreTaggedWithTypeAndData()
    {
        const auto inbox = Event::fromJson(obj(R"({"type":"inbox_changed","data":{"unseen":3}})"));
        QCOMPARE(inbox->type, Event::Type::InboxChanged);
        QCOMPARE(inbox->unseen, 3u);
        const auto removed = Event::fromJson(obj(R"({"type":"session_removed","data":{"id":"s9"}})"));
        QCOMPARE(removed->id, QString("s9"));
        const auto notice = Event::fromJson(obj(R"({"type":"notice","data":{"kind":"approval_needed","title":"T","body":"B","session_id":null}})"));
        QCOMPARE(notice->noticeKind, NoticeKind::ApprovalNeeded);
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
        r.planFirst = false;
        r.overrides.insert(Capability::AwsWriteNonprod, RuleMode::Allow);
        QCOMPARE(r.toJson(), obj(R"({"name":"Fix","workspace":{"kind":"worktree","repo_path":"/repo"},
            "plan_first":false,"overrides":{"aws_write_nonprod":"allow"}})"));
    }

    void decideApprovalCarriesTheAdminTokenOnlyWhenSet()
    {
        DecideApproval d;
        d.id = "a1";
        d.decision = ApprovalDecision::Session;
        QCOMPARE(d.toJson(), obj(R"({"id":"a1","decision":"session","answered_from":"app"})"));
        d.adminToken = "tok";
        QCOMPARE(d.toJson().value("admin_token").toString(), QString("tok"));
    }

    void aSaveKeepsSettingsTheAppDoesNotKnow()
    {
        // Core fills a missing field with its default, so a field dropped here would be reset on the next save:
        // sandbox_agents (default true) would turn on again for an owner who turned it off.
        const auto s = Settings::fromJson(obj(R"({"sandbox_agents":false,"claude_path":"~/.local/bin/claude","from_the_future":{"a":1}})"));
        const auto out = s.toJson();
        QCOMPARE(out.value("sandbox_agents"), QJsonValue(false));
        QCOMPARE(out.value("claude_path").toString(), QString("~/.local/bin/claude"));
        QCOMPARE(out.value("from_the_future").toObject().value("a").toInt(), 1);
        QCOMPARE(out.value("codex_path").toString(), QString());
        QCOMPARE(out.value("sandbox_agents"), Settings::fromJson(out).toJson().value("sandbox_agents"));
    }

    void settingsFillDefaultsLikeSerde()
    {
        const auto s = Settings::fromJson(obj(R"({"poll_interval_seconds":60})"));
        QCOMPARE(s.pollIntervalSeconds, quint64(60));
        QCOMPARE(s.defaultPolicy, QString("balanced"));
        QVERIFY(s.finishDefaults.openDraftPr);
        QVERIFY(!s.finishDefaults.exportToObsidian);
        QCOMPARE(Settings::fromJson(s.toJson()).toJson(), s.toJson());
    }

    void policyProfileRoundTrips()
    {
        const auto in = obj(R"({"name":"balanced","rules":{"terraform_apply":{"mode":"block","approvable":false}},
            "network_allowlist":["github.com"],"protected_branches":["main"],"prod_aws_profiles":["prod"],"credential_bindings":[],"mcp_allowlist":["github__get_issue","jira__*"]})");
        QCOMPARE(PolicyProfile::fromJson(in)->toJson(), in);
    }

    void tamperCapabilityAndUnknownCapabilitiesSurviveAPolicyRoundTrip()
    {
        QCOMPARE(toWire(Capability::TamperWithGuardrails), QString("tamper_with_guardrails"));
        const auto in = obj(R"({"name":"p","rules":{"tamper_with_guardrails":{"mode":"block","approvable":false},
            "future_capability":{"mode":"ask","approvable":true}},
            "network_allowlist":[],"protected_branches":[],"prod_aws_profiles":[],"credential_bindings":[],"mcp_allowlist":[]})");
        QCOMPARE(PolicyProfile::fromJson(in)->toJson(), in); // saving must not drop what this client does not know
        const auto approval = Approval::fromJson(obj(R"({"id":"a","session_id":"s","capability":"future_capability","detail":"d",
            "requested_at":"2026-05-01T10:00:00Z"})"));
        QVERIFY(approval);
        QCOMPARE(approval->capabilityName, QString("future_capability"));
    }

    void anApprovalKeepsEveryOtherGatedPartOfTheSameCommand()
    {
        const auto in = obj(R"({"id":"a","session_id":"s","capability":"aws_write_nonprod","detail":"aws ... && curl x","requested_at":"2026-05-01T10:00:00Z",
            "also":[{"capability":"network_outside_allowlist","detail":"x.example.com"},{"capability":"future_part","detail":"d"}]})");
        const auto a = Approval::fromJson(in);
        QCOMPARE(a->also.size(), 2);
        QCOMPARE(a->also.at(1).capability, QString("future_part")); // unknown parts are kept, not dropped
        QCOMPARE(a->toJson().value("also"), in.value("also"));
        // Older Core: no "also" at all, or a malformed one, means none.
        QVERIFY(Approval::fromJson(obj(R"({"id":"a","session_id":"s","capability":"aws_read","detail":"d"})"))->also.isEmpty());
        QVERIFY(Approval::fromJson(obj(R"({"id":"a","session_id":"s","capability":"aws_read","detail":"d","also":"nope"})"))->also.isEmpty());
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

    void anApprovalFolderIsOptional()
    {
        const auto a = Approval::fromJson(obj(R"({"id":"a","session_id":"s","capability":"files_outside_workspace","detail":"/r/ci/x.yml",
            "folder":{"path":"/r/ci","name":"ci","is_repo":true,"dirty":true}})"));
        QCOMPARE(a->folder->path, QString("/r/ci"));
        QVERIFY(a->folder->isRepo && a->folder->dirty);
        QCOMPARE(a->toJson().value("folder").toObject().value("is_repo").toBool(), true);
        QVERIFY(!Approval::fromJson(obj(R"({"id":"a","session_id":"s","capability":"aws_read","detail":"d"})"))->folder);
        QVERIFY(!Approval::fromJson(obj(R"({"id":"a","session_id":"s","capability":"aws_read","detail":"d","folder":null})"))->folder);
        QVERIFY(!Approval::fromJson(obj(R"({"id":"a","session_id":"s","capability":"aws_read","detail":"d","folder":{"name":"x"}})"))->folder); // no path: nothing to open
    }

    void anApprovalFolderReadsWhatTheOwnerMustSee()
    {
        const auto a = Approval::fromJson(obj(R"({"id":"a","session_id":"s","capability":"files_outside_workspace","detail":"d",
            "folder":{"path":"/r/real","shown_path":"/r/shown","name":"n","access":"Full access.","about":"Your home folder.","is_repo":false,
            "dirty":false,"other_agents":["A","B"],"only_whole_folder":true}})"));
        QCOMPARE(a->folder->shownPath, QString("/r/shown"));
        QCOMPARE(a->folder->access, QString("Full access."));
        QCOMPARE(a->folder->about, QString("Your home folder."));
        QCOMPARE(a->folder->otherAgents, QStringList({"A", "B"}));
        QVERIFY(a->folder->onlyWholeFolder);
        // An older Core says none of it, and the path is shown.
        const auto old = Approval::fromJson(obj(R"({"id":"a","session_id":"s","capability":"files_outside_workspace","detail":"d","folder":{"path":"/r/ci","name":"ci"}})"));
        QCOMPARE(old->folder->shownPath, QString("/r/ci"));
        QVERIFY(old->folder->access.isEmpty() && old->folder->about.isEmpty() && old->folder->otherAgents.isEmpty() && !old->folder->onlyWholeFolder);
        // Wrong types are ignored, not an error.
        const auto odd = Approval::fromJson(obj(R"({"id":"a","session_id":"s","capability":"files_outside_workspace","detail":"d",
            "folder":{"path":"/r/ci","name":"ci","access":7,"about":[],"other_agents":"x","only_whole_folder":"yes"}})"));
        QVERIFY(odd->folder->access.isEmpty() && odd->folder->about.isEmpty() && odd->folder->otherAgents.isEmpty() && !odd->folder->onlyWholeFolder);
    }

    void aSessionReadsTheOtherAgentsThatHaveItsFolder()
    {
        const auto base = QByteArray(R"({"id":"s","name":"n","agent":"claude","host":"local","workspace_kind":"scratch","path":"/p","tmux_target":"t",
            "policy":"balanced","overrides":{},"state":"running","usage":{})");
        QVERIFY(Session::fromJson(obj((base + "}").constData()))->otherAgents.isEmpty());
        QCOMPARE(Session::fromJson(obj((base + R"(,"other_agents":["A","B"]})").constData()))->otherAgents, QStringList({"A", "B"}));
    }

    void extraFoldersAreSentOnlyWhenThereAreSome()
    {
        CreateSessionRequest r;
        r.name = "Fix";
        r.workspace = WorkspaceKind::Scratch;
        QVERIFY(!r.toJson().contains("extra_folders")); // an older Core never sees the field
        r.extraFolders = {"/r/ci", "/r/docs"};
        QCOMPARE(r.toJson().value("extra_folders").toArray().size(), 2);
        const auto base = QByteArray(R"({"id":"s","name":"n","agent":"claude","host":"local","workspace_kind":"scratch","path":"/p",
            "policy":"balanced","overrides":{},"state":"running","usage":{})");
        QVERIFY(Session::fromJson(obj((base + "}").constData()))->extraFolders.isEmpty());
        QCOMPARE(Session::fromJson(obj((base + R"(,"extra_folders":["/r/ci"]})").constData()))->extraFolders, QStringList({"/r/ci"}));
    }

    void openFolderIsSentOnlyWhenAsked()
    {
        DecideApproval d;
        d.id = "a1";
        d.decision = ApprovalDecision::Session;
        QVERIFY(!d.toJson().contains("open_folder"));
        d.openFolder = true;
        QCOMPARE(d.toJson().value("open_folder").toBool(), true);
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
        const QByteArray base = R"({"id":"s","name":"n","agent":"claude","host":"local","workspace_kind":"scratch","path":"/p","policy":"balanced","overrides":{},"state":"waiting_on_me","usage":{})";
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

    void knownGapsAreReadLeniently()
    {
        const QByteArray base = R"({"id":"s","name":"n","agent":"claude","host":"local","workspace_kind":"scratch","path":"/p","policy":"balanced","overrides":{},"state":"running","usage":{})";
        QVERIFY(Session::fromJson(obj((base + "}").constData()))->knownGaps.isEmpty());                       // missing: none
        QVERIFY(Session::fromJson(obj((base + R"(,"known_gaps":null})").constData()))->knownGaps.isEmpty());   // null: none
        QVERIFY(Session::fromJson(obj((base + R"(,"known_gaps":"nope"})").constData()))->knownGaps.isEmpty()); // malformed: none
        const auto s = Session::fromJson(obj((base + R"(,"known_gaps":["Network is not filtered on this host.","",7]})").constData()));
        QCOMPARE(s->knownGaps, QStringList({"Network is not filtered on this host."}));
        QCOMPARE(s->toJson().value("known_gaps").toArray().size(), 1); // kept when saving or echoing
    }

    void unreviewableFilesAndThePlanGateAreReadLeniently()
    {
        const QByteArray base = R"({"id":"s","name":"n","agent":"claude","host":"local","workspace_kind":"worktree","path":"/p","policy":"balanced","overrides":{},"state":"planning","usage":{})";
        const auto bare = Session::fromJson(obj((base + "}").constData()));
        QVERIFY(bare->unreviewableFiles.isEmpty() && !bare->planFirst && !bare->planApproved);
        const auto odd = Session::fromJson(obj((base + R"(,"unreviewable_files":null,"plan_first":"yes","plan_approved":null})").constData()));
        QVERIFY(odd->unreviewableFiles.isEmpty() && !odd->planFirst && !odd->planApproved);
        const auto s = Session::fromJson(obj((base + R"(,"unreviewable_files":[".claude/settings.json: is a symlink"],"plan_first":true,"plan_approved":false})").constData()));
        QCOMPARE(s->unreviewableFiles, QStringList({".claude/settings.json: is a symlink"}));
        QVERIFY(s->planFirst && !s->planApproved);
        QCOMPARE(Session::fromJson(s->toJson())->unreviewableFiles, s->unreviewableFiles);
    }

    void anApprovalWarningIsOptional()
    {
        const auto plain = Approval::fromJson(obj(R"({"id":"a","session_id":"s","capability":"network_outside_allowlist","detail":"x","requested_at":"2026-05-01T10:00:00Z"})"));
        QVERIFY(plain->warning.isEmpty());
        const auto null = Approval::fromJson(obj(R"({"id":"a","session_id":"s","capability":"aws_read","detail":"x","warning":null})"));
        QVERIFY(null->warning.isEmpty());
        const auto w = Approval::fromJson(obj(R"({"id":"a","session_id":"s","capability":"network_outside_allowlist","detail":"x","warning":"Opens the host for the whole sandbox; the agent restarts."})"));
        QCOMPARE(w->warning, QString("Opens the host for the whole sandbox; the agent restarts."));
        QCOMPARE(Approval::fromJson(w->toJson())->warning, w->warning);
    }

    void projectFieldsAreReadLeniently()
    {
        const QByteArray base = R"({"id":"s","name":"n","agent":"claude","host":"local","workspace_kind":"worktree","path":"/p","policy":"balanced","overrides":{},"state":"failed","usage":{})";
        const auto bare = Session::fromJson(obj((base + "}").constData()));
        QVERIFY(bare->outsidePolicy.isEmpty() && !bare->usesLfs && bare->failureReason.isEmpty() && !bare->needsProjectConsent);
        const auto odd = Session::fromJson(obj((base + R"(,"outside_policy":null,"uses_lfs":null,"failure_reason":null,"needs_project_consent":"yes"})").constData()));
        QVERIFY(odd->outsidePolicy.isEmpty() && !odd->usesLfs && odd->failureReason.isEmpty() && !odd->needsProjectConsent);
        const auto s = Session::fromJson(obj((base + R"(,"outside_policy":["hook PreToolUse: ./scripts/lint.sh","MCP server: db"],
            "uses_lfs":true,"failure_reason":"git worktree add failed","needs_project_consent":true})").constData()));
        QCOMPARE(s->outsidePolicy, QStringList({"hook PreToolUse: ./scripts/lint.sh", "MCP server: db"}));
        QVERIFY(s->usesLfs && s->needsProjectConsent);
        QCOMPARE(s->failureReason, QString("git worktree add failed"));
        QCOMPARE(Session::fromJson(s->toJson())->outsidePolicy, s->outsidePolicy); // echoed intact
    }

    void aPolicyWithoutAnMcpAllowlistStillParses()
    {
        const auto p = PolicyProfile::fromJson(obj(R"({"name":"p","rules":{}})"));
        QVERIFY(p);
        QVERIFY(p->mcpAllowlist.isEmpty());
    }

    void extensionEventsAndAdminMethodsAreKnown()
    {
        const auto e = Event::fromJson(obj(R"({"type":"extensions_changed","data":{}})"));
        QVERIFY(e && e->type == Event::Type::ExtensionsChanged);
        for (const char *m : {"extensions.set_enabled", "extensions.install", "extensions.update", "extensions.remove", "marketplaces.add", "marketplaces.remove"})
            QVERIFY2(isAdminMethod(m), m);
        for (const char *m : {"extensions.list", "extensions.get", "extensions.available", "marketplaces.list"})
            QVERIFY2(!isAdminMethod(m), m);
    }

    void secretServiceCredentialKindParsesAndUnknownKindsDoNotBreakBindings()
    {
        const auto known = CredentialBinding::fromJson(obj(R"({"name":"gh","kind":"secret_service","reference":"item","ttl_seconds":60,"visibility":"helper_only"})"));
        QCOMPARE(known->kind, CredentialKind::SecretService);
        const auto future = CredentialBinding::fromJson(obj(R"({"name":"x","kind":"hardware_key","reference":"r","ttl_seconds":60,"visibility":"helper_only"})"));
        QVERIFY(future); // still listed; falls back to a default kind instead of dropping the row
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

    void updateMethodsAreNotAdminMethods()
    {
        for (const char *m : {"updates.status", "updates.check", "updates.install"}) QVERIFY2(!isAdminMethod(m), m);
    }

    void adminMethodsMatchTheApiTable()
    {
        for (const char *m : {"policies.save", "policies.delete", "settings.save", "credentials.save",
                              "credentials.delete", "hosts.add", "hosts.remove", "connectors.set_token"})
            QVERIFY2(isAdminMethod(m), m);
        QVERIFY(!isAdminMethod("repos.save"));
        QVERIFY(!isAdminMethod("connectors.list"));
        QVERIFY(!isAdminMethod("approvals.decide"));
    }
    void usageHistoryKeepsMissingModelAndNullTimesApart()
    {
        const auto h = UsageHistory::fromJson(obj(R"({"from":"2026-11-23","to":"2026-12-22","times_since":"2026-12-22T08:00:00Z",
            "entries":[{"day":"2026-12-22","session_id":"s1","model":"claude-opus-5-5","usage":{"input_tokens":1,"output_tokens":2,"cache_read_tokens":3,"cache_write_tokens":4,"estimated_cost_usd":0.5}},
                       {"day":"2026-12-21","session_id":"s1","model":null,"usage":{"input_tokens":1,"output_tokens":1}}],
            "sessions":[{"id":"s1","name":"Move dev Mongo","agent":"claude","repo":"infra","state":"running","created_at":"2026-12-20T10:00:00Z",
                         "ended_at":null,"worked_seconds":5400,"waited_seconds":null,"approvals_allowed":3,"approvals_denied":1,"pull_request":true},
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

    void toolFileSaveIsAnAdminMethodButReadingIsNot()
    {
        QVERIFY(isAdminMethod("tool_files.save"));
        for (const char *m : {"tool_files.list", "tool_files.read", "usage.history", "machine.status", "extensions.warnings"}) QVERIFY2(!isAdminMethod(m), m);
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

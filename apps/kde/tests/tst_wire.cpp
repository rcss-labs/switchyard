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
            "workspace_kind":"worktree","path":"/w","repo_path":null,"branch":"DO-1","tmux_target":"sy:s1",
            "policy":"balanced","overrides":{"aws_write_nonprod":"allow"},"state":"waiting_on_me",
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
            "path":"/p","tmux_target":"t","policy":"balanced","overrides":{},"state":"running",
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

    void knownGapsAreReadLeniently()
    {
        const QByteArray base = R"({"id":"s","name":"n","agent":"claude","host":"local","workspace_kind":"scratch","path":"/p","tmux_target":"t",
            "policy":"balanced","overrides":{},"state":"running","usage":{})";
        QVERIFY(Session::fromJson(obj((base + "}").constData()))->knownGaps.isEmpty());                       // missing: none
        QVERIFY(Session::fromJson(obj((base + R"(,"known_gaps":null})").constData()))->knownGaps.isEmpty());   // null: none
        QVERIFY(Session::fromJson(obj((base + R"(,"known_gaps":"nope"})").constData()))->knownGaps.isEmpty()); // malformed: none
        const auto s = Session::fromJson(obj((base + R"(,"known_gaps":["Network is not filtered on this host.","",7]})").constData()));
        QCOMPARE(s->knownGaps, QStringList({"Network is not filtered on this host."}));
        QCOMPARE(s->toJson().value("known_gaps").toArray().size(), 1); // kept when saving or echoing
    }

    void unreviewableFilesAndThePlanGateAreReadLeniently()
    {
        const QByteArray base = R"({"id":"s","name":"n","agent":"claude","host":"local","workspace_kind":"worktree","path":"/p","tmux_target":"t",
            "policy":"balanced","overrides":{},"state":"planning","usage":{})";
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
        const QByteArray base = R"({"id":"s","name":"n","agent":"claude","host":"local","workspace_kind":"worktree","path":"/p","tmux_target":"t",
            "policy":"balanced","overrides":{},"state":"failed","usage":{})";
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
};

QTEST_APPLESS_MAIN(TstWire)
#include "tst_wire.moc"

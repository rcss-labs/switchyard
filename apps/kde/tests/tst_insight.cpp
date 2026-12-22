// Usage and machine figures, the machine screen's polling, and the editor state of the AI tools' files.
#include <QJsonDocument>
#include <QSignalSpy>
#include <QtTest>

#include "models/insightcontrollers.h"

using namespace sy;

static QJsonObject obj(const char *json) { return QJsonDocument::fromJson(json).object(); }

static UsageHistory sampleHistory()
{
    return UsageHistory::fromJson(obj(R"({"from":"2026-12-20","to":"2026-12-22","times_since":"2026-12-21T08:00:00Z",
      "entries":[
        {"day":"2026-12-20","session_id":"a","model":"claude-opus-5-5","usage":{"input_tokens":1000000,"output_tokens":500000,"estimated_cost_usd":10.0}},
        {"day":"2026-12-21","session_id":"a","model":"claude-opus-5-5","usage":{"input_tokens":200000,"output_tokens":100000,"estimated_cost_usd":4.0}},
        {"day":"2026-12-21","session_id":"b","model":"gpt-5-codex","usage":{"input_tokens":400000,"output_tokens":100000,"estimated_cost_usd":2.0,"unpriced_models":["gpt-6"]}},
        {"day":"2026-12-22","session_id":"c","model":null,"usage":{"input_tokens":10,"output_tokens":20,"estimated_cost_usd":1.0}}],
      "sessions":[
        {"id":"a","name":"Move Mongo","agent":"claude","repo":"infra","state":"running","created_at":"2026-12-20T10:00:00Z","worked_seconds":7200,"waited_seconds":1800,"approvals_allowed":3,"approvals_denied":1,"pull_request":true},
        {"id":"b","name":"Upgrade add-ons","agent":"codex","repo":"infra","state":"done","created_at":"2026-12-20T10:00:00Z","worked_seconds":3600,"waited_seconds":null,"approvals_allowed":1,"approvals_denied":0,"pull_request":true},
        {"id":"c","name":"Scratch idea","agent":"claude","repo":null,"state":null,"created_at":"2026-12-22T10:00:00Z","worked_seconds":null,"waited_seconds":null,"approvals_allowed":0,"approvals_denied":0,"pull_request":false}]})"));
}

static RpcResult ok(const QJsonValue &v) { RpcResult r; r.ok = true; r.result = v; return r; }
static RpcResult fail(int code, const QString &message) { RpcResult r; r.errorCode = code; r.errorMessage = message; return r; }

static MachineStatus sampleMachine()
{
    return MachineStatus::fromJson(obj(R"({"cores":8,"memory_total_bytes":32000000000,"disk_free_bytes":100000000000,"interval_seconds":10,
      "history":[
        {"at":"2026-12-22T10:00:00Z","total":{"cpu_percent":40.0,"memory_bytes":20000000000,"disk_bytes_per_second":1000000.0,"network_bytes_per_second":null},
         "sessions":{"s1":{"cpu_percent":10.0,"memory_bytes":4000000000,"disk_bytes_per_second":null,"network_bytes_per_second":null},
                     "s2":{"cpu_percent":5.0,"memory_bytes":null,"disk_bytes_per_second":null,"network_bytes_per_second":null}}},
        {"at":"2026-12-22T10:00:10Z","total":{"cpu_percent":50.0,"memory_bytes":21000000000,"disk_bytes_per_second":3000000.0,"network_bytes_per_second":null},
         "sessions":{"s1":{"cpu_percent":30.0,"memory_bytes":6000000000,"disk_bytes_per_second":2000000.0,"network_bytes_per_second":null},
                     "s2":{"cpu_percent":null,"memory_bytes":null,"disk_bytes_per_second":null,"network_bytes_per_second":null}}}],
      "sessions":[{"session_id":"s2","processes":[],"process_count":1,"folder_bytes":null},
                  {"session_id":"s1","processes":[{"name":"cargo","count":2,"cpu_percent":17.0,"memory_bytes":1000000000}],"process_count":9,"folder_bytes":1900000000}],
      "today":null})"));
}

struct Fake {
    QJsonArray list = QJsonArray{
        QJsonObject{{"id", "claude/CLAUDE.md"}, {"agent", "claude"}, {"kind", "instructions"}, {"name", "CLAUDE.md"}, {"path", "/h/.claude/CLAUDE.md"}, {"exists", true}, {"size", 5}},
        QJsonObject{{"id", "codex/AGENTS.md"}, {"agent", "codex"}, {"kind", "instructions"}, {"name", "AGENTS.md"}, {"path", "/h/.codex/AGENTS.md"}, {"exists", false}, {"size", 0}},
        QJsonObject{{"id", "claude/settings.json"}, {"agent", "claude"}, {"kind", "settings"}, {"name", "settings.json"}, {"path", "/h/.claude/settings.json"}, {"exists", true}, {"size", 2}, {"problem", "Larger than 1 MiB"}}};
    QMap<QString, QString> content{{"claude/CLAUDE.md", "# rules"}};
    int revision = 1;
    QString saveResult; // "", "conflict" or "refused"
    QStringList calls;
    RpcFunction rpc()
    {
        return [this](const QString &method, const QJsonObject &params, auto done) {
            calls << method;
            if (method == "tool_files.list") { done(ok(list)); return; }
            const QString id = params.value("id").toString();
            QJsonObject file;
            for (const auto &v : list) if (v.toObject().value("id") == id) file = v.toObject();
            if (method == "tool_files.read") {
                done(ok(QJsonObject{{"file", file}, {"content", content.value(id)}, {"revision", content.contains(id) ? QJsonValue(QString("r%1").arg(revision)) : QJsonValue()}}));
            } else if (method == "tool_files.save") {
                if (saveResult == "conflict") { done(fail(-32005, "changed since you opened it")); return; }
                if (saveResult == "refused") { done(fail(-32602, "settings.json: line 3: expected a comma")); return; }
                content[id] = params.value("content").toString();
                ++revision;
                file["exists"] = true;
                done(ok(QJsonObject{{"file", file}, {"content", content[id]}, {"revision", QString("r%1").arg(revision)}}));
            }
        };
    }
};


class TstInsight : public QObject {
    Q_OBJECT
private slots:
    // ---- text --------------------------------------------------------------------------------------
    void figuresThatAreMissingAreNotAvailableNeverZero()
    {
        QCOMPARE(formatHours(std::nullopt), notAvailable());
        QCOMPARE(formatBytes(std::nullopt), notAvailable());
        QCOMPARE(formatRate(std::nullopt), notAvailable());
        QCOMPARE(formatPercent(std::nullopt), notAvailable());
        QCOMPARE(formatHours(0), QString("0.0 h")); // a recorded zero is a figure
        QCOMPARE(formatBytes(24'500'000'000ull), QString("24.5 GB"));
        QCOMPARE(formatRate(21'000'000.0), QString("21.0 MB/s"));
        QCOMPARE(formatHours(16 * 3600ull), QString("16.0 h"));
        QCOMPARE(formatCount(27'100'000), QString("27.1M"));
    }

    void modelIdsReadAsNames()
    {
        QCOMPARE(modelLabel("claude-opus-5-5"), QString("Opus 5.5"));
        QCOMPARE(modelLabel("claude-sonnet-4-6"), QString("Sonnet 4.6"));
        QCOMPARE(modelLabel("gpt-5-codex"), QString("gpt-5-codex"));
        QCOMPARE(modelLabel(""), notAvailable());
    }

    // ---- usage -------------------------------------------------------------------------------------
    void usageSumsByDayAndAgentAndCountsTokensInAndOut()
    {
        const auto r = buildUsageReport(sampleHistory(), UsageMetric::Tokens);
        QCOMPARE(r.days.size(), 3);
        QCOMPARE(r.days[0].claude, 1'500'000.0);
        QCOMPARE(r.days[1].claude, 300'000.0);
        QCOMPARE(r.days[1].codex, 500'000.0);
        QCOMPARE(r.days[2].claude, 30.0); // an entry without a model still counts
        QCOMPARE(r.tokens, 2'300'030.0);
        QCOMPARE(buildUsageReport(sampleHistory(), UsageMetric::Cost).cost, 17.0);
    }

    void everyDayOfThePeriodIsListedEvenWithoutUsage()
    {
        auto h = sampleHistory();
        h.from = QDate(2026, 12, 18);
        const auto r = buildUsageReport(h, UsageMetric::Cost);
        QCOMPARE(r.days.size(), 5);
        QCOMPARE(r.days.first().day, QDate(2026, 12, 18));
        QCOMPARE(r.days.first().total(), 0.0);
    }

    void workedAndWaitedAddOnlyWhatWasRecorded()
    {
        const auto r = buildUsageReport(sampleHistory(), UsageMetric::Cost);
        QCOMPARE(*r.workedSeconds, quint64(10800)); // c has no figure and adds nothing
        QCOMPARE(*r.waitedSeconds, quint64(1800));  // b's null is not 0
        QCOMPARE(r.sessionCount, 3);
        QCOMPARE(r.finished, 1);
        QCOMPARE(r.pullRequests, 2);
        QCOMPARE(r.approvalsAllowed, 4u);
        QCOMPARE(r.approvalsDenied, 1u);

        UsageHistory none = sampleHistory();
        for (auto &s : none.sessions) { s.workedSeconds.reset(); s.waitedSeconds.reset(); }
        const auto n = buildUsageReport(none, UsageMetric::Cost);
        QVERIFY(!n.workedSeconds);
        QVERIFY(!n.waitedSeconds);
    }

    void tableRowsShowModelsResultAndKeepUnknownsUnknown()
    {
        const auto r = buildUsageReport(sampleHistory(), UsageMetric::Cost);
        QCOMPARE(r.rows.size(), 3);
        const auto find = [&](const QString &id) { for (const auto &x : r.rows) if (x.id == id) return x; return UsageRowFigures(); };
        QCOMPARE(find("a").models, QString("Opus 5.5"));
        QCOMPARE(find("a").result, QString("Running"));
        QCOMPARE(find("a").cost, 14.0);
        QVERIFY(find("b").models.contains("gpt-5-codex"));
        QVERIFY(!find("b").waitedSeconds);
        QCOMPARE(find("c").result, QString("Discarded"));
        QVERIFY(find("c").models.isEmpty()); // shown as Not available by the screen
        QVERIFY(find("c").repo.isEmpty());
    }

    void unpricedModelsMakeTheCostALowerBound()
    {
        QCOMPARE(buildUsageReport(sampleHistory(), UsageMetric::Cost).unpricedModels, QStringList({"gpt-6"}));
    }

    void groupsSumByTheChosenDimensionLargestFirst()
    {
        const auto byRepo = groupUsage(sampleHistory(), UsageDimension::Repository, UsageMetric::Cost);
        QCOMPARE(byRepo.size(), 2);
        QCOMPARE(byRepo[0].name, QString("infra"));
        QCOMPARE(byRepo[0].value, 16.0);
        QCOMPARE(byRepo[1].name, QString("Scratch")); // no repository: a scratch folder
        QCOMPARE(qRound(byRepo[0].share * 100), 94);
        const auto byAgent = groupUsage(sampleHistory(), UsageDimension::Agent, UsageMetric::Cost);
        QCOMPARE(byAgent[0].name, QString("Claude Code"));
        QCOMPARE(byAgent[0].value, 15.0);
        QCOMPARE(*byAgent[0].agent, AgentKind::Claude);
        const auto byModel = groupUsage(sampleHistory(), UsageDimension::Model, UsageMetric::Tokens);
        QCOMPARE(byModel[0].name, QString("Opus 5.5"));
        QVERIFY(byModel.last().name == notAvailable());
        const auto bySession = groupUsage(sampleHistory(), UsageDimension::Session, UsageMetric::Cost);
        QCOMPARE(bySession[0].name, QString("Move Mongo"));
    }

    // ---- machine -----------------------------------------------------------------------------------
    void agentsLineSumsKnownFiguresAndLeavesGapsWhereNoneIsKnown()
    {
        const auto g = buildGraph(sampleMachine(), Resource::Cpu, "s1");
        QCOMPARE(g.times.size(), 2);
        QCOMPARE(*g.find("all")->values[1], 50.0);
        QCOMPARE(*g.find("agents")->values[0], 15.0);
        QCOMPARE(*g.find("agents")->values[1], 30.0); // s2's null adds nothing
        QCOMPARE(*g.find("selected")->values[1], 30.0);
        const auto m = buildGraph(sampleMachine(), Resource::Memory, "s2");
        QVERIFY(!m.find("selected")->values[0]); // s2 does not report memory: a gap, not 0
        QVERIFY(!m.find("selected")->values[1]);
        const auto n = buildGraph(sampleMachine(), Resource::Network, "s1");
        QVERIFY(!n.find("all")->values[0]);
        QVERIFY(!n.find("agents")->values[0]); // nobody reported network
        QVERIFY(!n.current());
    }

    void processorScaleIsAlwaysHundredAndOthersEndOnARoundNumber()
    {
        QCOMPARE(buildGraph(sampleMachine(), Resource::Cpu, "s1").max, 100.0);
        const auto d = buildGraph(sampleMachine(), Resource::Disk, "s1");
        QCOMPARE(d.max, 4'000'000.0); // 3 MB/s peak, ceiling of 3.3
        QCOMPARE(d.ticks.size(), 3);
        QCOMPARE(d.ticks.first().label, QString("0 MB/s"));
        QCOMPARE(d.ticks.last().label, QString("4.0 MB/s"));
        QCOMPARE(niceCeiling(26.9), 30.0);
        QCOMPARE(niceCeiling(0.0), 1.0);
        QCOMPARE(niceCeiling(1.2), 1.5);
        QCOMPARE(niceCeiling(7.0), 8.0);
    }

    void pointerPositionFindsTheNearestSample()
    {
        QCOMPARE(sampleAt(0, 0.5), -1);
        QCOMPARE(sampleAt(1, 0.9), 0);
        QCOMPARE(sampleAt(11, 0.0), 0);
        QCOMPARE(sampleAt(11, 1.0), 10);
        QCOMPARE(sampleAt(11, 0.44), 4);
        QCOMPARE(sampleAt(11, -3.0), 0);
        QCOMPARE(sampleAt(11, 7.0), 10);
    }

    void sessionsAreOrderedByProcessorAndOneWithoutAFigureComesLast()
    {
        const auto loads = sessionLoads(sampleMachine());
        QCOMPARE(loads.size(), 2);
        QCOMPARE(loads[0].sessionId, QString("s1"));
        QCOMPARE(loads[1].sessionId, QString("s2"));
        QVERIFY(!loads[1].now.cpuPercent);
        QCOMPARE(loads[0].cpuHistory.size(), 2);
    }

    void gaugesUseTheRightCapacityAndStayEmptyWithoutAFigure()
    {
        const auto m = sampleMachine();
        QCOMPARE(*gaugeFraction(Resource::Cpu, 30.0, m, "s1"), 0.3);
        QCOMPARE(*gaugeFraction(Resource::Memory, 6e9, m, "s1"), 6e9 / 32e9);
        QCOMPARE(*gaugeFraction(Resource::Disk, 2e6, m, "s1"), 2e6 / 3e6); // against the highest this period
        QVERIFY(!gaugeFraction(Resource::Memory, std::nullopt, m, "s1"));
    }

    void effectSentenceNeedsEveryFigureItQuotes()
    {
        const auto m = sampleMachine();
        QCOMPARE(effectSentence(m, "s1", true), QString("The heaviest session now. Without it the processor would be at 20%."));
        QVERIFY(effectSentence(m, "s2", false).isEmpty()); // no processor figure: no sentence
    }

    // ---- usage figures that are not known -----------------------------------------------------------
    static UsageHistory historyWithout(const char *entriesJson)
    {
        return UsageHistory::fromJson(obj((QByteArray(R"({"from":"2026-12-20","to":"2026-12-22","entries":)") + entriesJson + R"(,
          "sessions":[
            {"id":"a","name":"Move Mongo","agent":"claude","repo":"infra","state":"running","created_at":"2026-12-20T10:00:00Z","worked_seconds":null,"waited_seconds":null,"approvals_allowed":0,"approvals_denied":0,"pull_request":false},
            {"id":"d","name":"No entry","agent":"codex","repo":"infra","state":"running","created_at":"2026-12-20T10:00:00Z","worked_seconds":null,"waited_seconds":null,"approvals_allowed":0,"approvals_denied":0,"pull_request":false}]})").constData()));
    }
    static QString figure(const UsageController &c, const QString &label)
    {
        for (const auto &f : c.figures()) if (f.toMap().value("label") == label) return f.toMap().value("value").toString();
        return {};
    }

    void anAgentWithoutAnEntryHasUnknownCostAndTokensAndSortsAfterKnownValues()
    {
        const auto h = historyWithout(R"([{"day":"2026-12-21","session_id":"a","model":"claude-opus-5-5","usage":{"input_tokens":10,"output_tokens":5,"estimated_cost_usd":0.0}}])");
        const auto r = buildUsageReport(h, UsageMetric::Cost);
        QVERIFY(r.rows[1].id == "d" && !r.rows[1].cost && !r.rows[1].tokens);
        QCOMPARE(*r.rows[0].cost, 0.0); // a recorded zero is a figure
        UsageController c([&](const QString &, const QJsonObject &, auto done) { done(ok(h.toJson())); });
        c.refresh();
        auto *rows = c.rows();
        int cost = -1;
        for (int i = 0; i < rows->columnCount(); ++i) if (rows->headerData(i, Qt::Horizontal).toString() == "Cost") cost = i;
        QCOMPARE(rows->index(0, cost).data(RowsModel::TextRole).toString(), QString("$0.00"));
        QCOMPARE(rows->index(1, cost).data(RowsModel::TextRole).toString(), notAvailable());
        rows->sortBy(cost);
        rows->sortBy(cost); // either direction: the unknown one stays last
        QCOMPARE(rows->index(1, cost).data(RowsModel::TextRole).toString(), notAvailable());
    }

    void periodTotalsAreUnknownWithoutAnyEntryButARealZeroStaysZero()
    {
        UsageController none([&](const QString &, const QJsonObject &, auto done) { done(ok(historyWithout("[]").toJson())); });
        none.refresh();
        QCOMPARE(figure(none, "Estimated cost"), notAvailable());
        QCOMPARE(figure(none, "Tokens"), notAvailable());
        for (const auto &l : none.legend()) QCOMPARE(l.toMap().value("text").toString(), notAvailable());
        QVERIFY(!none.summary().contains("$0"));

        UsageController zero([&](const QString &, const QJsonObject &, auto done) {
            done(ok(historyWithout(R"([{"day":"2026-12-21","session_id":"a","model":"claude-opus-5-5","usage":{"input_tokens":0,"output_tokens":0,"estimated_cost_usd":0.0}}])").toJson())); });
        zero.refresh();
        QCOMPARE(figure(zero, "Estimated cost"), QString("$0.00"));
        QCOMPARE(figure(zero, "Tokens"), QString("0"));
    }

    void aCostMadeOnlyOfUnpricedModelsIsNotShownAsZeroDollars()
    {
        const auto h = historyWithout(R"([{"day":"2026-12-21","session_id":"a","model":"gpt-6","usage":{"input_tokens":400,"output_tokens":100,"estimated_cost_usd":0.0,"unpriced_models":["gpt-6"]}}])");
        UsageController c([&](const QString &, const QJsonObject &, auto done) { done(ok(h.toJson())); });
        c.refresh();
        QCOMPARE(figure(c, "Estimated cost"), notAvailable());
        QCOMPARE(figure(c, "Tokens"), QString("500")); // the tokens are known
        QVERIFY(!c.chartMessage().isEmpty());          // nothing to draw for cost
        QVERIFY(!c.groupsMessage().isEmpty());
        QVERIFY(c.groups().isEmpty());
        c.setMetric("tokens");
        QVERIFY(c.chartMessage().isEmpty());
        QCOMPARE(c.groups().size(), 1);
        QVERIFY(c.groupsMessage().isEmpty());
    }

    void whoTookTheMostLeavesOutAgentsWithoutFiguresAndSaysSoWhenNothingIsLeft()
    {
        const auto h = historyWithout(R"([{"day":"2026-12-21","session_id":"a","model":"claude-opus-5-5","usage":{"input_tokens":10,"output_tokens":5,"estimated_cost_usd":3.0}}])");
        UsageController c([&](const QString &, const QJsonObject &, auto done) { done(ok(h.toJson())); });
        c.refresh();
        QCOMPARE(c.groups().size(), 1); // "No entry" is not ranked, not even as 0
        QCOMPARE(c.groups().first().toMap().value("name").toString(), QString("Move Mongo"));
        UsageController empty([&](const QString &, const QJsonObject &, auto done) { done(ok(historyWithout("[]").toJson())); });
        empty.refresh();
        QVERIFY(empty.groups().isEmpty());
        QVERIFY(!empty.groupsMessage().isEmpty());
        QVERIFY(!empty.chartMessage().isEmpty());
    }

    static UsageHistory historyWithSessions(const char *entriesJson, const char *sessionsJson)
    {
        return UsageHistory::fromJson(obj((QByteArray(R"({"from":"2026-12-20","to":"2026-12-22","entries":)") + entriesJson + R"(,"sessions":)" + sessionsJson + "}").constData()));
    }
    static QVariantMap controllerDay(const UsageHistory &h, int index, const QString &metric = "cost")
    {
        UsageController c([&](const QString &, const QJsonObject &, auto done) { done(ok(h.toJson())); });
        c.refresh();
        c.setMetric(metric);
        return c.dayInfo(index);
    }

    void aDayOrToolWithOnlyUnpricedModelsIsNotAvailableAndAPartOfItIsAtLeast()
    {
        const auto h = historyWithout(R"([
          {"day":"2026-12-20","session_id":"d","model":"gpt-6","usage":{"input_tokens":4,"output_tokens":1,"estimated_cost_usd":0.0,"unpriced_models":["gpt-6"]}},
          {"day":"2026-12-21","session_id":"a","model":"claude-opus-5-5","usage":{"input_tokens":1,"output_tokens":1,"estimated_cost_usd":3.0}},
          {"day":"2026-12-21","session_id":"a","model":"claude-new","usage":{"input_tokens":1,"output_tokens":1,"estimated_cost_usd":0.0,"unpriced_models":["claude-new"]}}])");
        const auto first = controllerDay(h, 0);
        QCOMPARE(first.value("codex").toString(), notAvailable());
        QCOMPARE(first.value("total").toString(), notAvailable());
        const auto second = controllerDay(h, 1);
        QCOMPARE(second.value("claude").toString(), QString("at least $3.00"));
        QCOMPARE(second.value("total").toString(), QString("at least $3.00"));
        QCOMPARE(second.value("codex").toString(), QString("$0.00")); // nothing was recorded for it
        UsageController c([&](const QString &, const QJsonObject &, auto done) { done(ok(h.toJson())); });
        c.refresh();
        QCOMPARE(c.legend().at(0).toMap().value("text").toString(), QString("at least $3.00"));
        QCOMPARE(c.legend().at(1).toMap().value("text").toString(), notAvailable());
        QVERIFY(!c.summary().contains("$0.00"));
        c.setMetric("tokens"); // tokens are known whatever the price
        QCOMPARE(c.dayInfo(0).value("codex").toString(), QString("5"));
    }

    void sessionsWithTheSameNameAreRankedApart()
    {
        const auto h = historyWithSessions(R"([
          {"day":"2026-12-21","session_id":"x","model":"claude-opus-5-5","usage":{"input_tokens":1,"output_tokens":1,"estimated_cost_usd":2.0}},
          {"day":"2026-12-21","session_id":"y","model":"claude-opus-5-5","usage":{"input_tokens":1,"output_tokens":1,"estimated_cost_usd":1.0}}])",
          R"([{"id":"x","name":"Fix tests","agent":"claude","repo":"infra","state":"running"},{"id":"y","name":"Fix tests","agent":"claude","repo":"infra","state":"running"}])");
        const auto groups = groupUsage(h, UsageDimension::Session, UsageMetric::Cost);
        QCOMPARE(groups.size(), 2);
        QCOMPARE(groups[0].value, 2.0);
        QCOMPARE(groups[1].value, 1.0);
    }

    void aModelsFigureIsSplitFromTheEntriesNotTheSession()
    {
        const auto h = historyWithSessions(R"([
          {"day":"2026-12-21","session_id":"x","model":"claude-opus-5-5","usage":{"input_tokens":1,"output_tokens":1,"estimated_cost_usd":5.0}},
          {"day":"2026-12-21","session_id":"x","model":"claude-haiku-5-5","usage":{"input_tokens":1,"output_tokens":1,"estimated_cost_usd":1.0}}])",
          R"([{"id":"x","name":"Fix tests","agent":"claude","repo":"infra","state":"running"}])");
        const auto groups = groupUsage(h, UsageDimension::Model, UsageMetric::Cost);
        QCOMPARE(groups.size(), 2);
        QCOMPARE(groups[0].name, QString("Opus 5.5"));
        QCOMPARE(groups[0].value, 5.0);
        QCOMPARE(groups[1].value, 1.0);
    }

    void usageOfASessionThatIsNotListedIsUnknownNotClaudeNorScratch()
    {
        const auto h = historyWithSessions(R"([
          {"day":"2026-12-21","session_id":"gone","model":"claude-opus-5-5","usage":{"input_tokens":1,"output_tokens":1,"estimated_cost_usd":4.0}},
          {"day":"2026-12-21","session_id":"x","model":"claude-opus-5-5","usage":{"input_tokens":1,"output_tokens":1,"estimated_cost_usd":1.0}}])",
          R"([{"id":"x","name":"Fix tests","agent":"claude","repo":"infra","state":"running"}])");
        const auto bySession = groupUsage(h, UsageDimension::Session, UsageMetric::Cost);
        QCOMPARE(bySession[0].name, QString("Deleted agent"));
        QCOMPARE(bySession[0].value, 4.0);
        const auto byAgent = groupUsage(h, UsageDimension::Agent, UsageMetric::Cost);
        for (const auto &g : byAgent) if (g.name == "Claude Code") QCOMPARE(g.value, 1.0);
        QVERIFY(!byAgent[0].agent); // not coloured as either tool
        const auto byRepo = groupUsage(h, UsageDimension::Repository, UsageMetric::Cost);
        for (const auto &g : byRepo) QVERIFY(g.name != "Scratch");
        const auto r = buildUsageReport(h, UsageMetric::Cost);
        QCOMPARE(r.days[1].claude, 1.0);
        QCOMPARE(r.days[1].total(), 5.0);
    }

    void aSessionWithNullFieldsIsShownPlainlyAndNotCountedAsClaude()
    {
        const auto h = historyWithSessions(R"([
          {"day":"2026-12-21","session_id":"z","model":"claude-opus-5-5","usage":{"input_tokens":1,"output_tokens":1,"estimated_cost_usd":4.0}}])",
          R"([{"id":"z","name":null,"agent":null,"repo":null,"state":null,"created_at":null,"ended_at":null,"worked_seconds":null,"waited_seconds":null}])");
        const auto r = buildUsageReport(h, UsageMetric::Cost);
        QCOMPARE(r.rows.size(), 1);
        QCOMPARE(r.rows[0].name, QString("Deleted agent"));
        QCOMPARE(r.rows[0].agent, notAvailable());
        QCOMPARE(r.days[1].claude, 0.0);
        QCOMPARE(r.days[1].total(), 4.0);
        QCOMPARE(groupUsage(h, UsageDimension::Session, UsageMetric::Cost)[0].name, QString("Deleted agent"));
    }

    // ---- usage controller --------------------------------------------------------------------------
    void usageControllerAsksForTheChosenNumberOfDays()
    {
        QStringList calls;
        UsageController c([&](const QString &method, const QJsonObject &params, auto done) {
            calls << method + ":" + QString::number(params.value("days").toInt());
            done(ok(sampleHistory().toJson()));
        });
        c.refresh();
        QCOMPARE(c.state(), QString("ready"));
        c.setDays(90);
        QCOMPARE(calls, QStringList({"usage.history:30", "usage.history:90"}));
        c.setMetric("tokens"); // no new call: same data, other figures
        QCOMPARE(calls.size(), 2);
        QCOMPARE(c.figures().size(), 4);
        QVERIFY(c.summary().startsWith("Tokens per day"));
        QCOMPARE(c.rows()->rowCount(), 3);
    }

    void usageControllerSaysWhatItNeedsInPlainWords()
    {
        UsageController old([](const QString &, const QJsonObject &, auto done) { done(fail(-32601, "method not found")); });
        old.refresh();
        QCOMPARE(old.state(), QString("unsupported"));
        QVERIFY(!old.error().contains("32601"));
        UsageController broken([](const QString &, const QJsonObject &, auto done) { done(fail(-32603, "disk on fire")); });
        broken.refresh();
        QCOMPARE(broken.state(), QString("error"));
        QCOMPARE(broken.error(), QString("disk on fire"));
        UsageController empty([](const QString &, const QJsonObject &, auto done) { done(ok(QJsonObject{{"from", "2026-12-22"}, {"to", "2026-12-22"}, {"entries", QJsonArray()}, {"sessions", QJsonArray()}})); });
        empty.refresh();
        QCOMPARE(empty.state(), QString("empty"));
    }

    void tableSortsByAColumnAndKeepsUnavailableLast()
    {
        UsageController c([](const QString &, const QJsonObject &, auto done) { done(ok(sampleHistory().toJson())); });
        c.refresh();
        auto *rows = c.rows();
        QCOMPARE(rows->rowId(0), QString("a")); // cost, largest first
        int waited = -1;
        for (int i = 0; i < rows->columnCount(); ++i) if (rows->headerData(i, Qt::Horizontal).toString() == "Waited for me") waited = i;
        QVERIFY(waited >= 0);
        rows->sortBy(waited);
        QCOMPARE(rows->rowId(0), QString("a"));
        QCOMPARE(rows->index(1, waited).data(RowsModel::TextRole).toString(), notAvailable());
        rows->sortBy(waited); // reverse: the unavailable ones are still last
        QCOMPARE(rows->index(2, waited).data(RowsModel::TextRole).toString(), notAvailable());
        QCOMPARE(rows->index(0, waited).data(RowsModel::TextRole).toString(), QString("0.5 h"));
    }

    // ---- machine controller ------------------------------------------------------------------------
    void machineAsksOnlyWhileTheScreenIsShownAndEveryTenSeconds()
    {
        int calls = 0;
        QString lastPeriod;
        MachineController c([&](const QString &method, const QJsonObject &params, auto done) {
            QCOMPARE(method, QString("machine.status"));
            ++calls;
            lastPeriod = params.value("period").toString();
            done(ok(sampleMachine().toJson()));
        }, [](const QString &) { return std::optional<Session>(); });
        c.setPollInterval(30);
        QTimer idle;
        idle.setInterval(30);
        QSignalSpy idleTicks(&idle, &QTimer::timeout);
        idle.start();
        while (idleTicks.count() < 5) QVERIFY(idleTicks.wait(5000));
        idle.stop();
        QCOMPARE(calls, 0); // not shown: no traffic
        c.setActive(true);
        QCOMPARE(calls, 1); // at once
        QTRY_VERIFY(calls >= 3);
        c.setActive(false);
        const int stopped = calls;
        // Let a reference timer of the same interval tick several times: a timer that was still running would have
        // fired in between, whatever the speed of this computer.
        QTimer reference;
        reference.setInterval(30);
        QSignalSpy ticks(&reference, &QTimer::timeout);
        reference.start();
        while (ticks.count() < 5) QVERIFY(ticks.wait(5000));
        reference.stop();
        QCOMPARE(calls, stopped);
        c.setActive(true);
        c.setPeriod("day");
        QCOMPARE(lastPeriod, QString("day"));
        c.setActive(false);
    }

    void machineKeepsTheDefaultIntervalAtTenSeconds()
    {
        MachineController c([](const QString &, const QJsonObject &, auto) {}, [](const QString &) { return std::optional<Session>(); });
        QCOMPARE(c.property("pollIntervalMs").toInt(), 10000);
    }

    void machineWithoutSamplesSaysDataIsBeingCollected()
    {
        MachineController c([](const QString &, const QJsonObject &, auto done) {
            done(ok(QJsonObject{{"cores", 8}, {"memory_total_bytes", 1}, {"interval_seconds", 10}, {"history", QJsonArray()}, {"sessions", QJsonArray()}}));
        }, [](const QString &) { return std::optional<Session>(); });
        c.refresh();
        QCOMPARE(c.state(), QString("collecting"));
    }

    void machineOnAnOldCoreSaysSoPlainly()
    {
        MachineController c([](const QString &, const QJsonObject &, auto done) { done(fail(-32601, "method not found")); }, [](const QString &) { return std::optional<Session>(); });
        c.refresh();
        QCOMPARE(c.state(), QString("unsupported"));
        QVERIFY(c.graphs().isEmpty());
    }

    void machineSelectsTheBusiestSessionFirstAndShowsItsDetail()
    {
        MachineController c([](const QString &, const QJsonObject &, auto done) { done(ok(sampleMachine().toJson())); },
                            [](const QString &id) { Session s; s.id = id; s.name = id == "s1" ? "Review retry logic" : "Other"; s.state = SessionState::Running; return std::optional<Session>(s); });
        c.refresh();
        QCOMPARE(c.state(), QString("ready"));
        QCOMPARE(c.selectedId(), QString("s1"));
        QCOMPARE(c.selectedName(), QString("Review retry logic"));
        QCOMPARE(c.graphs().size(), 4);
        QCOMPARE(c.sessions()->rowCount(), 2);
        QCOMPARE(c.processes().size(), 1);
        QCOMPARE(c.gauges().size(), 4);
        const auto network = c.gauges().at(3).toMap();
        QCOMPARE(network.value("text").toString(), notAvailable());
        QVERIFY(network.value("fraction").toDouble() < 0);
        c.select("s2");
        QCOMPARE(c.selectedName(), QString("Other"));
        QCOMPARE(c.processes().size(), 0);
    }

    void hoverReportsEverySeriesAtThatTime()
    {
        MachineController c([](const QString &, const QJsonObject &, auto done) { done(ok(sampleMachine().toJson())); },
                            [](const QString &id) { Session s; s.id = id; s.name = id; return std::optional<Session>(s); });
        c.refresh();
        const auto h = c.hover(0, 1.0); // the processor graph, right edge
        QCOMPARE(h.value("index").toInt(), 1);
        const auto items = h.value("items").toList();
        QCOMPARE(items.size(), 3);
        QCOMPARE(items[0].toMap().value("text").toString(), QString("50%"));
        QCOMPARE(items[1].toMap().value("text").toString(), QString("30%"));
        const auto net = c.hover(3, 0.0).value("items").toList();
        QCOMPARE(net[0].toMap().value("text").toString(), notAvailable());
    }

    // ---- files of the AI tools ---------------------------------------------------------------------
    void theFirstFileOpensByItselfAndGroupsFollowTheKind()
    {
        Fake f;
        ToolFilesController c(f.rpc());
        c.refresh();
        QCOMPARE(c.state(), QString("ready"));
        QCOMPARE(c.selectedId(), QString("claude/CLAUDE.md"));
        QCOMPARE(c.text(), QString("# rules"));
        QVERIFY(!c.dirty());
        QCOMPARE(c.files().at(0).toMap().value("group").toString(), QString("Instructions"));
        QCOMPARE(c.files().at(2).toMap().value("group").toString(), QString("Settings files"));
    }

    void editsAreMarkedAndRevertRestoresTheSavedText()
    {
        Fake f;
        ToolFilesController c(f.rpc());
        c.refresh();
        c.setText("# rules\nmore");
        QVERIFY(c.dirty());
        QVERIFY(c.files().at(0).toMap().value("unsaved").toBool());
        QCOMPARE(c.dirtyName(), QString("CLAUDE.md"));
        c.revert();
        QVERIFY(!c.dirty());
        QCOMPARE(c.text(), QString("# rules"));
    }

    void leavingWithUnsavedEditsAsksFirstAndNothingIsLostSilently()
    {
        Fake f;
        ToolFilesController c(f.rpc());
        c.refresh();
        c.setText("changed");
        c.requestSelect("codex/AGENTS.md");
        QCOMPARE(c.selectedId(), QString("claude/CLAUDE.md")); // did not move
        QCOMPARE(c.pendingSelect(), QString("codex/AGENTS.md"));
        QCOMPARE(c.text(), QString("changed"));
        c.resolvePending("cancel");
        QVERIFY(c.pendingSelect().isEmpty());
        QVERIFY(c.dirty());
        c.requestSelect("codex/AGENTS.md");
        c.resolvePending("discard");
        QCOMPARE(c.selectedId(), QString("codex/AGENTS.md"));
        QVERIFY(!c.dirty());
        QCOMPARE(c.text(), QString()); // a file that does not exist yet starts empty
    }

    void saveThenMoveOnlyMovesWhenTheSaveWorked()
    {
        Fake f;
        ToolFilesController c(f.rpc());
        c.refresh();
        c.setText("new");
        f.saveResult = "refused";
        c.requestSelect("codex/AGENTS.md");
        c.resolvePending("save");
        QCOMPARE(c.selectedId(), QString("claude/CLAUDE.md"));
        QCOMPARE(c.saveError(), QString("settings.json: line 3: expected a comma")); // Core's own words
        QVERIFY(c.dirty());
        f.saveResult.clear();
        c.requestSelect("codex/AGENTS.md");
        c.resolvePending("save");
        QCOMPARE(f.content.value("claude/CLAUDE.md"), QString("new"));
        QCOMPARE(c.selectedId(), QString("codex/AGENTS.md"));
    }

    void savingSendsTheRevisionItWasReadAt()
    {
        Fake f;
        QJsonObject sent;
        auto inner = f.rpc();
        ToolFilesController c([&](const QString &m, const QJsonObject &p, auto done) { if (m == "tool_files.save") sent = p; inner(m, p, done); });
        c.refresh();
        c.setText("x");
        c.save();
        QCOMPARE(sent.value("revision").toString(), QString("r1"));
        QCOMPARE(sent.value("id").toString(), QString("claude/CLAUDE.md"));
        QVERIFY(!c.dirty());
        c.setText("y");
        c.save();
        QCOMPARE(sent.value("revision").toString(), QString("r2")); // the new revision, so a second save is not a conflict
        QVERIFY(c.savedMessage().contains("Saved"));
    }

    void aMissingFileIsSavedWithoutARevisionAndThenExists()
    {
        Fake f;
        QJsonObject sent;
        auto inner = f.rpc();
        ToolFilesController c([&](const QString &m, const QJsonObject &p, auto done) { if (m == "tool_files.save") sent = p; inner(m, p, done); });
        c.refresh();
        c.requestSelect("codex/AGENTS.md");
        c.setText("Be brief.");
        c.save();
        QVERIFY(sent.value("revision").isNull());
        QVERIFY(c.files().at(1).toMap().value("exists").toBool());
    }

    void aConflictKeepsTheEditAndOffersReloadOrKeepEditing()
    {
        Fake f;
        ToolFilesController c(f.rpc());
        c.refresh();
        c.setText("mine");
        f.saveResult = "conflict";
        c.save();
        QVERIFY(c.conflict());
        QVERIFY(c.saveError().isEmpty()); // the screen words a conflict itself
        QCOMPARE(c.text(), QString("mine"));
        c.keepEditing();
        QVERIFY(!c.conflict());
        QCOMPARE(c.text(), QString("mine"));
        f.saveResult.clear();
        f.content["claude/CLAUDE.md"] = "theirs";
        ++f.revision;
        f.saveResult = "conflict";
        c.save();
        QVERIFY(c.conflict());
        c.reload();
        QVERIFY(!c.conflict());
        QCOMPARE(c.text(), QString("theirs"));
        QVERIFY(!c.dirty());
    }

    void aFileThatLeavesTheListWhileItHasUnsavedEditsKeepsItsTextAndSaysSo()
    {
        Fake f;
        ToolFilesController c(f.rpc());
        c.refresh();
        QCOMPARE(c.selectedId(), QString("claude/CLAUDE.md"));
        c.setText("# rules\nmine");
        f.list.removeAt(0); // the file is gone from the disk
        c.refresh();
        QCOMPARE(c.selectedId(), QString("claude/CLAUDE.md"));
        QCOMPARE(c.text(), QString("# rules\nmine"));
        QVERIFY(c.dirty());
        QVERIFY(!c.goneNotice().isEmpty());
        QCOMPARE(c.selected().value("name").toString(), QString("CLAUDE.md"));
        // Without edits the first file opens, as before.
        c.revert();
        c.refresh();
        QCOMPARE(c.selectedId(), QString("codex/AGENTS.md"));
        QVERIFY(c.goneNotice().isEmpty());
    }

    void editsMadeInAnEditorThatReshapesTextOnlyChangeWhatTheOwnerEdited()
    {
        Fake f;
        f.content["claude/CLAUDE.md"] = QString::fromUtf8("a\r\nb\xC2\xA0" "c\r\n");
        ToolFilesController c(f.rpc());
        c.refresh();
        QCOMPARE(c.viewText(), QString("a\nb c\n"));
        c.editFromView(c.viewText()); // the editor echoes what it was given
        QVERIFY(!c.dirty());
        c.editFromView("aX\nb c\n");
        QCOMPARE(c.text(), QString::fromUtf8("aX\r\nb\xC2\xA0" "c\r\n"));
        c.revert();
        c.editFromView("a\nb c\nnew\n"); // a line added at the end ends like the others
        QCOMPARE(c.text(), QString::fromUtf8("a\r\nb\xC2\xA0" "c\r\nnew\r\n"));
        c.revert();
        c.editFromView("a\nbc\n"); // the space itself was deleted
        QCOMPARE(c.text(), QString::fromUtf8("a\r\nbc\r\n"));
        c.revert();
        c.editFromView("ab c\n"); // a line end was deleted
        QCOMPARE(c.text(), QString::fromUtf8("ab\xC2\xA0" "c\r\n"));
    }

    void aFileWithAProblemCannotBeEdited()
    {
        Fake f;
        ToolFilesController c(f.rpc());
        c.refresh();
        c.requestSelect("claude/settings.json");
        QVERIFY(!c.editable());
        QCOMPARE(c.selected().value("problem").toString(), QString("Larger than 1 MiB"));
    }

    void anOldCoreWithoutTheMethodsIsAPlainMessage()
    {
        ToolFilesController c([](const QString &, const QJsonObject &, auto done) { done(fail(-32601, "method not found")); });
        c.refresh();
        QCOMPARE(c.state(), QString("unsupported"));
    }
};

QTEST_MAIN(TstInsight)
#include "tst_insight.moc"

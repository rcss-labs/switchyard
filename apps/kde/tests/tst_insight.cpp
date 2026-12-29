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
        {"id":"a","name":"Move Mongo","agent":"claude","repo":"infra","state":"running","created_at":"2026-12-20T10:00:00Z","worked_seconds":7200,"waited_seconds":1800,"pull_request":true},
        {"id":"b","name":"Upgrade add-ons","agent":"codex","repo":"infra","state":"done","created_at":"2026-12-20T10:00:00Z","worked_seconds":3600,"waited_seconds":null,"pull_request":true},
        {"id":"c","name":"Scratch idea","agent":"claude","repo":null,"state":null,"created_at":"2026-12-22T10:00:00Z","worked_seconds":null,"waited_seconds":null,"pull_request":false}]})"));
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


// ---- the sample of the Mac mockup (docs: one set of figures for every app) ----------------------------
// 4 days (19 to 22 Dec) and the 4 days before them. Opus 5.5 is listed under two dated versions and two agents, as the
// real Core records it; Haiku has no price; one entry has no model at all.
static UsageEntry entry(const char *day, const char *session, const char *model, quint64 in, quint64 out, quint64 cacheRead, quint64 cacheWrite,
                        double cost, QStringList unpriced = {})
{
    UsageEntry e;
    e.day = QDate::fromString(day, Qt::ISODate);
    e.sessionId = session;
    e.model = model;
    e.usage.inputTokens = in; e.usage.outputTokens = out; e.usage.cacheReadTokens = cacheRead; e.usage.cacheWriteTokens = cacheWrite;
    e.usage.estimatedCostUsd = cost;
    e.usage.unpricedModels = unpriced;
    return e;
}

static UsageSession listed(const char *id, const char *name, AgentKind agent)
{
    UsageSession s;
    s.id = id; s.name = name; s.agent = agent; s.repo = "infra"; s.state = SessionState::Running;
    return s;
}

static QList<UsageEntry> mockupEarlierEntries()
{
    return {entry("2026-12-16", "s1", "claude-opus-5-5", 1, 1, 1, 1, 31.77), entry("2026-12-17", "s6", "gpt-5-codex", 1, 1, 1, 1, 30.0),
            entry("2026-12-18", "s3", "claude-sonnet-5-5", 1, 1, 1, 1, 22.40)};
}

static UsageHistory mockupHistory()
{
    UsageHistory h;
    h.from = QDate(2026, 12, 19);
    h.to = QDate(2026, 12, 22);
    h.entries = {
        entry("2026-12-19", "s1", "claude-opus-5-5", 3'000'000, 800'000, 30'000'000, 2'900'000, 30.05),
        entry("2026-12-20", "s5", "claude-opus-5-5-20251101", 3'400'000, 800'000, 34'300'000, 2'900'000, 18.88),
        entry("2026-12-20", "s6", "gpt-5-codex", 7'000'000, 1'700'000, 37'300'000, 0, 35.22),
        entry("2026-12-21", "s3", "claude-sonnet-5-5", 5'400'000, 1'400'000, 38'500'000, 4'900'000, 28.70),
        entry("2026-12-21", "s4", "claude-haiku-5-5", 2'900'000, 716'800, 10'200'000, 2'600'000, 4.15),
        entry("2026-12-22", "s1", "claude-mystery-1", 10, 20, 30, 0, 0.0, {"claude-mystery-1"}),   // no price: never $0
        entry("2026-12-22", "s1", "", 10, 20, 0, 0, 1.0)};                                        // no model: not a model
    h.sessions = {listed("s1", "Move dev Mongo to DocumentDB", AgentKind::Claude), listed("s5", "Tag untagged EBS volumes", AgentKind::Claude),
                  listed("s6", "Upgrade EKS add-ons", AgentKind::Codex), listed("s3", "Review retry logic", AgentKind::Claude),
                  listed("s4", "Try out a Rust CLI idea", AgentKind::Claude)};
    return h;
}

static double contrast(const QColor &a, const QColor &b)
{
    const auto lum = [](const QColor &c) {
        const auto f = [](double x) { return x <= 0.03928 ? x / 12.92 : std::pow((x + 0.055) / 1.055, 2.4); };
        return 0.2126 * f(c.redF()) + 0.7152 * f(c.greenF()) + 0.0722 * f(c.blueF());
    };
    const double x = lum(a), y = lum(b);
    return (qMax(x, y) + 0.05) / (qMin(x, y) + 0.05);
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
private:
    QString m_stopped; // the container that has stopped, for containerController()
    std::unique_ptr<MachineController> containerController()
    {
        m_stopped.clear();
        auto c = std::make_unique<MachineController>([this](const QString &, const QJsonObject &, auto done) {
            const auto container = [](const char *id, const char *name, const char *image, const char *session, const char *relation, const char *health, double cpu,
                                      quint64 memory, const char *port, int restarts) {
                QJsonObject o{{"id", id}, {"name", name}, {"image", image}, {"relation", relation}, {"health", health},
                              {"load", QJsonObject{{"cpu_percent", cpu}, {"memory_bytes", double(memory)}, {"disk_bytes_per_second", 200000.0}, {"network_bytes_per_second", 400000.0}}},
                              {"cpu_history", QJsonArray{cpu, cpu * 2, cpu}}, {"ports", QJsonArray{port}}, {"started_at", "2026-12-22T09:00:00Z"}, {"restarts", restarts},
                              {"mounts", QJsonArray{"/x -> /app"}}, {"folder", "/w/retry"}};
                if (*session) o.insert("session_id", session);
                return o;
            };
            auto api = container("api000000001", "retry-api-1", "retry-api:dev", "s1", "own_folder", "unhealthy", 3.1, 389'000'000, "8081 -> 8080", 3);
            api.insert("project", "retry"); api.insert("service", "api"); api.insert("memory_limit_bytes", 1'073'741'824.0);
            QJsonArray list{container("pg000000001", "retry-postgres-1", "postgres:18-alpine", "s1", "own_folder", "healthy", 4.2, 625'000'000, "5433 -> 5432", 0),
                            container("jen000000001", "ci-tools-jenkins-1", "jenkins/jenkins:2.541-lts", "s2", "repository", "healthy", 2.2, 1'860'000'000, "8090 -> 8080", 0),
                            container("graf00000001", "monitoring-grafana-1", "grafana/grafana:12.3.1", "", "none", "healthy", 0.5, 215'000'000, "3000 -> 3000", 0)};
            list.insert(0, api);
            QJsonArray shown;
            for (const auto &v : list) if (v.toObject().value("id").toString() != m_stopped) shown << v;
            // The agent s2 has no session in the machine sample, so its container is listed under no known name.
            auto o = sampleMachine().toJson();
            o.insert("docker", QJsonObject{{"state", "running"}, {"name", "Docker Desktop"}, {"version", "29.1"}, {"images_bytes", 24'600'000'000.0},
                                           {"volumes_bytes", 8'100'000'000.0}, {"containers", shown}});
            done(ok(o));
        }, [](const QString &id) { Session s; s.id = id; s.name = id == "s1" ? "Review retry logic" : id; s.repoPath = id == "s2" ? "/home/x/ci-tools" : ""; s.state = SessionState::Running; return std::optional<Session>(s); });
        c->refresh();
        return c;
    }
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
        QCOMPARE(modelLabel("gpt-5-codex"), QString("GPT-5 Codex"));
        QCOMPARE(modelLabel(""), notAvailable());
        QCOMPARE(modelLabel("<unknown>"), notAvailable()); // what Core records when the model is not named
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

    void usageOfASwitchedAgentIsShownUnderEachEngine()
    {
        UsageHistory history;
        history.from = history.to = QDate(2026, 12, 28);
        history.sessions = {listed("a", "Move Mongo", AgentKind::Codex)}; // codex works now
        UsageEntry first = entry("2026-12-28", "a", "claude-opus-5-5", 100, 10, 0, 0, 3.0);
        first.agent = AgentKind::Claude;
        history.entries = {first, entry("2026-12-28", "a", "gpt-5-codex", 200, 20, 0, 0, 1.0)}; // the second names none
        const auto groups = groupUsage(history, UsageDimension::Agent, UsageMetric::Cost);
        QCOMPARE(groups.size(), 2);
        QCOMPARE(groups.at(0).value, 3.0);
        QVERIFY(groups.at(0).agent && *groups.at(0).agent == AgentKind::Claude);
        QCOMPARE(groups.at(1).value, 1.0);
        QVERIFY(groups.at(1).agent && *groups.at(1).agent == AgentKind::Codex);
        const UsageReport report = buildUsageReport(history, UsageMetric::Cost);
        QCOMPARE(report.days.size(), 1);
        QCOMPARE(report.days.first().claudeSum.value, 3.0);
        QCOMPARE(report.days.first().codexSum.value, 1.0);
        QCOMPARE(report.rows.first().cost.value_or(0), 4.0); // the total of the agent is as before
        const ModelReport models = buildModelReport(history, {});
        const ModelUsage *opus = models.model(modelLabel("claude-opus-5-5"));
        QVERIFY(opus && opus->tool && *opus->tool == AgentKind::Claude);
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
        QVERIFY(find("b").models.contains("GPT-5 Codex"));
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
            {"id":"a","name":"Move Mongo","agent":"claude","repo":"infra","state":"running","created_at":"2026-12-20T10:00:00Z","worked_seconds":null,"waited_seconds":null,"pull_request":false},
            {"id":"d","name":"No entry","agent":"codex","repo":"infra","state":"running","created_at":"2026-12-20T10:00:00Z","worked_seconds":null,"waited_seconds":null,"pull_request":false}]})").constData()));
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
        c.setSplitByModel(false);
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

    // ---- usage per model (the same rules and figures as the Mac app's ModelUsage.swift) -------------
    void modelNamesFollowTheSameRulesAsTheMacApp()
    {
        QCOMPARE(modelLabel("gpt-5-codex"), QString("GPT-5 Codex"));
        QCOMPARE(modelLabel("gpt-4o"), QString("GPT-4o"));
        QCOMPARE(modelLabel("claude-opus-5-5-20251101"), QString("Opus 5.5"));
        QCOMPARE(modelLabel("claude-opus-4-20250514"), QString("Opus 4"));
        QCOMPARE(modelLabel("claude-3-5-sonnet-20241022"), QString("3.5 Sonnet"));
        QCOMPARE(modelLabel("llama-3"), QString("llama-3")); // anything else as it is
    }

    void datedVersionsOfOneModelAreOneModelAndTheFiguresAreTheMockups()
    {
        const auto r = buildModelReport(mockupHistory(), mockupEarlierEntries());
        QStringList names;
        for (const auto &m : r.models) names << m.name;
        QCOMPARE(names, QStringList({"Opus 5.5", "GPT-5 Codex", "Sonnet 5.5", "Haiku 5.5", "Not available", "Mystery 1"})); // by cost, the unpriced one last
        const auto &opus = r.models[0];
        QCOMPARE(*opus.cost, 48.93);
        QCOMPARE(opus.input, quint64(6'400'000));
        QCOMPARE(opus.cacheRead, quint64(64'300'000));
        QCOMPARE(opus.cacheWrite, quint64(5'800'000));
        QCOMPARE(opus.output, quint64(1'600'000));
        QCOMPARE(opus.agents.size(), 2);
        QCOMPARE(opus.agents[0].name, QString("Move dev Mongo to DocumentDB"));
        QCOMPARE(*opus.agents[0].cost, 30.05);
        QCOMPARE(formatCost(opus.costPerAgent()), QString("$24.46"));
        QCOMPARE(opus.tool, std::optional<AgentKind>(AgentKind::Claude));
        QVERIFY(!r.models[1].tool || *r.models[1].tool == AgentKind::Codex);
        QCOMPARE(r.totalCost, 118.0); // with the entry that names no model
        QCOMPARE(percentText(*opus.cost / r.totalCost), QString("41%"));
        QCOMPARE(opus.tokens(), quint64(8'000'000)); // input and output
        QCOMPARE(percentText(double(opus.tokens()) / double(r.totalTokens)), QString("30%"));
        QCOMPARE(percentText(r.cacheShare()), QString("81%")); // "Read from cache"
        QCOMPARE(r.models[1].cacheWrite, quint64(0));
    }

    void aModelWithoutAPriceAndAnEntryWithoutAModelAreNeverShownAsZeroDollars()
    {
        const auto r = buildModelReport(mockupHistory(), {});
        const auto *unpriced = r.model("Mystery 1");
        QVERIFY(unpriced);
        QVERIFY(!unpriced->cost); // unknown, not 0
        QCOMPARE(formatCost(unpriced->cost), notAvailable());
        QCOMPARE(unpriced->input, quint64(10)); // its tokens are real
        // The entry without a model is one row, "Not available", so the rows add up to the total.
        const auto *nameless = r.model(notAvailable());
        QVERIFY(nameless);
        QCOMPARE(*nameless->cost, 1.0);
        QCOMPARE(r.totalCost, 118.0);
        double sum = 0;
        for (const auto &m : r.models) sum += m.cost.value_or(0);
        QCOMPARE(sum, r.totalCost);
        QCOMPARE(nameless->color, QString("#7D8790")); // always grey
    }

    // The figures the review of the GNOME app found wrong, and the rules of ModelUsage.swift.
    void aModelWithPricedAndUnpricedVersionsIsALowerBoundAndHasNoComparison()
    {
        auto h = mockupHistory();
        h.entries << entry("2026-12-21", "s3", "claude-sonnet-5-5-20260101", 10, 10, 0, 0, 0.0, {"claude-sonnet-5-5-20260101"}); // a version with no price
        const auto r = buildModelReport(h, mockupEarlierEntries());
        const auto *sonnet = r.model("Sonnet 5.5");
        QVERIFY(sonnet->costIsLowerBound);
        QCOMPARE(*sonnet->cost, 28.70); // what was priced
        // An earlier period with an unpriced entry gives no comparison, neither for the model nor for all.
        auto before = mockupEarlierEntries();
        before << entry("2026-12-18", "s3", "claude-sonnet-5-5", 1, 1, 0, 0, 0.0, {"claude-sonnet-5-5"});
        const auto partly = buildModelReport(mockupHistory(), before);
        QVERIFY(!partly.previousCost);
        QVERIFY(!partly.model("Sonnet 5.5")->previousCost);
        QVERIFY(partly.model("Opus 5.5")->previousCost); // the other models still compare
    }

    void anAgentWhoseModelHasNoPriceHasNoCostAndTokensAreInputAndOutputEverywhere()
    {
        const auto r = buildModelReport(mockupHistory(), {});
        const auto *mystery = r.model("Mystery 1");
        QVERIFY(!mystery->agents.first().cost); // not $0.00
        QCOMPARE(mystery->agents.first().tokens, quint64(30)); // 10 + 20, not the cache
        QCOMPARE(mystery->days.last().tokens, quint64(30) + 0);
        quint64 sum = 0;
        for (const auto &m : r.models) sum += m.tokens();
        QCOMPARE(r.totalTokens, sum);
        QCOMPARE(r.model("Opus 5.5")->allTokens(), quint64(6'400'000 + 1'600'000 + 64'300'000 + 5'800'000)); // only for what its tokens were
    }

    void theToolIsNotNamedWhenUnknownAndBothOnlyWhenBothUsedTheModel()
    {
        auto h = mockupHistory();
        h.sessions.clear(); // every agent is gone
        const auto gone = buildModelReport(h, {});
        QVERIFY(!gone.model("Opus 5.5")->tool);
        QVERIFY(!gone.model("Opus 5.5")->usedByBothTools);
        auto both = mockupHistory();
        both.entries << entry("2026-12-20", "s6", "claude-opus-5-5", 1, 1, 0, 0, 1.0); // a Codex agent ran it too
        const auto r = buildModelReport(both, {});
        QVERIFY(r.model("Opus 5.5")->usedByBothTools);
        QVERIFY(!r.model("Opus 5.5")->tool);
        QVERIFY(!r.model("GPT-5 Codex")->usedByBothTools);
    }

    void containersWithoutReadingsAreNotSummedAs0PercentOrZeroBytes()
    {
        MachineContainer a, b;
        a.name = "a"; b.name = "b"; // no load at all
        const QString none = containerSummary({a, b});
        QVERIFY2(!none.contains("0%") && !none.contains("0 B"), qPrintable(none));
        QVERIFY(none.contains(notAvailable()));
        b.load.cpuPercent = 4.0; b.load.memoryBytes = 500'000'000;
        QCOMPARE(containerSummary({a, b}), QString("2 containers \u00b7 4% \u00b7 500.0 MB")); // the one with a reading is all that is summed
    }

    void theComparisonUsesTheEarlierPeriodOnlyAndSaysNothingWithoutOne()
    {
        const auto r = buildModelReport(mockupHistory(), mockupEarlierEntries());
        QCOMPARE(*r.previousCost, 84.17);
        QCOMPARE(comparisonText(117.0, r.previousCost, 4), QString("39% more than before")); // the figure of the mockup
        QCOMPARE(comparisonText(*r.models[0].cost, r.models[0].previousCost, 4), QString("54% more than before"));
        QCOMPARE(comparisonText(10.0, 20.0, 4), QString("50% less than before"));
        QCOMPARE(comparisonText(10.0, 10.0, 4), QString("same as before"));
        QVERIFY(comparisonText(10.0, 0.0, 4).isEmpty());
        QVERIFY(comparisonText(10.0, std::nullopt, 4).isEmpty());
        const auto alone = buildModelReport(mockupHistory(), {});
        QVERIFY(!alone.previousCost);
        QVERIFY(!alone.models[0].previousCost);
        // A model that was not used before has 0 before, and no comparison is made from 0.
        QVERIFY(!r.model("Haiku 5.5")->previousCost);
        QVERIFY(comparisonText(*r.model("Haiku 5.5")->cost, r.model("Haiku 5.5")->previousCost, 4).isEmpty());
    }

    void everyDayOfThePeriodIsListedForEachModelForTheBars()
    {
        const auto r = buildModelReport(mockupHistory(), {});
        QCOMPARE(r.models[0].days.size(), 4);
        QCOMPARE(r.models[0].days[0].cost, 30.05);
        QCOMPARE(r.models[0].days[1].cost, 18.88);
        QCOMPARE(r.models[0].days[2].cost, 0.0);
    }

    void aModelTakesTheColourOfItsFamilyAndASecondOfTheFamilyAndOthersTakeSpareOnes()
    {
        const auto r = buildModelReport(mockupHistory(), {});
        QCOMPARE(r.model("Opus 5.5")->color, QString("#D96500"));
        QCOMPARE(r.model("GPT-5 Codex")->color, QString("#2F7FE0"));
        QCOMPARE(r.model("Sonnet 5.5")->color, QString("#1F9D8B"));
        QCOMPARE(r.model("Haiku 5.5")->color, QString("#A869D6"));
        QCOMPARE(r.model("Mystery 1")->color, QString("#C2477F")); // not of a family: the first spare one
        QCOMPARE(r.model(notAvailable())->color, QString("#7D8790"));
        // A second model of a family, the costliest taking the family colour; then spare colours, then grey.
        auto h = mockupHistory();
        h.entries << entry("2026-12-22", "s1", "claude-opus-4-1", 1, 1, 0, 0, 5.0) << entry("2026-12-22", "s1", "claude-opus-3", 1, 1, 0, 0, 2.0)
                  << entry("2026-12-22", "s1", "claude-opus-2", 1, 1, 0, 0, 1.5);
        const auto more = buildModelReport(h, {});
        QCOMPARE(more.model("Opus 5.5")->color, QString("#D96500")); // the costliest of the family
        QCOMPARE(more.model("Opus 4.1")->color, QString("#C2477F"));
        QCOMPARE(more.model("Opus 3")->color, QString("#6B7A1F"));
        QCOMPARE(more.model("Opus 2")->color, QString("#7D8790")); // none left
        for (const auto &m : more.models) { // legible on Breeze Light and Breeze Dark: 3 to 1 for graphics
            QVERIFY2(contrast(QColor(m.color), QColor("#fcfcfc")) >= 3.0, qPrintable(m.name + m.color));
            QVERIFY2(contrast(QColor(m.color), QColor("#232629")) >= 3.0, qPrintable(m.name + m.color));
        }
    }

    // ---- containers --------------------------------------------------------------------------------
    void containersAreGroupedByAgentAndTheOnesWithoutAgentComeLast()
    {
        QList<MachineContainer> list;
        const auto add = [&](const char *name, const char *session, ContainerRelation rel, double cpu) {
            MachineContainer c; c.id = name; c.name = name; c.sessionId = session; c.relation = rel; c.load.cpuPercent = cpu; c.load.memoryBytes = 1'000'000'000; list << c;
        };
        add("grafana", "", ContainerRelation::None, 0.5);
        add("pg", "s3", ContainerRelation::OwnFolder, 4.2);
        add("api", "s3", ContainerRelation::OwnFolder, 3.1);
        add("jenkins", "s2", ContainerRelation::Repository, 2.2);
        add("prom", "", ContainerRelation::None, 1.1);
        auto groups = groupContainers(list, ContainerFilter::All);
        QCOMPARE(groups.size(), 3);
        QCOMPARE(groups[0].sessionId, QString("s3")); // first seen first
        QCOMPARE(groups[1].sessionId, QString("s2"));
        QVERIFY(groups[2].sessionId.isEmpty()); // "Not from an agent" last, though it was seen first
        QCOMPARE(groups[2].items[0].name, QString("prom")); // busiest first inside a group
        QCOMPARE(containerSummary(groups[0].items), QString("2 containers · 7% · 2.0 GB"));
        QCOMPARE(containerSummary(groups[1].items), QString("1 container · 2% · 1.0 GB"));
        QCOMPARE(groupContainers(list, ContainerFilter::Agents).size(), 2);
        QCOMPARE(groupContainers(list, ContainerFilter::Others).size(), 1);
        QCOMPARE(groupContainers({}, ContainerFilter::All).size(), 0);
    }

    void upForAndPercentsReadLikeTheMacApp()
    {
        const QDateTime now(QDate(2026, 12, 22), QTime(12, 0), QTimeZone::UTC);
        QCOMPARE(upFor(now.addSecs(-42 * 60), now), QString("42 min"));
        QCOMPARE(upFor(now.addSecs(-6 * 3600), now), QString("6 h"));
        QCOMPARE(upFor(now.addSecs(-4 * 86400), now), QString("4 days"));
        QCOMPARE(upFor(QDateTime(), now), notAvailable());
        QCOMPARE(formatLoadPercent(0.4), QString("0.4%"));
        QCOMPARE(formatLoadPercent(0.0), QString("0%"));
        QCOMPARE(formatLoadPercent(14.2), QString("14%"));
        QCOMPARE(formatLoadPercent(std::nullopt), notAvailable());
    }

    void whyAContainerBelongsToAnAgentIsSaidPlainly()
    {
        QCOMPARE(containerWhy(ContainerRelation::OwnFolder, ""), QString("Started from this agent's own folder."));
        QVERIFY(containerWhy(ContainerRelation::Repository, "ci-tools").contains("ci-tools repository"));
        QVERIFY(containerWhy(ContainerRelation::Repository, "ci-tools").contains("You may have started it yourself."));
        QVERIFY(containerWhy(ContainerRelation::Repository, "").contains("the repository this agent works in"));
        QCOMPARE(containerWhy(ContainerRelation::None, ""), QString("No agent's folder or repository is behind it."));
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
        // The days asked for, and twice as many for the comparison with the time before.
        QCOMPARE(calls, QStringList({"usage.history:30", "usage.history:60", "usage.history:90", "usage.history:180"}));
        c.setMetric("tokens"); // no new call: same data, other figures
        QCOMPARE(calls.size(), 4);
        QCOMPARE(c.figures().size(), 5);
        QVERIFY(c.summary().startsWith("Tokens per day"));
        QCOMPARE(c.rows()->rowCount(), 3);
    }

    void usageAsksTwiceTheDaysForTheComparisonAtMost366AndNothingWhenThereIsNoRoom()
    {
        QStringList calls;
        UsageController c([&](const QString &, const QJsonObject &params, auto done) {
            calls << QString::number(params.value("days").toInt());
            done(ok(mockupHistory().toJson()));
        });
        c.setDays(183);
        c.setDays(184); // twice that is more than 366: the time before cannot be known in full, so it is not asked for
        c.setDays(366);
        QCOMPARE(calls, QStringList({"183", "366", "184", "366"}));
        QVERIFY(c.figures().at(0).toMap().value("note").toString().contains("last 366 days"));
    }

    void theEarlierPeriodOnlyAddsTheComparisonAndChangesNoOtherFigure()
    {
        // What Core answers for twice the days: the same entries and earlier ones, with the times of the sessions counted over all of it.
        const auto rpc = [](bool withEarlier) {
            return [withEarlier](const QString &, const QJsonObject &params, auto done) {
                auto h = mockupHistory();
                h.entries.removeIf([](const UsageEntry &e) { return e.model == "claude-mystery-1" || e.model.isEmpty(); }); // an unpriced model makes the note another one; one without a model is in the total
                if (params.value("days").toInt() == 8) {
                    if (!withEarlier) { done(fail(-32603, "busy")); return; }
                    h.from = QDate(2026, 12, 15);
                    h.entries = mockupEarlierEntries() + h.entries;
                    for (auto &x : h.sessions) { x.workedSeconds = 99 * 3600; x.waitedSeconds = 50 * 3600; }
                } else {
                    for (auto &x : h.sessions) { x.workedSeconds = 3600; x.waitedSeconds = 1800; }
                }
                done(ok(h.toJson()));
            };
        };
        UsageController with(rpc(true)), without(rpc(false));
        with.setDays(4);
        without.setDays(4);
        const auto figures = [](const UsageController &c) { QStringList v; for (const auto &f : c.figures()) v << f.toMap().value("label").toString() + "=" + f.toMap().value("value").toString(); return v; };
        QCOMPARE(figures(with), figures(without));
        QCOMPARE(with.figures().at(3).toMap().value("value").toString(), QString("5.0 h")); // worked: the 4 days asked for, not the 8
        QCOMPARE(with.rows()->index(0, 5).data(RowsModel::TextRole).toString(), without.rows()->index(0, 5).data(RowsModel::TextRole).toString());
        QCOMPARE(with.facts(), without.facts());
        QCOMPARE(with.groups(), without.groups());
        QCOMPARE(with.figures().at(0).toMap().value("note").toString(), QString("39% more than before"));
        QCOMPARE(without.figures().at(0).toMap().value("note").toString(), QString("last 4 days")); // nothing to compare with
    }

    void aPartlyUnpricedModelAndTheCostFactsAreShownAsAtLeastAndNeverWithAComparison()
    {
        UsageController c([](const QString &, const QJsonObject &params, auto done) {
            auto h = mockupHistory();
            h.entries << entry("2026-12-21", "s3", "claude-sonnet-5-5-20260101", 10, 10, 0, 0, 0.0, {"claude-sonnet-5-5-20260101"});
            if (params.value("days").toInt() == 8) { h.from = QDate(2026, 12, 15); h.entries = mockupEarlierEntries() + h.entries; }
            done(ok(h.toJson()));
        });
        c.setDays(4);
        auto *rows = c.modelRows();
        QString sonnetCost;
        for (int i = 0; i < rows->rowCount(); ++i)
            if (rows->index(i, 0).data(RowsModel::TextRole).toString() == "Sonnet 5.5") sonnetCost = rows->index(i, 2).data(RowsModel::TextRole).toString();
        QCOMPARE(sonnetCost, QString("at least $28.70"));
        c.setSelectedModel("Sonnet 5.5");
        QVERIFY(!c.modelDetail().value("summary").toString().contains("It cost")); // no comparison from a partly priced side
        QCOMPARE(c.modelDetail().value("averageCost").toString(), QString("at least $28.70"));
        for (const auto &f : c.costFacts()) QVERIFY2(f.toMap().value("value").toString().contains("at least "), qPrintable(f.toMap().value("name").toString()));
        QVERIFY(c.figures().at(0).toMap().value("note").toString().contains("no price")); // the tile says it too
    }

    void theModelsTableDetailAndFiguresOfTheMockup()
    {
        UsageController c([](const QString &, const QJsonObject &params, auto done) {
            auto h = mockupHistory();
            if (params.value("days").toInt() == 8) { h.from = QDate(2026, 12, 15); h.entries = mockupEarlierEntries() + h.entries; }
            done(ok(h.toJson()));
        });
        c.setDays(4);
        QVERIFY(c.splitByModel()); // By model first
        QVERIFY(c.showModels());
        auto *rows = c.modelRows();
        QCOMPARE(rows->rowCount(), 6); // four models, the one without a price and the entry that names none
        const auto text = [&](int row, int col) { return rows->index(row, col).data(RowsModel::TextRole).toString(); };
        QStringList header;
        for (int i = 0; i < rows->columnCount(); ++i) header << rows->headerData(i, Qt::Horizontal).toString();
        QCOMPARE(header, QStringList({"Model", "Per day", "Cost", "Share", "New input", "From cache", "To cache", "Output", "Agents"}));
        QCOMPARE(text(0, 0), QString("Opus 5.5"));
        QCOMPARE(text(0, 2), QString("$48.93"));
        QCOMPARE(text(0, 3), QString("41%")); // of 118.00, with the entry that names no model
        QCOMPARE(text(0, 4), QString("6.4M"));
        QCOMPARE(text(0, 5), QString("64.3M"));
        QCOMPARE(text(0, 6), QString("5.8M"));
        QCOMPARE(text(0, 7), QString("1.6M"));
        QCOMPARE(text(0, 8), QString("2"));
        QCOMPARE(text(1, 6), QString("\u2013")); // GPT-5 Codex wrote nothing to the cache
        QCOMPARE(text(3, 7), QString("716.8k"));
        QCOMPARE(text(4, 0), notAvailable()); // the entry that names no model, with its own cost
        QCOMPARE(text(4, 2), QString("$1.00"));
        QCOMPARE(text(5, 2), notAvailable()); // no price: not $0
        QCOMPARE(text(5, 3), notAvailable());
        QCOMPARE(rows->index(0, 0).data(RowsModel::MarkRole).toString(), QString("#D96500"));
        QCOMPARE(c.figures().at(2).toMap().value("label").toString(), QString("Read from cache"));
        QCOMPARE(c.figures().at(2).toMap().value("value").toString(), QString("81%"));
        QCOMPARE(c.figures().at(2).toMap().value("note").toString(), QString("of what the models read"));
        // The first model is chosen, and the choice survives a new answer.
        auto d = c.modelDetail();
        QCOMPARE(d.value("name").toString(), QString("Opus 5.5"));
        QCOMPARE(d.value("tool").toString(), QString("Claude Code"));
        QCOMPARE(d.value("summary").toString(), QString("41% of the cost with 30% of the tokens. It cost 54% more than the 4 days before."));
        QCOMPARE(d.value("busiest").toMap().value("label").toString(), QString("19 Dec"));
        QCOMPARE(d.value("busiest").toMap().value("text").toString(), QString("$30.05"));
        QCOMPARE(d.value("agentsCount").toString(), QString("2"));
        QCOMPARE(d.value("averageCost").toString(), QString("$24.46"));
        const auto parts = d.value("parts").toList();
        QCOMPARE(parts.size(), 4);
        QCOMPARE(parts[0].toMap().value("name").toString(), QString("Read from cache"));
        QCOMPARE(parts[0].toMap().value("text").toString(), QString("64.3M"));
        QCOMPARE(parts[0].toMap().value("share").toString(), QString("82%"));
        QCOMPARE(parts[3].toMap().value("share").toString(), QString("2%"));
        QCOMPARE(d.value("topAgents").toList().first().toMap().value("text").toString(), QString("$30.05"));
        c.setSelectedModel("GPT-5 Codex");
        QCOMPARE(c.modelDetail().value("name").toString(), QString("GPT-5 Codex"));
        c.refresh();
        QCOMPARE(c.modelDetail().value("name").toString(), QString("GPT-5 Codex"));
        c.setSelectedModel("A model that is gone");
        QCOMPARE(c.modelDetail().value("name").toString(), QString("Opus 5.5")); // not found: the first
        // A model without a price says so and gives no comparison.
        c.setSelectedModel("Mystery 1");
        QVERIFY(c.modelDetail().value("summary").toString().contains("No price is known for it."));
        QCOMPARE(c.modelDetail().value("averageCost").toString(), notAvailable());
    }

    void theChartIsSplitByModelOrByToolAndEveryDayAddsUp()
    {
        UsageController c([](const QString &, const QJsonObject &, auto done) { done(ok(mockupHistory().toJson())); });
        c.setDays(4);
        auto legend = c.legend();
        QCOMPARE(legend.first().toMap().value("label").toString(), QString("Opus 5.5"));
        QCOMPARE(legend.first().toMap().value("text").toString(), QString("$48.93"));
        QCOMPARE(legend.first().toMap().value("color").toString(), QString("#D96500"));
        const auto day = c.chart().at(1).toMap(); // 20 Dec: Opus 18.88 and GPT 35.22
        const auto segments = day.value("segments").toList();
        QCOMPARE(segments.size(), 2);
        QCOMPARE(segments[0].toMap().value("color").toString(), QString("#D96500"));
        QCOMPARE(segments[0].toMap().value("bottom").toDouble(), 0.0);
        QVERIFY(qFuzzyCompare(segments[1].toMap().value("bottom").toDouble(), segments[0].toMap().value("height").toDouble()));
        QCOMPARE(c.dayInfo(1).value("m:Opus 5.5").toString(), QString("$18.88"));
        c.setSplitByModel(false);
        QVERIFY(!c.showModels());
        QCOMPARE(c.legend().first().toMap().value("label").toString(), QString("Claude Code"));
        QCOMPARE(c.chart().at(1).toMap().value("segments").toList().first().toMap().value("color").toString(), QString("claude"));
        c.setSplitByModel(true);
        c.setMetric("tokens");
        QCOMPARE(c.legend().first().toMap().value("text").toString(), QString("8.0M")); // input and output, as everywhere; the cache is only under "What its tokens were"
        // Without any entry that names a model, the split by model has nothing to show and the tool split is drawn.
        UsageController old([](const QString &, const QJsonObject &, auto done) {
            auto h = mockupHistory();
            for (auto &e : h.entries) e.model.clear();
            done(ok(h.toJson()));
        });
        old.setDays(4);
        QVERIFY(!old.showModels());
        QCOMPARE(old.modelRows()->rowCount(), 1); // only "Not available", and the panel is not shown
        QCOMPARE(old.legend().first().toMap().value("label").toString(), QString("Claude Code"));
    }

    void whatWasDoneGivesTheMockupsCostsPerPullRequestHourAndDay()
    {
        UsageController c([](const QString &, const QJsonObject &, auto done) {
            auto h = mockupHistory();
            h.sessions[0].pullRequest = true; h.sessions[1].pullRequest = true; h.sessions[2].pullRequest = true;
            h.sessions[0].workedSeconds = 75 * 3600;
            done(ok(h.toJson()));
        });
        c.setDays(4);
        QStringList names;
        for (const auto &f : c.facts()) names << f.toMap().value("name").toString();
        QCOMPARE(names, QStringList({"Agents finished", "Pull requests opened"}));
        const auto costs = c.costFacts();
        QCOMPARE(costs.size(), 4);
        QCOMPARE(costs[0].toMap().value("name").toString(), QString("Average per day"));
        QCOMPARE(costs[0].toMap().value("value").toString(), QString("at least $29.50")); // 118.00 / 4; a model has no price in this history, so it is at least this much
        QCOMPARE(costs[1].toMap().value("name").toString(), QString("Cost per pull request"));
        QCOMPARE(costs[1].toMap().value("value").toString(), QString("at least $39.33"));
        QCOMPARE(costs[2].toMap().value("name").toString(), QString("Cost per hour worked"));
        QCOMPARE(costs[3].toMap().value("name").toString(), QString("Most expensive day"));
        QCOMPARE(costs[3].toMap().value("value").toString(), QString("20 Dec, at least $54.10"));
        c.setMetric("tokens"); // the costs stay costs
        QCOMPARE(c.costFacts().at(3).toMap().value("value").toString(), QString("20 Dec, at least $54.10"));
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
    // ---- containers on the machine screen ----------------------------------------------------------
    void dockerAppearsOnlyWhenCoreSaysSoAndSaysWhyNothingIsListed()
    {
        const auto status = [](const QJsonValue &docker) {
            auto o = sampleMachine().toJson();
            if (!docker.isNull()) o.insert("docker", docker);
            return o;
        };
        const auto make = [&](const QJsonValue &docker) {
            auto c = std::make_unique<MachineController>([=](const QString &, const QJsonObject &, auto done) { done(ok(status(docker))); },
                                                        [](const QString &id) { Session s; s.id = id; s.name = id; return std::optional<Session>(s); });
            c->refresh();
            return c;
        };
        const auto older = make(QJsonValue());   // an older Core: no docker at all
        QCOMPARE(older->dockerState(), QString("none"));
        QVERIFY(older->containerGroups().isEmpty());
        QVERIFY(older->dockerFacts().isEmpty());
        QVERIFY(older->containersMessage().isEmpty());
        QCOMPARE(older->sessions()->columnCount(), 7); // and no column about containers
        const auto absent = make(QJsonObject{{"state", "not_installed"}});
        QCOMPARE(absent->dockerState(), QString("none"));
        QVERIFY(absent->containersMessage().isEmpty()); // nothing shown
        QCOMPARE(absent->sessions()->columnCount(), 7);
        const auto stopped = make(QJsonObject{{"state", "not_running"}});
        QCOMPARE(stopped->dockerState(), QString("not_running"));
        QCOMPARE(stopped->containersMessage(), QString("Docker is not running."));
        QVERIFY(stopped->dockerFacts().isEmpty());
        const auto unknown = make(QJsonObject{{"state", "something_new"}}); // treated as not running
        QCOMPARE(unknown->containersMessage(), QString("Docker is not running."));
        const auto denied = make(QJsonObject{{"state", "no_access"}});
        QCOMPARE(denied->dockerState(), QString("no_access"));
        QVERIFY(denied->containersMessage().contains("This account may not use Docker."));
        QVERIFY(denied->containersMessage().contains("docker group"));
        QVERIFY(!denied->containersMessage().contains("sudo")); // no command to paste
        const auto empty = make(QJsonObject{{"state", "running"}, {"name", "Docker Desktop"}, {"version", "29.1"}, {"containers", QJsonArray()}});
        QCOMPARE(empty->dockerState(), QString("running"));
        QCOMPARE(empty->containersMessage(), QString("No containers are running."));
        QVERIFY(empty->containerGroups().isEmpty());
        QCOMPARE(empty->dockerEngine(), QString("Docker Desktop 29.1"));
    }

    void containersAreGroupedUnderTheirAgentAndTheDockerPanelAddsThemUp()
    {
        auto c = containerController();
        QCOMPARE(c->dockerState(), QString("running"));
        const auto groups = c->containerGroups();
        QCOMPARE(groups.size(), 3);
        QCOMPARE(groups[0].toMap().value("title").toString(), QString("Review retry logic"));
        QCOMPARE(groups[0].toMap().value("summary").toString(), QString("2 containers \u00b7 7% \u00b7 1.0 GB"));
        QCOMPARE(groups[1].toMap().value("title").toString(), QString("s2")); // an agent Core lists but this app has no name for
        QCOMPARE(groups[2].toMap().value("title").toString(), QString("Not from an agent"));
        QCOMPARE(c->containerSummary(), QString("4 containers \u00b7 10% \u00b7 3.1 GB"));
        auto *first = c->containerGroupModel(0);
        QCOMPARE(first->rowCount(), 2);
        QCOMPARE(first->rowId(0), QString("pg000000001")); // the busiest first
        QStringList header;
        for (int i = 0; i < first->columnCount(); ++i) header << first->headerData(i, Qt::Horizontal).toString();
        QCOMPARE(header, QStringList({"Container", "State", "Image", "Last hour", "Now", "Memory", "Ports", "Up for"}));
        const auto text = [&](int col) { return first->index(0, col).data(RowsModel::TextRole).toString(); };
        QCOMPARE(text(0), QString("retry-postgres-1"));
        QCOMPARE(text(1), QString("Healthy"));
        QCOMPARE(text(2), QString("postgres:18-alpine"));
        QCOMPARE(text(4), QString("4%"));
        QCOMPARE(text(6), QString("5433")); // the published port, not "5433 -> 5432"
        QCOMPARE(c->containerGroupModel(2)->index(0, 4).data(RowsModel::TextRole).toString(), QString("0.5%"));
        QCOMPARE(c->containerGroupModel(0)->index(1, 1).data(RowsModel::TextRole).toString(), QString("Unhealthy"));
        QCOMPARE(c->dockerFacts().at(0).toMap().value("value").toString(), QString("4 (3 from agents)"));
        QCOMPARE(c->dockerFacts().at(1).toMap().value("value").toString(), QString("10%"));
        QCOMPARE(c->dockerFacts().at(3).toMap().value("value").toString(), QString("24.6 GB"));
        QCOMPARE(c->dockerFacts().at(4).toMap().value("name").toString(), QString("Volumes on disk"));
        // Sessions get a column of their own.
        QCOMPARE(c->sessions()->columnCount(), 8);
        QCOMPARE(c->sessions()->headerData(6, Qt::Horizontal).toString(), QString("Containers"));
        QCOMPARE(c->sessions()->index(c->sessions()->rowOfId("s1"), 6).data(RowsModel::TextRole).toString(), QString("2"));
        QCOMPARE(c->sessions()->index(c->sessions()->rowOfId("s2"), 6).data(RowsModel::TextRole).toString(), QString("1"));
        // The agent's own containers, for the panel "Its containers".
        c->select("s1");
        QCOMPARE(c->agentContainers().size(), 2);
        QCOMPARE(c->agentContainers().at(0).toMap().value("text").toString(), QString("4% \u00b7 625.0 MB"));
        c->setContainerFilter("others");
        QCOMPARE(c->containerGroups().size(), 1);
        QCOMPARE(c->containerSummary(), QString("1 container \u00b7 0.5% \u00b7 215.0 MB"));
        c->setContainerFilter("agents");
        QCOMPARE(c->containerGroups().size(), 2);
        QCOMPARE(c->containerGroups()[0].toMap().value("title").toString(), QString("Review retry logic"));
    }

    void aContainerIsChosenForItsDetailAndTheChoiceSurvivesAnAnswerAndGoesWhenItStops()
    {
        auto c = containerController();
        QSignalSpy changed(c.get(), &MachineController::selectedContainerChanged);
        c->selectContainer("api000000001");
        QCOMPARE(c->selectedContainerId(), QString("api000000001"));
        QCOMPARE(c->selectedId(), QString("s1")); // its agent is chosen too
        auto d = c->containerDetail();
        QCOMPARE(d.value("name").toString(), QString("retry-api-1"));
        QCOMPARE(d.value("healthLabel").toString(), QString("Unhealthy"));
        QCOMPARE(d.value("agentName").toString(), QString("Review retry logic"));
        QCOMPARE(d.value("why").toString(), QString("Started from this agent's own folder."));
        const auto fact = [&](const QString &name) { for (const auto &f : d.value("facts").toList()) if (f.toMap().value("name") == name) return f.toMap().value("value").toString(); return QString("-"); };
        QCOMPARE(fact("Processor"), QString("3%"));
        QCOMPARE(fact("Memory"), QString("389.0 MB of 1.1 GB"));
        QCOMPARE(fact("Restarted"), QString("3 times"));
        QCOMPARE(fact("Network"), QString("400.0 kB/s"));
        QStringList names;
        for (const auto &x : d.value("details").toList()) names << x.toMap().value("name").toString();
        QCOMPARE(names, QStringList({"Image", "Compose project", "Ports", "Started from", "Folders it uses", "ID"}));
        QCOMPARE(d.value("details").toList().at(2).toMap().value("values").toStringList(), QStringList({"8081 \u2192 8080"}));
        QCOMPARE(d.value("details").toList().at(1).toMap().value("values").toStringList(), QStringList({"retry, service api"}));
        // A new answer with the same container: still chosen, and nothing flickers away.
        const int before = changed.count();
        c->refresh();
        QCOMPARE(c->selectedContainerId(), QString("api000000001"));
        QCOMPARE(changed.count(), before);
        // Choosing an agent in the table leaves the container.
        c->select("s1");
        QVERIFY(c->selectedContainerId().isEmpty());
        QVERIFY(c->containerDetail().isEmpty());
        // The container stops: the detail goes cleanly, the agent stays chosen.
        c->selectContainer("api000000001");
        m_stopped = "api000000001";
        c->refresh();
        QVERIFY(c->selectedContainerId().isEmpty());
        QVERIFY(c->containerDetail().isEmpty());
        QCOMPARE(c->selectedId(), QString("s1"));
        c->selectContainer("api000000001"); // a container that is not there cannot be chosen
        QVERIFY(c->selectedContainerId().isEmpty());
    }

    void aContainerOfNoAgentShowsNoAgentAndTheRepositoryRelationSaysYouMayHaveStartedIt()
    {
        auto c = containerController();
        c->selectContainer("graf00000001");
        auto d = c->containerDetail();
        QVERIFY(d.value("agentId").toString().isEmpty());
        QCOMPARE(d.value("why").toString(), QString("No agent's folder or repository is behind it."));
        c->selectContainer("jen000000001");
        QCOMPARE(c->containerDetail().value("agentId").toString(), QString("s2"));
        QVERIFY(c->containerDetail().value("why").toString().contains("You may have started it yourself."));
    }

    void dockerTextIsKeptAsItIsSoItCanBeShownAsPlainText()
    {
        MachineController c([](const QString &, const QJsonObject &, auto done) {
            auto o = sampleMachine().toJson();
            o.insert("docker", QJsonObject{{"state", "running"}, {"containers", QJsonArray{QJsonObject{{"id", "x"}, {"name", "<b>bold</b>"}, {"image", "<img src=x>"}}}}});
            done(ok(o));
        }, [](const QString &) { return std::optional<Session>(); });
        c.refresh();
        QCOMPARE(c.containerGroupModel(0)->index(0, 0).data(RowsModel::TextRole).toString(), QString("<b>bold</b>")); // no markup is made of it, none is removed
    }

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

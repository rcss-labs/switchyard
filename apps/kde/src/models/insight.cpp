#include "models/agentkinds.h"
#include "insight.h"

#include "listmodels.h"

#include <QMap>
#include <QSet>
#include <algorithm>
#include <cmath>

namespace sy {

// ---- text ---------------------------------------------------------------------------------------------

QString formatCost(std::optional<double> usd) { return usd ? QStringLiteral("$") + QString::number(*usd, 'f', 2) : notAvailable(); }

QString formatCount(std::optional<double> value)
{
    if (!value) return notAvailable();
    const double tokens = *value;
    if (tokens >= 1e6) return QString::number(tokens / 1e6, 'f', 1) + QLatin1String("M");
    if (tokens >= 1e3) return QString::number(tokens / 1e3, 'f', 1) + QLatin1String("k");
    return QString::number(qint64(tokens));
}

QString formatHours(std::optional<quint64> seconds)
{
    if (!seconds) return notAvailable();
    return QString::number(double(*seconds) / 3600.0, 'f', 1) + QLatin1String(" h");
}

QString formatBytes(std::optional<quint64> bytes)
{
    if (!bytes) return notAvailable();
    const double b = double(*bytes);
    if (b >= 1e12) return QString::number(b / 1e12, 'f', 1) + QLatin1String(" TB");
    if (b >= 1e9) return QString::number(b / 1e9, 'f', 1) + QLatin1String(" GB");
    if (b >= 1e6) return QString::number(b / 1e6, 'f', 1) + QLatin1String(" MB");
    if (b >= 1e3) return QString::number(b / 1e3, 'f', 0) + QLatin1String(" kB");
    return QString::number(*bytes) + QLatin1String(" B");
}

QString formatRate(std::optional<double> bytesPerSecond)
{
    if (!bytesPerSecond) return notAvailable();
    const double b = *bytesPerSecond;
    if (b >= 1e9) return QString::number(b / 1e9, 'f', 1) + QLatin1String(" GB/s");
    if (b >= 1e6) return QString::number(b / 1e6, 'f', 1) + QLatin1String(" MB/s");
    if (b >= 1e3) return QString::number(b / 1e3, 'f', 1) + QLatin1String(" kB/s");
    return QString::number(b, 'f', 0) + QLatin1String(" B/s");
}

QString formatPercent(std::optional<double> percent)
{
    if (!percent) return notAvailable();
    return QString::number(qRound(*percent)) + QLatin1String("%");
}

// Core calls the model "<unknown>" when the agent's own record does not name it.
static bool hasModel(const QString &id) { return !id.isEmpty() && id != QLatin1String("<unknown>"); }

QString modelLabel(const QString &id)
{
    if (!hasModel(id)) return notAvailable();
    const auto isDate = [](const QString &p) { return p.size() == 8 && std::all_of(p.begin(), p.end(), [](QChar c) { return c.isDigit(); }); };
    const auto isNumber = [](const QString &p) { return !p.isEmpty() && std::all_of(p.begin(), p.end(), [](QChar c) { return c.isDigit(); }); };
    const auto words = [&](const QStringList &parts) {
        QStringList out, numbers;
        const auto flush = [&] { if (!numbers.isEmpty()) out << numbers.join('.'); numbers.clear(); };
        for (const QString &p : parts) {
            if (isDate(p)) continue;
            if (isNumber(p)) { numbers << p; continue; }
            flush();
            out << p.left(1).toUpper() + p.mid(1);
        }
        flush();
        return out.join(' ');
    };
    const QStringList parts = id.split('-', Qt::SkipEmptyParts);
    if (id.startsWith(QLatin1String("claude-")) && parts.size() > 1) return words(parts.mid(1));
    if (id.startsWith(QLatin1String("gpt-")) && parts.size() > 1) return QLatin1String("GPT-") + words(parts.mid(1));
    return id;
}

QString percentText(std::optional<double> fraction)
{
    return fraction ? QString::number(qint64(std::llround(*fraction * 100))) + QLatin1String("%") : notAvailable();
}

QString comparisonText(std::optional<double> now, std::optional<double> before, int)
{
    if (!now || !before || !(*before > 0)) return {};
    const qint64 change = std::llround((*now - *before) / *before * 100);
    if (change == 0) return QStringLiteral("same as before");
    return QStringLiteral("%1% %2 than before").arg(qAbs(change)).arg(change > 0 ? "more" : "less");
}

QString agentLabel(AgentKind agent) { return agent_kinds::name(agent); }

// ---- usage --------------------------------------------------------------------------------------------

double entryValue(const TokenUsage &usage, UsageMetric metric)
{
    return metric == UsageMetric::Cost ? usage.estimatedCostUsd : double(usage.inputTokens + usage.outputTokens);
}

std::optional<double> UsageReport::claudeTotal() const { const auto sum = claudeSum(); return metricKnown() && sum.isKnown() ? std::optional<double>(sum.value) : std::nullopt; }
std::optional<double> UsageReport::codexTotal() const { const auto sum = codexSum(); return metricKnown() && sum.isKnown() ? std::optional<double>(sum.value) : std::nullopt; }
Sum UsageReport::claudeSum() const { Sum s; for (const auto &d : days) s.add(d.claudeSum); return s; }
Sum UsageReport::codexSum() const { Sum s; for (const auto &d : days) s.add(d.codexSum); return s; }
Sum UsageReport::otherSum() const { Sum s; for (const auto &d : days) s.add(d.otherSum); return s; }
Sum UsageReport::sumOf(const QString &kind) const { Sum s; for (const auto &d : days) s.add(d.moreSums.value(kind)); return s; }
QStringList UsageReport::moreKinds() const
{
    QSet<QString> seen;
    for (const auto &d : days)
        for (auto it = d.moreSums.cbegin(); it != d.moreSums.cend(); ++it) seen.insert(it.key());
    // In the order of Core's table; one it does not name comes last.
    QStringList out;
    for (const KindInfo &info : agent_kinds::all())
        if (seen.remove(info.wire)) out << info.wire;
    QStringList rest(seen.cbegin(), seen.cend());
    rest.sort();
    return out + rest;
}

namespace {
QMap<QString, const UsageSession *> sessionsById(const UsageHistory &h)
{
    QMap<QString, const UsageSession *> m;
    for (const auto &s : h.sessions) m.insert(s.id, &s);
    return m;
}
} // namespace

bool costIsUnknown(const TokenUsage &usage) { return usage.estimatedCostUsd == 0 && !usage.unpricedModels.isEmpty(); }

QString deletedAgentLabel() { return QStringLiteral("Deleted agent"); }

namespace {
// The entry as a figure of the chosen metric: tokens are always known; a cost is unknown without a price.
// The engine of an entry; an entry that names none is of the engine of its session.
std::optional<AgentKind> engineOf(const UsageEntry &e, const UsageSession *s)
{
    return e.agent ? e.agent : s ? s->agent : std::nullopt;
}

Sum entrySum(const UsageEntry &e, UsageMetric metric)
{
    Sum s;
    const bool unknown = metric == UsageMetric::Cost && costIsUnknown(e.usage);
    if (unknown) { s.unknown = 1; return s; }
    s.value = entryValue(e.usage, metric);
    s.known = 1;
    s.lowerBound = metric == UsageMetric::Cost && !e.usage.unpricedModels.isEmpty();
    return s;
}
} // namespace

UsageReport buildUsageReport(const UsageHistory &history, UsageMetric metric)
{
    UsageReport r;
    r.source = history;
    r.metric = metric;
    r.from = history.from;
    r.to = history.to;
    r.timesSince = history.timesSince;
    const auto sessions = sessionsById(history);

    QMap<QDate, UsageDayFigures> days;
    if (history.from.isValid() && history.to.isValid())
        for (QDate d = history.from; d <= history.to; d = d.addDays(1)) days[d].day = d;

    QMap<QString, UsageRowFigures> rows;
    QMap<QString, QStringList> models;
    for (const auto &s : history.sessions) {
        UsageRowFigures row;
        row.id = s.id;
        row.name = s.name.isEmpty() ? deletedAgentLabel() : s.name;
        row.agent = s.agent ? agentLabel(*s.agent) : notAvailable();
        row.repo = s.repo;
        row.result = s.state ? stateLabel(*s.state) : QStringLiteral("Discarded");
        row.workedSeconds = s.workedSeconds;
        row.waitedSeconds = s.waitedSeconds;
        rows.insert(s.id, row);
        if (s.workedSeconds) r.workedSeconds = r.workedSeconds.value_or(0) + *s.workedSeconds;
        if (s.waitedSeconds) r.waitedSeconds = r.waitedSeconds.value_or(0) + *s.waitedSeconds;
        ++r.sessionCount;
        if (s.state == SessionState::Done) ++r.finished;
        if (s.pullRequest) ++r.pullRequests;
    }

    QSet<QString> unpriced;
    for (const auto &e : history.entries) {
        const double cost = e.usage.estimatedCostUsd, tokens = double(e.usage.inputTokens + e.usage.outputTokens);
        const bool priced = !costIsUnknown(e.usage);
        if (priced) r.cost = r.cost.value_or(0) + cost;
        r.tokens = r.tokens.value_or(0) + tokens;
        for (const auto &m : e.usage.unpricedModels) unpriced.insert(m);
        const auto *session = sessions.value(e.sessionId, nullptr);
        auto &day = days[e.day];
        day.day = e.day;
        const Sum figure = entrySum(e, metric);
        const auto agent = engineOf(e, session); // none for a session that is not listed, unless the entry names one
        double &value = !agent ? day.other : *agent == AgentKind::Codex ? day.codex : *agent == AgentKind::Claude ? day.claude : day.more[agent->word()];
        Sum &sum = !agent ? day.otherSum : *agent == AgentKind::Codex ? day.codexSum : *agent == AgentKind::Claude ? day.claudeSum : day.moreSums[agent->word()];
        value += figure.known ? figure.value : 0;
        sum.add(figure);
        if (rows.contains(e.sessionId)) {
            auto &row = rows[e.sessionId];
            if (priced) row.cost = row.cost.value_or(0) + cost;
            row.tokens = row.tokens.value_or(0) + tokens;
            const QString label = modelLabel(e.model);
            if (hasModel(e.model) && !models[e.sessionId].contains(label)) models[e.sessionId] << label;
        }
    }
    for (auto it = models.cbegin(); it != models.cend(); ++it) rows[it.key()].models = it.value().join(QLatin1String(", "));
    r.unpricedModels = QStringList(unpriced.cbegin(), unpriced.cend());
    r.unpricedModels.sort();
    for (const auto &d : days) r.days << d;
    for (const auto &s : history.sessions) r.rows << rows.value(s.id);
    return r;
}

QList<UsageGroup> groupUsage(const UsageHistory &history, UsageDimension dimension, UsageMetric metric)
{
    const auto sessions = sessionsById(history);
    QMap<QString, UsageGroup> groups; // by key; two sessions with one name are two groups
    QMap<QString, QSet<QString>> agents;
    double total = 0;
    for (const auto &e : history.entries) {
        const auto *s = sessions.value(e.sessionId, nullptr);
        // A session Core does not list (or one without a name) is unknown: not Claude, and not a scratch folder.
        QString key, name;
        switch (dimension) {
        case UsageDimension::Session:
            key = e.sessionId;
            name = s && !s->name.isEmpty() ? s->name : deletedAgentLabel();
            break;
        case UsageDimension::Agent:
            key = engineOf(e, s) ? agentLabel(*engineOf(e, s)) : QString();
            name = !key.isEmpty() ? key : QStringLiteral("Deleted agents");
            break;
        case UsageDimension::Model:
            key = name = modelLabel(e.model);
            break;
        case UsageDimension::Repository:
            key = s ? (s->repo.isEmpty() ? QStringLiteral("Scratch") : s->repo) : QString();
            name = s ? key : QStringLiteral("Deleted agents");
            break;
        }
        if (metric == UsageMetric::Cost && costIsUnknown(e.usage)) continue; // no cost to rank by: left out, not ranked as 0
        auto &g = groups[key];
        g.name = name;
        const double v = entryValue(e.usage, metric);
        g.value += v;
        total += v;
        agents[key].insert(engineOf(e, s) ? engineOf(e, s)->word() : QString()); // empty: not known
    }
    QList<UsageGroup> out;
    for (auto it = groups.begin(); it != groups.end(); ++it) {
        auto g = it.value();
        g.share = total > 0 ? g.value / total : 0;
        if (agents[it.key()].size() == 1) g.agent = fromWire<AgentKind>(*agents[it.key()].cbegin());
        out << g;
    }
    std::stable_sort(out.begin(), out.end(), [](const UsageGroup &a, const UsageGroup &b) { return a.value > b.value; });
    return out;
}

// ---- usage per model ----------------------------------------------------------------------------------

const ModelUsage *ModelReport::model(const QString &name) const
{
    for (const auto &m : models)
        if (m.name == name) return &m;
    return nullptr;
}

std::optional<double> ModelReport::cacheShare() const
{
    double read = 0, cached = 0;
    for (const auto &m : models) { read += double(m.input + m.cacheRead + m.cacheWrite); cached += double(m.cacheRead); }
    return read > 0 ? std::optional<double>(cached / read) : std::nullopt;
}

// One colour per model, as on the Mac: a model has the colour of its family when that is free (the costliest of the
// family first, the list being in order of cost), a second of one family and any other take a spare one, then grey.
static void giveModelsColours(QList<ModelUsage> &models)
{
    static const QList<QPair<QString, QString>> families{{"opus", "#D96500"}, {"gpt", "#2F7FE0"}, {"sonnet", "#1F9D8B"}, {"haiku", "#A869D6"}};
    static const QStringList spare{"#C2477F", "#6B7A1F"};
    QSet<int> used;
    int spareUsed = 0;
    for (auto &m : models) {
        m.color = QStringLiteral("#7D8790"); // grey
        if (m.name == notAvailable()) continue;
        const QString lower = m.name.toLower();
        int family = -1;
        for (int i = 0; i < families.size(); ++i)
            if (lower.contains(families[i].first)) { family = i; break; }
        if (family >= 0 && !used.contains(family)) { used.insert(family); m.color = families[family].second; }
        else if (spareUsed < spare.size()) m.color = spare[spareUsed++];
    }
}

ModelReport buildModelReport(const UsageHistory &history, const QList<UsageEntry> &earlier)
{
    ModelReport report;
    const auto sessions = sessionsById(history);
    QList<QDate> allDays;
    if (history.from.isValid() && history.to.isValid())
        for (QDate d = history.from; d <= history.to; d = d.addDays(1)) allDays << d;

    // An entry that names no model is listed as "Not available", so the rows add up to the total.
    const auto key = [](const QString &model) { return modelLabel(model); };
    const auto tokensOf = [](const TokenUsage &u) { return u.inputTokens + u.outputTokens; };
    // The cost of some entries: only the ones that have a price count, and none of them means no figure.
    const auto costOf = [](const QList<const UsageEntry *> &entries) {
        std::optional<double> cost;
        for (const auto *e : entries)
            if (!costIsUnknown(e->usage)) cost = cost.value_or(0) + e->usage.estimatedCostUsd;
        return cost;
    };
    // The period before counts only when all of it had a price and something was spent.
    QMap<QString, QList<const UsageEntry *>> beforeByModel;
    QList<const UsageEntry *> beforeAll;
    for (const auto &e : earlier) { beforeByModel[key(e.model)] << &e; beforeAll << &e; }
    const auto earlierCost = [](const QList<const UsageEntry *> &entries) -> std::optional<double> {
        if (entries.isEmpty()) return std::nullopt;
        double total = 0;
        for (const auto *e : entries) { if (costIsUnknown(e->usage)) return std::nullopt; total += e->usage.estimatedCostUsd; }
        return total > 0 ? std::optional<double>(total) : std::nullopt;
    };

    QMap<QString, QList<const UsageEntry *>> byModel;
    for (const auto &e : history.entries) byModel[key(e.model)] << &e;

    for (auto it = byModel.cbegin(); it != byModel.cend(); ++it) {
        ModelUsage m;
        m.name = it.key();
        QMap<QDate, QList<const UsageEntry *>> byDay;
        QMap<QString, QList<const UsageEntry *>> byAgent;
        QSet<QString> tools;
        for (const UsageEntry *e : it.value()) {
            const auto &u = e->usage;
            m.input += u.inputTokens; m.output += u.outputTokens; m.cacheRead += u.cacheReadTokens; m.cacheWrite += u.cacheWriteTokens;
            byDay[e->day] << e;
            byAgent[e->sessionId] << e;
            const auto *session = sessions.value(e->sessionId, nullptr);
            if (const auto engine = engineOf(*e, session)) tools.insert(engine->word());
        }
        m.cost = costOf(it.value());
        int known = 0;
        for (const auto *e : it.value()) if (!costIsUnknown(e->usage)) ++known;
        m.costIsLowerBound = known > 0 && known < it.value().size();
        if (tools.size() == 1) m.tool = AgentKind(*tools.cbegin());
        m.usedByBothTools = tools.size() > 1;
        for (auto a = byAgent.cbegin(); a != byAgent.cend(); ++a) {
            ModelAgentShare share;
            share.id = a.key();
            share.cost = costOf(a.value());
            for (const auto *e : a.value()) share.tokens += tokensOf(e->usage);
            const auto *session = sessions.value(share.id, nullptr);
            share.name = session && !session->name.isEmpty() ? session->name : deletedAgentLabel();
            m.agents << share;
        }
        std::sort(m.agents.begin(), m.agents.end(), [](const ModelAgentShare &x, const ModelAgentShare &y) {
            const double a = x.cost.value_or(0), b = y.cost.value_or(0);
            return a != b ? a > b : x.id < y.id;
        });
        for (const QDate &d : allDays) {
            ModelDay day;
            day.day = d;
            const auto entries = byDay.value(d);
            day.cost = costOf(entries).value_or(0); // 0 on a day without entries, and for a model without a price
            for (const auto *e : entries) day.tokens += tokensOf(e->usage);
            m.days << day;
        }
        if (!earlier.isEmpty()) m.previousCost = earlierCost(beforeByModel.value(m.name));
        report.models << m;
    }
    std::sort(report.models.begin(), report.models.end(), [](const ModelUsage &x, const ModelUsage &y) {
        const double a = x.cost.value_or(0), b = y.cost.value_or(0);
        if (a != b) return a > b;
        return x.tokens() != y.tokens() ? x.tokens() > y.tokens() : x.name < y.name;
    });
    giveModelsColours(report.models);
    if (!earlier.isEmpty()) report.previousCost = earlierCost(beforeAll);
    for (const auto &m : report.models) { report.totalCost += m.cost.value_or(0); report.totalTokens += m.tokens(); }
    return report;
}

// ---- machine ------------------------------------------------------------------------------------------

QList<ContainerGroup> groupContainers(const QList<MachineContainer> &containers, ContainerFilter filter)
{
    QList<ContainerGroup> groups;
    for (const auto &c : containers) {
        const bool fromAgent = !c.sessionId.isEmpty();
        if ((filter == ContainerFilter::Agents && !fromAgent) || (filter == ContainerFilter::Others && fromAgent)) continue;
        auto it = std::find_if(groups.begin(), groups.end(), [&](const ContainerGroup &g) { return g.sessionId == c.sessionId; });
        if (it == groups.end()) { groups.append({c.sessionId, {}}); it = groups.end() - 1; }
        it->items << c;
    }
    std::stable_sort(groups.begin(), groups.end(), [](const ContainerGroup &a, const ContainerGroup &b) { return a.sessionId.isEmpty() < b.sessionId.isEmpty(); });
    for (auto &g : groups)
        std::stable_sort(g.items.begin(), g.items.end(), [](const MachineContainer &a, const MachineContainer &b) { return a.load.cpuPercent.value_or(0) > b.load.cpuPercent.value_or(0); });
    return groups;
}

QString containerSummary(const QList<MachineContainer> &items)
{
    // Containers without a reading add nothing; when none has one, the sum is not known, not "0%".
    std::optional<double> cpu;
    std::optional<quint64> memory;
    for (const auto &c : items) {
        if (c.load.cpuPercent) cpu = cpu.value_or(0) + *c.load.cpuPercent;
        if (c.load.memoryBytes) memory = memory.value_or(0) + *c.load.memoryBytes;
    }
    return QStringLiteral("%1 container%2 \u00b7 %3 \u00b7 %4").arg(items.size()).arg(items.size() == 1 ? "" : "s").arg(formatLoadPercent(cpu), formatBytes(memory));
}

QString upFor(const QDateTime &started, const QDateTime &now)
{
    if (!started.isValid()) return notAvailable();
    const qint64 minutes = qMax<qint64>(0, started.secsTo(now) / 60);
    if (minutes < 60) return QStringLiteral("%1 min").arg(minutes);
    if (minutes < 48 * 60) return QStringLiteral("%1 h").arg(minutes / 60);
    return QStringLiteral("%1 days").arg(minutes / 1440);
}

QString formatLoadPercent(std::optional<double> percent)
{
    if (!percent) return notAvailable();
    return *percent == 0 || *percent >= 1 ? QString::number(qint64(std::llround(*percent))) + QLatin1String("%") : QString::number(*percent, 'f', 1) + QLatin1String("%");
}

QString containerWhy(ContainerRelation relation, const QString &repository)
{
    switch (relation) {
    case ContainerRelation::OwnFolder: return QStringLiteral("Started from this agent's own folder.");
    case ContainerRelation::Repository:
        return QStringLiteral("Started from %1, where this agent works, but not from its own folder. You may have started it yourself.")
            .arg(repository.isEmpty() ? QStringLiteral("the repository this agent works in") : QStringLiteral("the %1 repository").arg(repository));
    case ContainerRelation::None: break;
    }
    return QStringLiteral("No agent's folder or repository is behind it.");
}

QString healthLabel(ContainerHealth health)
{
    switch (health) {
    case ContainerHealth::Healthy: return QStringLiteral("Healthy");
    case ContainerHealth::Starting: return QStringLiteral("Starting");
    case ContainerHealth::Unhealthy: return QStringLiteral("Unhealthy");
    case ContainerHealth::None: break;
    }
    return QStringLiteral("Running");
}

QString resourceTitle(Resource r)
{
    switch (r) {
    case Resource::Cpu: return QStringLiteral("Processor");
    case Resource::Memory: return QStringLiteral("Memory");
    case Resource::Disk: return QStringLiteral("Disk");
    case Resource::Network: return QStringLiteral("Network");
    }
    return {};
}

std::optional<double> resourceValue(const Load &l, Resource r)
{
    switch (r) {
    case Resource::Cpu: return l.cpuPercent;
    case Resource::Memory: return l.memoryBytes ? std::optional<double>(double(*l.memoryBytes)) : std::nullopt;
    case Resource::Disk: return l.diskBytesPerSecond;
    case Resource::Network: return l.networkBytesPerSecond;
    }
    return std::nullopt;
}

QString formatResource(Resource r, std::optional<double> v)
{
    if (!v) return notAvailable();
    switch (r) {
    case Resource::Cpu: return formatPercent(v);
    case Resource::Memory: return formatBytes(quint64(qMax(0.0, *v)));
    case Resource::Disk:
    case Resource::Network: return formatRate(v);
    }
    return {};
}

std::optional<double> MachineGraph::current() const
{
    const auto *all = find(QStringLiteral("all"));
    return all && !all->values.isEmpty() ? all->values.last() : std::nullopt;
}

const GraphSeries *MachineGraph::find(const QString &key) const
{
    for (const auto &s : series)
        if (s.key == key) return &s;
    return nullptr;
}

double niceCeiling(double value)
{
    if (!(value > 0)) return 1;
    static const double steps[] = {1, 1.5, 2, 3, 4, 5, 6, 8, 10};
    const double base = std::pow(10.0, std::floor(std::log10(value)));
    const double m = value / base;
    for (double s : steps)
        if (m <= s * (1 + 1e-9)) return s * base;
    return 10 * base;
}

int sampleAt(int count, double fraction)
{
    if (count <= 0) return -1;
    return qBound(0, int(std::lround(fraction * (count - 1))), count - 1);
}

MachineGraph buildGraph(const MachineStatus &status, Resource resource, const QString &selectedSessionId)
{
    MachineGraph g;
    g.resource = resource;
    GraphSeries all{QStringLiteral("all"), {}}, agents{QStringLiteral("agents"), {}}, selected{QStringLiteral("selected"), {}};
    double top = 0;
    for (const auto &p : status.history) {
        g.times << p.at;
        all.values << resourceValue(p.total, resource);
        std::optional<double> sum;
        if (p.sessions.isEmpty()) sum = 0; // no agent is running: nothing to add up
        for (const auto &load : p.sessions)
            if (const auto v = resourceValue(load, resource)) sum = sum.value_or(0) + *v;
        agents.values << sum;
        selected.values << (p.sessions.contains(selectedSessionId) ? resourceValue(p.sessions.value(selectedSessionId), resource) : std::nullopt);
    }
    g.series << all << agents;
    if (!selectedSessionId.isEmpty()) g.series << selected;
    for (const auto &s : std::as_const(g.series))
        for (const auto &v : s.values)
            if (v) top = qMax(top, *v);
    g.max = resource == Resource::Cpu ? 100.0 : niceCeiling(top * 1.1);
    const QString unit = formatResource(resource, g.max).section(' ', 1);
    for (double f : {0.0, 0.5, 1.0}) {
        const double v = g.max * f;
        g.ticks << GraphTick{v, v == 0 ? (unit.isEmpty() ? QStringLiteral("0%") : QStringLiteral("0 ") + unit) : formatResource(resource, v)};
    }
    return g;
}

std::optional<double> gaugeFraction(Resource r, std::optional<double> value, const MachineStatus &status, const QString &)
{
    if (!value) return std::nullopt;
    double capacity = 0;
    switch (r) {
    case Resource::Cpu: capacity = 100; break;
    case Resource::Memory: capacity = double(status.memoryTotalBytes); break;
    case Resource::Disk:
    case Resource::Network:
        for (const auto &p : status.history)
            if (const auto v = resourceValue(p.total, r)) capacity = qMax(capacity, *v);
        break;
    }
    if (capacity <= 0) return value == 0.0 ? std::optional<double>(0) : std::nullopt;
    return qBound(0.0, *value / capacity, 1.0);
}

QList<SessionLoad> sessionLoads(const MachineStatus &status)
{
    QList<SessionLoad> out;
    for (const auto &s : status.sessions) {
        SessionLoad l;
        l.sessionId = s.sessionId;
        if (!status.history.isEmpty()) l.now = status.history.last().sessions.value(s.sessionId);
        for (const auto &p : status.history) l.cpuHistory << (p.sessions.contains(s.sessionId) ? p.sessions.value(s.sessionId).cpuPercent : std::nullopt);
        out << l;
    }
    std::stable_sort(out.begin(), out.end(), [](const SessionLoad &a, const SessionLoad &b) {
        if (!a.now.cpuPercent || !b.now.cpuPercent) return a.now.cpuPercent.has_value() && !b.now.cpuPercent.has_value();
        return *a.now.cpuPercent > *b.now.cpuPercent;
    });
    return out;
}

QString effectSentence(const MachineStatus &status, const QString &sessionId, bool heaviest)
{
    if (status.history.isEmpty()) return {};
    const auto &now = status.history.last();
    const auto total = now.total.cpuPercent;
    const auto mine = now.sessions.value(sessionId).cpuPercent;
    if (!total || !mine) return {};
    if (heaviest)
        return QStringLiteral("The heaviest session now. Without it the processor would be at %1%.").arg(qRound(qMax(0.0, *total - *mine)));
    return QStringLiteral("It adds %1% to the processor.").arg(qRound(*mine));
}

} // namespace sy

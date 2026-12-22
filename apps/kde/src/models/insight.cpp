#include "insight.h"

#include "listmodels.h"

#include <QMap>
#include <QSet>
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

QString modelLabel(const QString &id)
{
    if (id.isEmpty()) return notAvailable();
    if (!id.startsWith(QLatin1String("claude-"))) return id;
    const QStringList parts = id.mid(7).split('-', Qt::SkipEmptyParts);
    if (parts.isEmpty()) return id;
    QStringList version;
    for (int i = 1; i < parts.size(); ++i) {
        bool numeric = false;
        parts[i].toInt(&numeric);
        if (!numeric || parts[i].size() >= 6) break; // a date suffix such as 20251101 is not a version
        version << parts[i];
    }
    QString family = parts[0];
    family[0] = family[0].toUpper();
    return version.isEmpty() ? family : family + QLatin1Char(' ') + version.join('.');
}

QString agentLabel(AgentKind agent) { return agent == AgentKind::Codex ? QStringLiteral("Codex") : QStringLiteral("Claude Code"); }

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
        r.approvalsAllowed += s.approvalsAllowed;
        r.approvalsDenied += s.approvalsDenied;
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
        const auto agent = session ? session->agent : std::nullopt; // a session that is not listed has no known tool
        double &value = agent == AgentKind::Codex ? day.codex : agent == AgentKind::Claude ? day.claude : day.other;
        Sum &sum = agent == AgentKind::Codex ? day.codexSum : agent == AgentKind::Claude ? day.claudeSum : day.otherSum;
        value += figure.known ? figure.value : 0;
        sum.add(figure);
        if (rows.contains(e.sessionId)) {
            auto &row = rows[e.sessionId];
            if (priced) row.cost = row.cost.value_or(0) + cost;
            row.tokens = row.tokens.value_or(0) + tokens;
            const QString label = modelLabel(e.model);
            if (!e.model.isEmpty() && !models[e.sessionId].contains(label)) models[e.sessionId] << label;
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
    QMap<QString, QSet<int>> agents;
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
            key = s && s->agent ? agentLabel(*s->agent) : QString();
            name = s && s->agent ? key : QStringLiteral("Deleted agents");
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
        if (s && s->agent) agents[key].insert(int(*s->agent)); else agents[key].insert(-1);
    }
    QList<UsageGroup> out;
    for (auto it = groups.begin(); it != groups.end(); ++it) {
        auto g = it.value();
        g.share = total > 0 ? g.value / total : 0;
        if (agents[it.key()].size() == 1 && *agents[it.key()].cbegin() >= 0) g.agent = AgentKind(*agents[it.key()].cbegin());
        out << g;
    }
    std::stable_sort(out.begin(), out.end(), [](const UsageGroup &a, const UsageGroup &b) { return a.value > b.value; });
    return out;
}

// ---- machine ------------------------------------------------------------------------------------------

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

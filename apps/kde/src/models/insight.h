// What the Usage and Machine screens show, computed from `usage.history` and `machine.status`. Pure functions
// over the wire types, so every figure is testable without a window. A figure that Core does not report stays
// empty here and is shown as "Not available": it is never 0 and never estimated.
#pragma once

#include <QDate>
#include <QList>
#include <QString>
#include <QStringList>
#include <optional>

#include "client/wire.h"

namespace sy {

inline QString notAvailable() { return QStringLiteral("Not available"); }

// ---- text ---------------------------------------------------------------------------------------------
QString formatCost(std::optional<double> usd);  // "$117.00", or "Not available"
QString formatCount(std::optional<double> tokens);             // "27.1M", "980k", "512"
QString formatHours(std::optional<quint64> seconds);  // "16.0 h", "45 min", or "Not available"
QString formatBytes(std::optional<quint64> bytes);    // "24.5 GB", or "Not available"
QString formatRate(std::optional<double> bytesPerSecond); // "21.0 MB/s"
QString formatPercent(std::optional<double> percent);     // "47%"
/// "claude-opus-5-5" becomes "Opus 5.5"; unknown shapes are shown as they are; empty is "Not available".
QString modelLabel(const QString &modelId);
QString agentLabel(AgentKind agent);

// ---- usage --------------------------------------------------------------------------------------------
enum class UsageMetric { Cost, Tokens };
enum class UsageDimension { Session, Agent, Model, Repository };

/// What is known of one figure that is the sum of entries. A cost whose entries all lack a price is unknown, not 0;
/// one that has some priced and some unpriced entries is a lower bound ("at least"). No entry at all is a plain 0:
/// Core records every day it has usage for.
struct Sum {
    double value = 0;
    int known = 0, unknown = 0; // entries with and without a figure
    bool lowerBound = false;    // an entry whose price is missing for one of its models
    bool isKnown() const { return unknown == 0 || known > 0; }
    bool isLowerBound() const { return isKnown() && (lowerBound || unknown > 0); }
    void add(const Sum &other) { value += other.value; known += other.known; unknown += other.unknown; lowerBound = lowerBound || other.lowerBound; }
};

struct UsageDayFigures {
    QDate day;
    double claude = 0, codex = 0; // of the chosen metric; zero here means nothing was recorded that day
    double other = 0;             // sessions that are not in the list: whose tool is not known
    Sum claudeSum, codexSum, otherSum;
    double total() const { return claude + codex + other; }
    Sum totalSum() const { Sum s; s.add(claudeSum); s.add(codexSum); s.add(otherSum); return s; }
};

struct UsageRowFigures {
    QString id, name, agent, repo, models, result;
    std::optional<quint64> workedSeconds, waitedSeconds;
    std::optional<double> cost, tokens; // none: Core has no entry for this agent (or none with a price): unknown, not 0
};

struct UsageGroup {
    QString name; // what is shown; the group itself is told apart by its key, so equal names do not merge
    std::optional<AgentKind> agent; // the colour of the group when it belongs to one tool
    double value = 0, share = 0;   // share of the total, 0 to 1
};

struct UsageReport {
    std::optional<double> cost, tokens; // none without any entry (cost: without any priced entry); a recorded 0 stays 0
    std::optional<quint64> workedSeconds, waitedSeconds; // sum of the sessions that have a figure; none when none has
    int sessionCount = 0, finished = 0, pullRequests = 0;
    quint32 approvalsAllowed = 0, approvalsDenied = 0;
    QStringList unpricedModels; // their cost counts as 0: the cost is a lower bound, and unknown when nothing else was priced
    QDate from, to;
    QDateTime timesSince;
    QList<UsageDayFigures> days;
    QList<UsageRowFigures> rows;
    UsageMetric metric = UsageMetric::Cost;
    bool hasData() const { return !rows.isEmpty() || cost || tokens; }
    /// Whether the metric the days were built for is known at all; when not, there is no chart to draw.
    bool metricKnown() const { return metric == UsageMetric::Cost ? cost.has_value() : tokens.has_value(); }
    std::optional<double> claudeTotal() const; // of that metric; none when it is not known
    std::optional<double> codexTotal() const;
    Sum claudeSum() const; // the same with what is known of it
    Sum codexSum() const;
    Sum otherSum() const;
    // kept so groups can be recomputed for another metric or dimension
    UsageHistory source;
};

UsageReport buildUsageReport(const UsageHistory &history, UsageMetric metric);
QList<UsageGroup> groupUsage(const UsageHistory &history, UsageDimension dimension, UsageMetric metric);
double entryValue(const TokenUsage &usage, UsageMetric metric);
/// An entry whose cost is only an unpriced model's 0: its cost is unknown. Its tokens are known.
bool costIsUnknown(const TokenUsage &usage);
/// What an agent without a name (or one that is not in the list) is called.
QString deletedAgentLabel();

// ---- machine ------------------------------------------------------------------------------------------
enum class Resource { Cpu, Memory, Disk, Network };
QString resourceTitle(Resource r);
std::optional<double> resourceValue(const Load &load, Resource r); // memory in bytes
QString formatResource(Resource r, std::optional<double> value);

struct GraphSeries {
    QString key; // "all" (the whole computer), "agents" (every agent), "selected" (the chosen session)
    QList<std::optional<double>> values; // one per sample; none is a gap, not a zero
};

struct GraphTick {
    double value = 0;
    QString label;
};

struct MachineGraph {
    Resource resource = Resource::Cpu;
    QList<QDateTime> times;
    QList<GraphSeries> series;
    double max = 1;
    QList<GraphTick> ticks; // bottom to top
    std::optional<double> current() const; // newest figure of the whole computer
    const GraphSeries *find(const QString &key) const;
};

MachineGraph buildGraph(const MachineStatus &status, Resource resource, const QString &selectedSessionId);
/// A round number at or above `value` to end a scale on (1, 1.5, 2, 3, 4, 5, 6, 8, 10 times a power of ten).
double niceCeiling(double value);
/// The sample under a pointer at `fraction` (0 to 1) of the graph's width, or -1 when there are no samples.
int sampleAt(int count, double fraction);
/// Share of the capacity, 0 to 1, or none when the figure is not available.
std::optional<double> gaugeFraction(Resource r, std::optional<double> value, const MachineStatus &status, const QString &sessionId);

struct SessionLoad {
    QString sessionId;
    Load now;
    QList<std::optional<double>> cpuHistory;
};
/// The sessions of `status`, busiest processor first (a session without a figure last).
QList<SessionLoad> sessionLoads(const MachineStatus &status);
/// One plain sentence about how much a session weighs on the computer, or empty when the figures do not allow it.
QString effectSentence(const MachineStatus &status, const QString &sessionId, bool heaviest);

} // namespace sy

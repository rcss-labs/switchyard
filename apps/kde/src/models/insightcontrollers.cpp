#include "models/agentkinds.h"
#include "insightcontrollers.h"

#include <QFileInfo>
#include <QLocale>

#include "listmodels.h"

namespace sy {

namespace {
QString dayLabel(const QDate &d) { return QLocale::c().toString(d, QStringLiteral("d MMM")); }
QString clock(const QDateTime &t) { return t.toLocalTime().toString(QStringLiteral("HH:mm")); }
QVariant maybe(const std::optional<double> &v) { return v ? QVariant(*v) : QVariant(); }
constexpr const char *kUnsupportedUsage = "This Switchyard Core does not report usage history. Update Switchyard Core to see it here.";
constexpr const char *kUnsupportedMachine = "This Switchyard Core does not report machine load. Update Switchyard Core to see it here.";
constexpr const char *kUnsupportedFiles = "This Switchyard Core cannot read or save the global files of Claude Code and Codex. Update Switchyard Core to use them here.";
} // namespace

// ---- usage --------------------------------------------------------------------------------------------

// "at least $3.00" when part of what the model did had no price; "Not available" when none had.
static QString modelCostText(const ModelUsage &m)
{
    return m.cost && m.costIsLowerBound ? QStringLiteral("at least ") + formatCost(m.cost) : formatCost(m.cost);
}

UsageController::UsageController(RpcFunction rpc, QObject *parent) : QObject(parent), m_rpc(std::move(rpc)) {}

QString UsageController::dimension() const
{
    switch (m_dimension) {
    case UsageDimension::Session: return QStringLiteral("session");
    case UsageDimension::Agent: return QStringLiteral("agent");
    case UsageDimension::Model: return QStringLiteral("model");
    case UsageDimension::Repository: return QStringLiteral("repository");
    }
    return {};
}

void UsageController::setDays(int days)
{
    days = qBound(1, days, 366);
    if (days == m_days) return;
    m_days = days;
    emit daysChanged();
    refresh();
}

void UsageController::setMetric(const QString &metric)
{
    const auto m = metric == QLatin1String("tokens") ? UsageMetric::Tokens : UsageMetric::Cost;
    if (m == m_metric) return;
    m_metric = m;
    emit viewChanged();
    rebuild();
}

void UsageController::setDimension(const QString &dimension)
{
    static const QStringList names{"session", "agent", "model", "repository"};
    const int i = names.indexOf(dimension);
    if (i < 0 || UsageDimension(i) == m_dimension) return;
    m_dimension = UsageDimension(i);
    emit viewChanged();
    rebuild();
}

void UsageController::setSplitByModel(bool on)
{
    if (on == m_splitByModel) return;
    m_splitByModel = on;
    emit viewChanged();
    rebuild();
}

void UsageController::setSelectedModel(const QString &name)
{
    if (name == m_selectedModel) return;
    m_selectedModel = name;
    rebuild();
}

void UsageController::refresh()
{
    const int generation = ++m_generation;
    m_earlierHistory.reset();
    m_earlier.clear();
    m_rpc(QString::fromLatin1(method::UsageHistoryCall), QJsonObject{{"days", m_days}}, [this, generation](const RpcResult &r) {
        if (generation != m_generation) return;
        if (!r.ok) {
            m_state = r.errorCode == error_code::MethodNotFound ? QStringLiteral("unsupported") : QStringLiteral("error");
            m_error = r.errorCode == error_code::MethodNotFound ? QString::fromLatin1(kUnsupportedUsage) : r.errorMessage;
            emit stateChanged();
            return;
        }
        m_history = UsageHistory::fromJson(r.result.toObject());
        m_historyGeneration = generation;
        m_error.clear();
        applyEarlier();
        rebuild();
    });
    // Twice the days, and only its first half is used: to say how this period compares with the one just before. When twice the
    // days is more than Core keeps (366), the time before is not known in full and nothing is compared.
    if (m_days * 2 > 366) return;
    m_rpc(QString::fromLatin1(method::UsageHistoryCall), QJsonObject{{"days", m_days * 2}}, [this, generation](const RpcResult &r) {
        if (generation != m_generation || !r.ok) return;
        m_earlierHistory = UsageHistory::fromJson(r.result.toObject());
        if (m_historyGeneration != generation) return; // the answer for the period itself is not here yet: it applies this one
        applyEarlier();
        rebuild();
    });
}

void UsageController::applyEarlier()
{
    m_earlier.clear();
    if (!m_earlierHistory || !m_history || !m_history->from.isValid()) return;
    const QDate start = m_history->from.addDays(-m_days);
    if (!m_earlierHistory->from.isValid() || m_earlierHistory->from > start) return; // the time before is not known in full
    for (const auto &e : m_earlierHistory->entries)
        if (e.day >= start && e.day < m_history->from) m_earlier << e;
}

void UsageController::rebuild()
{
    if (!m_history) return;
    m_report = buildUsageReport(*m_history, m_metric);
    const auto &r = m_report;
    const QString period = QStringLiteral("last %1 days").arg(m_days);

    m_models = buildModelReport(*m_history, m_earlier);
    const QString compared = comparisonText(r.cost, m_models.previousCost, m_days);
    m_figures = {
        QVariantMap{{"label", "Estimated cost"}, {"value", formatCost(r.cost)},
                    {"note", r.unpricedModels.isEmpty() ? (compared.isEmpty() ? period : compared)
                    : r.cost ? period + QStringLiteral(", at least: no price for ") + r.unpricedModels.join(", ")
                             : period + QStringLiteral(", no price for ") + r.unpricedModels.join(", ")}},
        QVariantMap{{"label", "Tokens"}, {"value", formatCount(r.tokens)}, {"note", QStringLiteral("in and out")}},
        QVariantMap{{"label", "Read from cache"}, {"value", percentText(m_models.cacheShare())}, {"note", QStringLiteral("of what the models read")}},
        QVariantMap{{"label", "Agents worked"}, {"value", formatHours(r.workedSeconds)}, {"note", QStringLiteral("%1 agent%2").arg(r.sessionCount).arg(r.sessionCount == 1 ? "" : "s")}},
        QVariantMap{{"label", "Waited for me"}, {"value", formatHours(r.waitedSeconds)}, {"note", QStringLiteral("questions in the terminal")}}};

    m_notes.clear();
    if (r.moreKinds().contains(QLatin1String("opencode")))
        m_notes << agent_kinds::name(AgentKind(QStringLiteral("opencode"))) + QStringLiteral("'s cost: As OpenCode counts it.");
    if (r.timesSince.isValid())
        m_notes << QStringLiteral("Worked and waited times count only since %1, when Switchyard Core began to record state changes.").arg(QLocale::c().toString(r.timesSince.toLocalTime().date(), QStringLiteral("d MMM yyyy")));
    if (!r.unpricedModels.isEmpty())
        m_notes << (r.cost ? QStringLiteral("There is no price for %1, so the cost is at least this much.").arg(r.unpricedModels.join(", "))
                           : QStringLiteral("There is no price for %1, so its cost is not known.").arg(r.unpricedModels.join(", ")));

    m_chartMessage = r.metricKnown() ? QString()
        : (m_metric == UsageMetric::Cost && r.tokens ? QStringLiteral("No cost to draw: Core has no price for the models used in these days. Tokens are shown under Tokens.")
                                                     : QStringLiteral("Nothing to draw: Core has recorded no usage in these days."));
    const bool modelsShown = showModels();
    const auto modelValue = [&](const ModelUsage &m, int day) { return m_metric == UsageMetric::Cost ? m.days[day].cost : double(m.days[day].tokens); };
    double top = 0;
    if (modelsShown) {
        for (int i = 0; i < r.days.size(); ++i) {
            double sum = 0;
            for (const auto &m : m_models.models) sum += modelValue(m, i);
            top = qMax(top, sum);
        }
    } else {
        for (const auto &d : r.days) top = qMax(top, d.total());
    }
    const double max = niceCeiling(top * 1.05);
    m_ticks.clear();
    for (double f : {0.0, 0.5, 1.0}) m_ticks << QVariantMap{{"fraction", f}, {"label", valueText(max * f)}};
    m_chart.clear();
    for (int i = 0; i < r.days.size(); ++i) {
        const auto &d = r.days[i];
        QVariantList segments;
        double bottom = 0;
        if (modelsShown) {
            for (const auto &m : m_models.models) {
                const double height = modelValue(m, i) / max;
                if (height > 0) segments << QVariantMap{{"color", m.color}, {"bottom", bottom}, {"height", height}};
                bottom += height;
            }
        } else {
            QList<std::pair<QString, double>> stack{{"claude", d.claude}, {"codex", d.codex}};
            for (const QString &kind : r.moreKinds()) stack.append({kind, d.more.value(kind)});
            stack.append({"other", d.other});
            for (const auto &[color, value] : std::as_const(stack)) {
                if (value > 0) segments << QVariantMap{{"color", color}, {"bottom", bottom}, {"height", value / max}};
                bottom += value / max;
            }
        }
        m_chart << QVariantMap{{"day", d.day.toString(Qt::ISODate)}, {"label", dayLabel(d.day)},
                               {"claude", d.claude}, {"codex", d.codex}, {"other", d.other}, {"total", d.total()},
                               {"claudeFraction", d.claude / max}, {"codexFraction", d.codex / max}, {"otherFraction", d.other / max},
                               {"segments", segments}};
    }
    const bool known = r.metricKnown();
    Sum all;
    all.add(r.claudeSum());
    all.add(r.codexSum());
    all.add(r.otherSum());
    for (const QString &kind : r.moreKinds()) all.add(r.sumOf(kind));
    m_legend.clear();
    if (modelsShown) {
        for (const auto &m : m_models.models)
            m_legend << QVariantMap{{"key", "m:" + m.name}, {"agent", QString()}, {"color", m.color}, {"label", m.name},
                                    {"text", m_metric == UsageMetric::Cost ? modelCostText(m) : formatCount(double(m.tokens()))}};
        QStringList parts;
        for (const auto &x : std::as_const(m_legend)) parts << x.toMap().value("label").toString() + " " + x.toMap().value("text").toString();
        m_summary = QStringLiteral("%1 per day over the last %2 days by model: %3.").arg(m_metric == UsageMetric::Cost ? "Cost" : "Tokens").arg(m_days).arg(parts.join(", "));
    } else {
        m_legend = {QVariantMap{{"key", "claude"}, {"agent", "claude"}, {"color", "claude"}, {"label", "Claude Code"}, {"text", sumText(r.claudeSum(), known)}},
                    QVariantMap{{"key", "codex"}, {"agent", "codex"}, {"color", "codex"}, {"label", "Codex"}, {"text", sumText(r.codexSum(), known)}}};
        QString parts;
        for (const QString &kind : r.moreKinds()) {
            const QString name = agent_kinds::name(AgentKind(kind)), text = sumText(r.sumOf(kind), known);
            m_legend << QVariantMap{{"key", kind}, {"agent", kind}, {"color", kind}, {"label", name}, {"text", text}};
            parts += ", " + name + " " + text;
        }
        const Sum other = r.otherSum();
        if (other.known + other.unknown > 0)
            m_legend << QVariantMap{{"key", "other"}, {"agent", "other"}, {"color", "other"}, {"label", "Deleted agents"}, {"text", sumText(other, known)}};
        m_summary = QStringLiteral("%1 per day over the last %2 days: %3 in total, Claude Code %4, Codex %5%6.")
                        .arg(m_metric == UsageMetric::Cost ? "Cost" : "Tokens").arg(m_days).arg(sumText(all, known), sumText(r.claudeSum(), known), sumText(r.codexSum(), known), parts);
    }

    m_groups.clear();
    const auto groups = groupUsage(*m_history, m_dimension, m_metric);
    const double topValue = groups.isEmpty() ? 1 : qMax(groups.first().value, 1e-9);
    m_groupsMessage = groups.isEmpty() ? QStringLiteral("Nobody to rank yet: no agent has a recorded %1 in these days.").arg(m_metric == UsageMetric::Cost ? "cost" : "token count") : QString();
    for (const auto &g : groups)
        m_groups << QVariantMap{{"name", g.name}, {"text", valueText(g.value)}, {"note", QString::number(qRound(g.share * 100)) + QLatin1String("%")},
                                {"bar", g.value / topValue}, {"agent", g.agent ? toWire(*g.agent) : QString()}};

    m_facts = {QVariantMap{{"name", "Agents finished"}, {"value", QString::number(r.finished)}},
               QVariantMap{{"name", "Pull requests opened"}, {"value", QString::number(r.pullRequests)}}};

    // What it cost per day, pull request and hour, always in cost whatever the chart shows.
    m_costFacts.clear();
    const UsageReport costReport = m_metric == UsageMetric::Cost ? m_report : buildUsageReport(*m_history, UsageMetric::Cost);
    if (costReport.cost) {
        // With models that have no price the figures are at least this much.
        const bool lower = !costReport.unpricedModels.isEmpty();
        const auto money = [&](double v) { return (lower ? QStringLiteral("at least ") : QString()) + formatCost(v); };
        const double cost = *costReport.cost;
        m_costFacts << QVariantMap{{"name", "Average per day"}, {"value", money(cost / qMax(1, m_days))}};
        if (r.pullRequests > 0) m_costFacts << QVariantMap{{"name", "Cost per pull request"}, {"value", money(cost / r.pullRequests)}};
        if (r.workedSeconds && *r.workedSeconds > 0) m_costFacts << QVariantMap{{"name", "Cost per hour worked"}, {"value", money(cost / (double(*r.workedSeconds) / 3600.0))}};
        const UsageDayFigures *dearest = nullptr;
        for (const auto &d : costReport.days)
            if (!dearest || d.total() > dearest->total()) dearest = &d;
        if (dearest) m_costFacts << QVariantMap{{"name", "Most expensive day"}, {"value", dayLabel(dearest->day) + QStringLiteral(", ") + money(dearest->total())}};
    }

    rebuildModels();

    m_rows.setColumns({"Agent", "With", "Repository", "Model", "Result", "Worked", "Waited for me", "Tokens", "Cost"});
    QList<RowsModel::Row> rows;
    for (const auto &x : r.rows) {
        RowsModel::Row row;
        row.id = x.id;
        row.texts = {x.name, x.agent, x.repo.isEmpty() ? QStringLiteral("Scratch") : x.repo, x.models.isEmpty() ? notAvailable() : x.models, x.result,
                     formatHours(x.workedSeconds), formatHours(x.waitedSeconds), formatCount(x.tokens), formatCost(x.cost)};
        row.sortKeys = {x.name, x.agent, x.repo, x.models, x.result,
                        x.workedSeconds ? QVariant(double(*x.workedSeconds)) : QVariant(), x.waitedSeconds ? QVariant(double(*x.waitedSeconds)) : QVariant(),
                        x.tokens ? QVariant(*x.tokens) : QVariant(), x.cost ? QVariant(*x.cost) : QVariant()};
        row.accents = {};
        rows << row;
    }
    m_rows.setDefaultSort(m_metric == UsageMetric::Cost ? 8 : 7, true);
    m_rows.setRows(rows);

    m_state = r.hasData() ? QStringLiteral("ready") : QStringLiteral("empty");
    m_error.clear();
    emit stateChanged();
    emit reportChanged();
}

QVariantMap UsageController::dayInfo(int index) const
{
    if (index < 0 || index >= m_report.days.size()) return {};
    const auto &d = m_report.days[index];
    const bool known = m_report.metricKnown();
    QVariantMap info{{"label", dayLabel(d.day)}, {"claude", sumText(d.claudeSum, known)}, {"codex", sumText(d.codexSum, known)},
                     {"other", sumText(d.otherSum, known)}, {"total", sumText(d.totalSum(), known)}};
    for (const auto &m : m_models.models)
        if (index < m.days.size())
            info.insert("m:" + m.name, m_metric == UsageMetric::Cost ? (m.cost ? formatCost(m.days[index].cost) : notAvailable()) : formatCount(double(m.days[index].tokens)));
    return info;
}

void UsageController::rebuildModels()
{
    const auto &models = m_models.models;
    const bool cost = m_metric == UsageMetric::Cost;
    const auto dayValue = [&](const ModelUsage &m, const ModelDay &d) { return !cost ? double(d.tokens) : m.cost ? d.cost : 0.0; };
    double top = 0;
    for (const auto &m : models)
        for (const auto &d : m.days) top = qMax(top, dayValue(m, d));

    // The Models table: one row per model, in the order of the models, with a line of its days.
    m_modelRows.setColumns({"Model", "Per day", "Cost", "Share", "New input", "From cache", "To cache", "Output", "Agents"}, 1);
    m_modelRows.setDefaultSort(-1, false);
    QList<RowsModel::Row> rows;
    for (const auto &m : models) {
        RowsModel::Row row;
        row.id = m.name;
        row.texts = {m.name, QString(), modelCostText(m), m.cost ? percentText(m_models.totalCost > 0 ? *m.cost / m_models.totalCost : 0.0) : notAvailable(),
                     formatCount(double(m.input)), formatCount(double(m.cacheRead)), m.cacheWrite > 0 ? formatCount(double(m.cacheWrite)) : QString::fromUtf8("\u2013"),
                     formatCount(double(m.output)), QString::number(m.agents.size())};
        for (const auto &d : m.days) row.samples << (top > 0 ? dayValue(m, d) / top * 100.0 : 0.0); // on one scale for every model
        row.marks = {m.color, m.color};
        rows << row;
    }
    m_modelRows.setRows(rows);

    // The chosen model, or the first one.
    const ModelUsage *chosen = m_models.model(m_selectedModel);
    if (!chosen && !models.isEmpty()) chosen = &models.first();
    m_selectedModel = chosen ? chosen->name : QString();
    m_modelDetail.clear();
    if (!chosen) return;

    const auto tokenShare = [&](quint64 t) { return chosen->allTokens() > 0 ? double(t) / double(chosen->allTokens()) : 0.0; }; // its parts: all four kinds
    const auto shown = [&](std::optional<double> costValue, quint64 tokens) { return cost ? (chosen->cost && costValue ? (chosen->costIsLowerBound ? QStringLiteral("at least ") : QString()) + formatCost(costValue) : notAvailable()) : formatCount(double(tokens)); };
    const QString tokensOfAll = percentText(m_models.totalTokens > 0 ? double(chosen->tokens()) / double(m_models.totalTokens) : 0.0);
    QString summary = chosen->cost ? QStringLiteral("%1 of the cost with %2 of the tokens.").arg(percentText(m_models.totalCost > 0 ? *chosen->cost / m_models.totalCost : 0.0), tokensOfAll)
                                   : QStringLiteral("%1 of the tokens. No price is known for it.").arg(tokensOfAll);
    // No comparison when either side is partly without a price.
    QString compared = chosen->costIsLowerBound ? QString() : comparisonText(chosen->cost, chosen->previousCost, m_days);
    if (!compared.isEmpty()) summary += QStringLiteral(" It cost %1.").arg(compared.replace(QLatin1String("before"), QStringLiteral("the %1 days before").arg(m_days)));

    QVariantList days;
    const ModelDay *busiest = nullptr;
    double peak = 0;
    for (const auto &d : chosen->days) {
        peak = qMax(peak, dayValue(*chosen, d));
        if (!busiest || dayValue(*chosen, d) > dayValue(*chosen, *busiest)) busiest = &d;
    }
    for (const auto &d : chosen->days)
        days << QVariantMap{{"label", dayLabel(d.day)}, {"fraction", peak > 0 ? dayValue(*chosen, d) / peak : 0.0}, {"text", shown(d.cost, d.tokens)}};

    QVariantList parts;
    const struct { const char *name; quint64 tokens; double strength; } kinds[] = {
        {"Read from cache", chosen->cacheRead, 0.3}, {"Written to cache", chosen->cacheWrite, 0.55}, {"New input", chosen->input, 0.78}, {"Output", chosen->output, 1.0}};
    for (const auto &k : kinds) {
        if (k.tokens == 0) continue;
        const double share = tokenShare(k.tokens);
        parts << QVariantMap{{"name", k.name}, {"text", formatCount(double(k.tokens))}, {"fraction", share},
                             {"share", share < 0.01 ? QStringLiteral("<1%") : percentText(share)}, {"strength", k.strength}};
    }

    QVariantList agents;
    double agentTop = 0;
    for (const auto &a : chosen->agents) agentTop = qMax(agentTop, cost ? a.cost.value_or(0) : double(a.tokens));
    for (int i = 0; i < qMin(6, int(chosen->agents.size())); ++i) {
        const auto &a = chosen->agents[i];
        agents << QVariantMap{{"name", a.name}, {"text", shown(a.cost, a.tokens)}, {"bar", agentTop > 0 ? (cost ? a.cost.value_or(0) : double(a.tokens)) / agentTop : 0.0}};
    }

    m_modelDetail = {{"name", chosen->name}, {"color", chosen->color},
                     {"tool", chosen->tool ? agentLabel(*chosen->tool) : chosen->usedByBothTools ? QStringLiteral("Both tools") : QString()}, {"summary", summary},
                     {"busiest", busiest ? QVariantMap{{"label", dayLabel(busiest->day)}, {"text", shown(busiest->cost, busiest->tokens)}} : QVariantMap()},
                     {"days", days}, {"parts", parts}, {"agentsCount", QString::number(chosen->agents.size())},
                     {"averageCost", chosen->costIsLowerBound && chosen->costPerAgent() ? QStringLiteral("at least ") + formatCost(chosen->costPerAgent()) : formatCost(chosen->costPerAgent())}, {"topAgents", agents}};
}

// ---- machine ------------------------------------------------------------------------------------------

MachineController::MachineController(RpcFunction rpc, AgentLookup lookup, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_lookup(std::move(lookup))
{
    m_timer.setInterval(10000);
    connect(&m_timer, &QTimer::timeout, this, &MachineController::poll);
    m_sessions.setDefaultSort(-1, false);
}

void MachineController::setPeriod(const QString &period)
{
    const QString p = period == QLatin1String("day") ? QStringLiteral("day") : QStringLiteral("hour");
    if (p == m_period) return;
    m_period = p;
    emit periodChanged();
    if (m_active) refresh();
}

void MachineController::setActive(bool active)
{
    if (active == m_active) return;
    m_active = active;
    emit activeChanged();
    if (active) {
        refresh();
        m_timer.start();
    } else {
        m_timer.stop();
        ++m_generation; // an answer that is still on its way is not wanted
    }
}

void MachineController::poll() { if (m_active) refresh(); }

void MachineController::refresh()
{
    const int generation = ++m_generation;
    m_rpc(QString::fromLatin1(method::MachineStatusCall), QJsonObject{{"period", m_period}}, [this, generation](const RpcResult &r) {
        if (generation != m_generation) return;
        if (!r.ok) {
            m_status.reset();
            m_graphs.clear();
            m_state = r.errorCode == error_code::MethodNotFound ? QStringLiteral("unsupported") : QStringLiteral("error");
            m_error = r.errorCode == error_code::MethodNotFound ? QString::fromLatin1(kUnsupportedMachine) : r.errorMessage;
            emit stateChanged();
            emit statusChanged();
            return;
        }
        m_status = MachineStatus::fromJson(r.result.toObject());
        m_error.clear();
        rebuild();
    });
}

void MachineController::select(const QString &id)
{
    // Choosing an agent leaves the container, also when it is the agent that was already chosen.
    const bool leavesContainer = !m_selectedContainer.isEmpty();
    if (leavesContainer) {
        m_selectedContainer.clear();
        emit selectedContainerChanged();
    }
    if (id == m_selected && !leavesContainer) return;
    m_selected = id;
    emit selectedChanged();
    rebuild();
}

void MachineController::selectContainer(const QString &id)
{
    const MachineContainer *container = nullptr;
    for (const auto &c : m_containers)
        if (c.id == id) container = &c;
    if (!container) return;
    const bool changed = m_selectedContainer != id;
    m_selectedContainer = id;
    const bool agentChanged = !container->sessionId.isEmpty() && container->sessionId != m_selected;
    if (agentChanged) { m_selected = container->sessionId; emit selectedChanged(); }
    if (changed) emit selectedContainerChanged();
    if (changed || agentChanged) rebuild();
}

QString MachineController::containerFilter() const
{
    return m_filter == ContainerFilter::Agents ? QStringLiteral("agents") : m_filter == ContainerFilter::Others ? QStringLiteral("others") : QStringLiteral("all");
}

void MachineController::setContainerFilter(const QString &filter)
{
    const auto f = filter == QLatin1String("agents") ? ContainerFilter::Agents : filter == QLatin1String("others") ? ContainerFilter::Others : ContainerFilter::All;
    if (f == m_filter) return;
    m_filter = f;
    rebuild();
}

RowsModel *MachineController::containerGroupModel(int index)
{
    return index >= 0 && index < int(m_groupModels.size()) ? m_groupModels[index] : nullptr; // parented: the script never deletes it
}

namespace {
QString arrows(QString text) { return text.replace(QLatin1String(" -> "), QString::fromUtf8(" \u2192 ")); }
QString healthMark(ContainerHealth h)
{
    switch (h) {
    case ContainerHealth::Healthy: return QStringLiteral("positive");
    case ContainerHealth::Starting: return QStringLiteral("info");
    case ContainerHealth::Unhealthy: return QStringLiteral("negative");
    case ContainerHealth::None: break;
    }
    return QStringLiteral("neutral");
}
constexpr const char *kDockerNoAccess = "This account may not use Docker. Whether it may is decided by membership in the docker group, and that group gives full control of this computer, so add it only if you mean to.";
} // namespace

void MachineController::rebuildContainers(const MachineStatus &status, const QDateTime &now)
{
    m_containers.clear();
    m_containerGroups.clear();
    m_dockerFacts.clear();
    m_agentContainers.clear();
    m_containerDetail.clear();
    m_containersMessage.clear();
    m_containerSummary.clear();
    m_dockerEngine.clear();
    const auto docker = status.docker;
    m_dockerState = QStringLiteral("none"); // an older Core, or no Docker on this computer: nothing is shown
    if (docker && docker->state == DockerState::NotRunning) {
        m_dockerState = QStringLiteral("not_running");
        m_containersMessage = QStringLiteral("Docker is not running.");
    } else if (docker && docker->state == DockerState::NoAccess) {
        m_dockerState = QStringLiteral("no_access");
        m_containersMessage = QString::fromLatin1(kDockerNoAccess);
    } else if (docker && docker->state == DockerState::Running) {
        m_dockerState = QStringLiteral("running");
        m_containers = docker->containers;
        if (m_containers.isEmpty()) m_containersMessage = QStringLiteral("No containers are running.");
    }
    if (!m_selectedContainer.isEmpty()) {
        const bool there = std::any_of(m_containers.cbegin(), m_containers.cend(), [&](const MachineContainer &c) { return c.id == m_selectedContainer; });
        if (!there) { m_selectedContainer.clear(); emit selectedContainerChanged(); } // it stopped
    }
    const QString graphTitle = m_period == QLatin1String("hour") ? QStringLiteral("Last hour") : QStringLiteral("Last 24 hours");
    const QStringList titles{"Container", "State", "Image", graphTitle, "Now", "Memory", "Ports", "Up for"};
    m_containerHeader.setColumns(titles, 3);
    m_containerHeader.setDefaultSort(-1, false);
    if (m_dockerState != QLatin1String("running")) {
        for (auto &m : m_groupModels) m->setRows({});
        return;
    }

    const auto agentName = [&](const QString &id) { const auto s = m_lookup ? m_lookup(id) : std::nullopt; return s ? s->name : id; };
    double top = 5; // one scale for every line, so a quiet container looks quiet
    for (const auto &c : m_containers)
        for (const auto &v : c.cpuHistory) if (v) top = qMax(top, *v);
    const auto groups = groupContainers(m_containers, m_filter);
    QList<MachineContainer> shown;
    for (const auto &g : groups) shown << g.items;
    m_containerSummary = sy::containerSummary(shown);
    while (m_groupModels.size() < groups.size()) m_groupModels.push_back(new RowsModel(this));
    for (int i = 0; i < int(m_groupModels.size()); ++i) {
        if (i >= groups.size()) { m_groupModels[i]->setRows({}); continue; }
        const auto &g = groups[i];
        m_containerGroups << QVariantMap{{"title", g.sessionId.isEmpty() ? QStringLiteral("Not from an agent") : agentName(g.sessionId)},
                                         {"summary", sy::containerSummary(g.items)}, {"sessionId", g.sessionId}};
        m_groupModels[i]->setColumns(titles, 3);
        m_groupModels[i]->setDefaultSort(-1, false);
        QList<RowsModel::Row> rows;
        for (const auto &c : g.items) {
            RowsModel::Row row;
            row.id = c.id;
            QStringList published;
            for (const auto &p : c.ports) published << p.section(' ', 0, 0);
            row.texts = {c.name, healthLabel(c.health), c.image, QString(), formatLoadPercent(c.load.cpuPercent), formatBytes(c.load.memoryBytes), published.join(QLatin1String(", ")),
                         upFor(c.startedAt, now)};
            for (const auto &v : c.cpuHistory) row.samples << (v ? QVariant(*v / top * 100.0) : QVariant());
            row.accents = {false, c.health == ContainerHealth::Unhealthy};
            row.marks = {QString(), healthMark(c.health)};
            rows << row;
        }
        m_groupModels[i]->setRows(rows);
    }

    std::optional<double> cpu;
    std::optional<quint64> memory;
    int fromAgents = 0;
    for (const auto &c : m_containers) {
        if (c.load.cpuPercent) cpu = cpu.value_or(0) + *c.load.cpuPercent;
        if (c.load.memoryBytes) memory = memory.value_or(0) + *c.load.memoryBytes;
        if (!c.sessionId.isEmpty()) ++fromAgents;
    }
    m_dockerFacts = {QVariantMap{{"name", "Running"}, {"value", QStringLiteral("%1 (%2 from agents)").arg(m_containers.size()).arg(fromAgents)}},
                     QVariantMap{{"name", "Processor"}, {"value", formatLoadPercent(cpu)}},
                     QVariantMap{{"name", "Memory"}, {"value", formatBytes(memory)}},
                     QVariantMap{{"name", "Images on disk"}, {"value", formatBytes(docker->imagesBytes)}},
                     QVariantMap{{"name", "Volumes on disk"}, {"value", formatBytes(docker->volumesBytes)}}};
    m_dockerEngine = (docker->name + QLatin1Char(' ') + docker->version).trimmed();
    if (m_dockerEngine.isEmpty()) m_dockerEngine = QStringLiteral("Docker");

    // The chosen agent's own containers, the busiest first.
    for (const auto &g : groupContainers(m_containers, ContainerFilter::Agents))
        if (g.sessionId == m_selected)
            for (const auto &c : g.items)
                m_agentContainers << QVariantMap{{"id", c.id}, {"name", c.name}, {"mark", healthMark(c.health)},
                                                 {"text", formatLoadPercent(c.load.cpuPercent) + QString::fromUtf8(" \u00b7 ") + formatBytes(c.load.memoryBytes)}};

    for (const auto &c : m_containers) {
        if (c.id != m_selectedContainer) continue;
        const auto session = c.sessionId.isEmpty() || !m_lookup ? std::nullopt : m_lookup(c.sessionId);
        QVariantList facts{QVariantMap{{"name", "Processor"}, {"value", formatLoadPercent(c.load.cpuPercent)}},
                           QVariantMap{{"name", "Memory"}, {"value", c.load.memoryBytes ? formatBytes(c.load.memoryBytes) + (c.memoryLimitBytes ? QStringLiteral(" of ") + formatBytes(c.memoryLimitBytes) : QStringLiteral(", no limit")) : notAvailable()}},
                           QVariantMap{{"name", "Disk"}, {"value", formatRate(c.load.diskBytesPerSecond)}},
                           QVariantMap{{"name", "Network"}, {"value", formatRate(c.load.networkBytesPerSecond)}},
                           QVariantMap{{"name", "Up for"}, {"value", upFor(c.startedAt, now)}}};
        if (c.restarts > 0) facts << QVariantMap{{"name", "Restarted"}, {"value", QStringLiteral("%1 time%2").arg(c.restarts).arg(c.restarts == 1 ? "" : "s")}};
        QVariantList details;
        const auto detail = [&](const QString &name, const QStringList &values) { if (!values.isEmpty()) details << QVariantMap{{"name", name}, {"values", values}}; };
        detail("Image", {c.image});
        if (!c.project.isEmpty()) detail("Compose project", {c.service.isEmpty() ? c.project : c.project + QStringLiteral(", service ") + c.service});
        QStringList ports, mounts;
        for (const auto &p : c.ports) ports << arrows(p);
        for (const auto &m : c.mounts) mounts << arrows(m);
        detail("Ports", ports);
        if (!c.folder.isEmpty()) detail("Started from", {c.folder});
        detail("Folders it uses", mounts);
        detail("Volumes", c.volumes);
        detail("ID", {c.id});
        m_containerDetail = {{"id", c.id}, {"name", c.name}, {"mark", healthMark(c.health)}, {"healthLabel", healthLabel(c.health)},
                             {"agentId", c.sessionId}, {"agentName", c.sessionId.isEmpty() ? QString() : session ? session->name : c.sessionId},
                             {"why", containerWhy(c.relation, session ? QFileInfo(session->repoPath).fileName() : QString())}, {"facts", facts}, {"details", details}};
    }
}

void MachineController::rebuild()
{
    if (!m_status) return;
    const auto &status = *m_status;
    const auto loads = sessionLoads(status);
    bool known = false;
    for (const auto &l : loads) known = known || l.sessionId == m_selected;
    if (!known) {
        m_selected = loads.isEmpty() ? QString() : loads.first().sessionId;
        emit selectedChanged();
    }
    const auto session = [&](const QString &id) { return m_lookup ? m_lookup(id) : std::nullopt; };
    const auto nameOf = [&](const QString &id) { const auto s = session(id); return s ? s->name : id; };
    m_selectedName = m_selected.isEmpty() ? QString() : nameOf(m_selected);

    m_graphData.clear();
    m_graphs.clear();
    if (!status.history.isEmpty()) {
        for (Resource res : {Resource::Cpu, Resource::Memory, Resource::Disk, Resource::Network}) {
            const auto g = buildGraph(status, res, m_selected);
            m_graphData << g;
            QVariantList series;
            for (const auto &s : g.series) {
                QVariantList values;
                for (const auto &v : s.values) values << maybe(v);
                const QString label = s.key == "all" ? QStringLiteral("All") : s.key == "agents" ? QStringLiteral("Agents") : m_selectedName;
                series << QVariantMap{{"key", s.key}, {"label", label}, {"values", values},
                                      {"current", formatResource(res, s.values.isEmpty() ? std::nullopt : s.values.last())}};
            }
            QVariantList ticks, xs;
            for (const auto &t : g.ticks) ticks << QVariantMap{{"fraction", g.max > 0 ? t.value / g.max : 0}, {"label", t.label}};
            for (double f : {0.0, 0.5, 1.0}) {
                const int i = sampleAt(g.times.size(), f);
                xs << QVariantMap{{"fraction", f}, {"label", i >= 0 ? clock(g.times[i]) : QString()}};
            }
            const auto cur = g.current();
            m_graphs << QVariantMap{{"id", resourceTitle(res).toLower()}, {"title", resourceTitle(res)}, {"current", formatResource(res, cur)},
                                    {"max", g.max}, {"series", series}, {"ticks", ticks}, {"xLabels", xs},
                                    {"description", QStringLiteral("%1, now %2 for the whole computer").arg(resourceTitle(res), formatResource(res, cur))}};
        }
    }

    rebuildContainers(status, QDateTime::currentDateTimeUtc());
    const bool withContainers = m_dockerState == QLatin1String("running");

    // The sessions table, busiest first.
    QStringList sessionColumns{"Session", "State", m_period == "hour" ? "Processor, last hour" : "Processor, today", "Now", "Memory", "Disk writes"};
    if (withContainers) sessionColumns << "Containers";
    sessionColumns << "Folder size";
    m_sessions.setColumns(sessionColumns, 2);
    QList<RowsModel::Row> rows;
    for (const auto &l : loads) {
        const auto s = session(l.sessionId);
        std::optional<quint64> folder;
        for (const auto &ms : status.sessions) if (ms.sessionId == l.sessionId) folder = ms.folderBytes;
        QVariantList samples;
        for (const auto &v : l.cpuHistory) samples << maybe(v);
        RowsModel::Row row;
        row.id = l.sessionId;
        row.texts = {s ? s->name : l.sessionId, s ? stateLabel(s->state) : QString(), QString(), formatPercent(l.now.cpuPercent),
                     formatBytes(l.now.memoryBytes), formatRate(l.now.diskBytesPerSecond)};
        if (withContainers) {
            const int count = std::count_if(m_containers.cbegin(), m_containers.cend(), [&](const MachineContainer &c) { return c.sessionId == l.sessionId; });
            row.texts << (count > 0 ? QString::number(count) : QString::fromUtf8("\u2013"));
        }
        row.texts << formatBytes(folder);
        row.samples = samples;
        rows << row;
    }
    m_sessions.setRows(rows);

    // The selected session: gauges, processes.
    m_gauges.clear();
    m_processes.clear();
    m_processSummary.clear();
    m_effect.clear();
    if (!m_selected.isEmpty()) {
        Load now;
        if (!status.history.isEmpty()) now = status.history.last().sessions.value(m_selected);
        for (Resource res : {Resource::Cpu, Resource::Memory, Resource::Disk, Resource::Network}) {
            const auto v = resourceValue(now, res);
            const auto f = gaugeFraction(res, v, status, m_selected);
            m_gauges << QVariantMap{{"label", resourceTitle(res)}, {"text", formatResource(res, v)}, {"fraction", f ? *f : -1.0},
                                    {"percentText", f ? QString::number(qRound(*f * 100)) + QLatin1String("%") : notAvailable()}};
        }
        for (const auto &ms : status.sessions) {
            if (ms.sessionId != m_selected) continue;
            for (const auto &p : ms.processes)
                m_processes << QVariantMap{{"name", p.count > 1 ? QStringLiteral("%1 (%2)").arg(p.name).arg(p.count) : p.name},
                                           {"value", formatPercent(p.cpuPercent) + QStringLiteral("  ") + formatBytes(p.memoryBytes)}};
            m_processSummary = QStringLiteral("%1 processes").arg(ms.processCount);
        }
        m_effect = effectSentence(status, m_selected, !loads.isEmpty() && loads.first().sessionId == m_selected);
    }

    // This computer today.
    m_today.clear();
    if (status.today) {
        const auto &d = *status.today;
        m_today << QVariantMap{{"name", "Busiest minute"}, {"value", clock(d.busiestAt) + QStringLiteral(", ") + formatPercent(d.busiestCpuPercent)}}
                << QVariantMap{{"name", "Most memory in use"}, {"value", formatBytes(d.peakMemoryBytes)}}
                << QVariantMap{{"name", "Written to disk by agents"}, {"value", formatBytes(d.agentsWrittenBytes)}};
    }
    if (status.diskFreeBytes) m_today << QVariantMap{{"name", "Free disk space"}, {"value", formatBytes(status.diskFreeBytes)}};

    m_state = status.history.isEmpty() ? QStringLiteral("collecting") : QStringLiteral("ready");
    emit stateChanged();
    emit statusChanged();
}

QVariantMap MachineController::hover(int graph, double fraction) const
{
    if (graph < 0 || graph >= m_graphData.size()) return {};
    const auto &g = m_graphData[graph];
    const int i = sampleAt(g.times.size(), fraction);
    if (i < 0) return {};
    QVariantList items;
    for (const auto &s : g.series) {
        const QString label = s.key == "all" ? QStringLiteral("All") : s.key == "agents" ? QStringLiteral("Agents") : m_selectedName;
        items << QVariantMap{{"key", s.key}, {"label", label}, {"text", formatResource(g.resource, s.values.value(i))}};
    }
    return {{"index", i}, {"time", clock(g.times[i])}, {"items", items},
            {"fraction", g.times.size() > 1 ? double(i) / (g.times.size() - 1) : 0.0}};
}

// ---- files of the AI tools ----------------------------------------------------------------------------

ToolFilesController::ToolFilesController(RpcFunction rpc, QObject *parent) : QObject(parent), m_rpc(std::move(rpc)) {}

void ToolFilesController::setState(const QString &state, const QString &error)
{
    m_state = state;
    m_error = error;
    emit stateChanged();
}

namespace {
QString groupOf(ToolFileKind k)
{
    switch (k) {
    case ToolFileKind::Instructions: return QStringLiteral("Instructions");
    case ToolFileKind::Agent: return QStringLiteral("Agents");
    case ToolFileKind::Command: return QStringLiteral("Commands");
    case ToolFileKind::Settings: return QStringLiteral("Settings files");
    }
    return {};
}
QString describe(const ToolFile &f)
{
    const QString who = agentLabel(f.agent);
    switch (f.kind) {
    case ToolFileKind::Instructions: return QStringLiteral("Read at the start of every %1 session").arg(who);
    case ToolFileKind::Agent: return QStringLiteral("An agent %1 can hand work to").arg(who);
    case ToolFileKind::Command: return QStringLiteral("A command you can type in %1").arg(who);
    case ToolFileKind::Settings: return f.agent == AgentKind::Codex ? QStringLiteral("Model and connected servers") : QStringLiteral("Permissions, hooks and the default model");
    }
    return {};
}
} // namespace

QVariantList ToolFilesController::files() const
{
    QVariantList out;
    for (auto kind : {ToolFileKind::Instructions, ToolFileKind::Agent, ToolFileKind::Command, ToolFileKind::Settings})
        for (const auto &f : m_files) {
            if (f.kind != kind) continue;
            out << QVariantMap{{"id", f.id}, {"group", groupOf(f.kind)}, {"name", f.name}, {"path", f.path}, {"agent", toWire(f.agent)},
                               {"agentLabel", agentLabel(f.agent)}, {"exists", f.exists}, {"problem", f.problem},
                               {"unsaved", f.id == m_selectedId && dirty()}};
        }
    return out;
}

QVariantMap ToolFilesController::selected() const
{
    for (const auto &f : m_files)
        if (f.id == m_selectedId)
            return {{"id", f.id}, {"name", f.name}, {"path", f.path}, {"agent", toWire(f.agent)}, {"agentLabel", agentLabel(f.agent)},
                    {"exists", f.exists}, {"problem", f.problem}, {"description", describe(f)}};
    return {};
}

void ToolFilesController::refresh()
{
    m_rpc(QString::fromLatin1(method::ToolFilesList), {}, [this](const RpcResult &r) {
        if (!r.ok) {
            setState(r.errorCode == error_code::MethodNotFound ? QStringLiteral("unsupported") : QStringLiteral("error"),
                     r.errorCode == error_code::MethodNotFound ? QString::fromLatin1(kUnsupportedFiles) : r.errorMessage);
            return;
        }
        m_files.clear();
        for (const auto &v : r.result.toArray()) m_files << ToolFile::fromJson(v.toObject());
        setState(QStringLiteral("ready"));
        emit filesChanged();
        bool known = false;
        for (const auto &f : m_files) known = known || f.id == m_selectedId;
        const bool wasGone = m_gone;
        m_gone = false;
        if (!known && dirty()) {
            // Another file is not opened over the owner's edit: the file stays in the list, marked, with its text.
            m_gone = true;
            m_files << m_current.file;
            emit filesChanged();
        } else if (!known && !m_files.isEmpty()) {
            // The first file in the order the list shows it.
            const auto list = files();
            open(list.first().toMap().value("id").toString());
        }
        if (wasGone != m_gone) emit messageChanged();
    });
}

void ToolFilesController::open(const QString &id)
{
    const int generation = ++m_generation;
    m_selectedId = id;
    m_pending.clear();
    m_conflict = false;
    m_gone = false;
    m_saveError.clear();
    m_savedMessage.clear();
    m_text.clear();
    m_savedText.clear();
    m_loaded = false;
    m_current = {};
    ToolFile file;
    for (const auto &f : m_files) if (f.id == id) file = f;
    m_current.file = file;
    emit pendingChanged();
    emit messageChanged();
    if (!file.problem.isEmpty()) {
        m_loaded = true; // shown, with the reason, and not editable
        m_loading = false;
        emit selectedChanged();
        emit textChanged();
        emit filesChanged();
        return;
    }
    m_loading = true;
    emit selectedChanged();
    emit textChanged();
    emit filesChanged();
    m_rpc(QString::fromLatin1(method::ToolFilesRead), QJsonObject{{"id", id}}, [this, generation](const RpcResult &r) {
        if (generation != m_generation) return;
        m_loading = false;
        if (!r.ok) {
            m_saveError = QStringLiteral("Could not read this file: ") + r.errorMessage;
            emit messageChanged();
            emit selectedChanged();
            return;
        }
        m_current = ToolFileContent::fromJson(r.result.toObject());
        m_text = m_savedText = m_current.content;
        m_loaded = true;
        emit selectedChanged();
        emit textChanged();
        emit filesChanged();
    });
}

void ToolFilesController::setText(const QString &text)
{
    if (!editable() || text == m_text) return;
    m_text = text;
    if (!m_savedMessage.isEmpty()) { m_savedMessage.clear(); emit messageChanged(); }
    emit textChanged();
    emit filesChanged();
}

namespace {
// What a text editor makes of file text: every line end is "\n" and a non-breaking space is a space. `map[i]` is
// where the i-th shown character starts in the file text (the last entry is the end).
QString asShown(const QString &raw, QList<int> *map = nullptr)
{
    QString shown;
    if (map) map->clear();
    for (int i = 0; i < raw.size(); ++i) {
        const QChar c = raw[i];
        if (map) map->append(i);
        if (c == QLatin1Char('\r')) {
            shown += QLatin1Char('\n');
            if (i + 1 < raw.size() && raw[i + 1] == QLatin1Char('\n')) ++i;
        } else if (c == QChar(0x2028) || c == QChar(0x2029)) {
            shown += QLatin1Char('\n');
        } else if (c == QChar(0x00A0)) {
            shown += QLatin1Char(' ');
        } else {
            shown += c;
        }
    }
    if (map) map->append(raw.size());
    return shown;
}
} // namespace

QString ToolFilesController::viewText() const { return asShown(m_text); }

void ToolFilesController::editFromView(const QString &view)
{
    if (!editable()) return;
    QList<int> map;
    const QString shown = asShown(m_text, &map);
    if (view == shown) return; // the editor only echoed what it was given
    int prefix = 0;
    const int limit = qMin(shown.size(), view.size());
    while (prefix < limit && shown[prefix] == view[prefix]) ++prefix;
    int suffix = 0;
    while (suffix < limit - prefix && shown[shown.size() - 1 - suffix] == view[view.size() - 1 - suffix]) ++suffix;
    QString inserted = view.mid(prefix, view.size() - prefix - suffix);
    if (m_text.contains(QLatin1String("\r\n"))) inserted.replace(QLatin1Char('\n'), QLatin1String("\r\n")); // new lines end like the rest
    setText(m_text.left(map[prefix]) + inserted + m_text.mid(map[shown.size() - suffix]));
}

void ToolFilesController::requestSelect(const QString &id)
{
    if (id == m_selectedId || id.isEmpty()) return;
    if (dirty()) {
        m_pending = id;
        emit pendingChanged();
        return;
    }
    open(id);
}

void ToolFilesController::resolvePending(const QString &action)
{
    if (m_pending.isEmpty()) return;
    if (action == QLatin1String("save")) {
        save();
    } else if (action == QLatin1String("discard")) {
        const QString id = m_pending;
        m_text = m_savedText;
        open(id);
    } else {
        m_pending.clear();
        emit pendingChanged();
    }
}

void ToolFilesController::save()
{
    if (!dirty() || m_saving) return;
    m_saving = true;
    m_saveError.clear();
    m_savedMessage.clear();
    m_conflict = false;
    emit savingChanged();
    emit messageChanged();
    const QString sent = m_text, id = m_selectedId;
    const QJsonValue revision = m_current.revision.isEmpty() ? QJsonValue(QJsonValue::Null) : QJsonValue(m_current.revision);
    m_rpc(QString::fromLatin1(method::ToolFilesSave), QJsonObject{{"id", id}, {"content", sent}, {"revision", revision}}, [this, sent, id](const RpcResult &r) {
        m_saving = false;
        emit savingChanged();
        if (id != m_selectedId) return;
        if (r.ok) {
            const auto saved = ToolFileContent::fromJson(r.result.toObject());
            m_current.revision = saved.revision;
            m_savedText = sent;
            for (auto &f : m_files) if (f.id == id) f = saved.file.id.isEmpty() ? f : saved.file;
            m_savedMessage = QStringLiteral("Saved %1").arg(m_current.file.name);
            emit messageChanged();
            emit textChanged();
            emit filesChanged();
            emit saveFinished(true);
            if (!m_pending.isEmpty()) open(m_pending);
            return;
        }
        m_pending.clear();
        emit pendingChanged();
        if (r.errorCode == error_code::Conflict) m_conflict = true; else m_saveError = r.errorMessage;
        emit messageChanged();
        emit saveFinished(false);
    });
}

void ToolFilesController::revert()
{
    m_text = m_savedText;
    m_saveError.clear();
    m_conflict = false;
    emit messageChanged();
    emit textChanged();
    emit filesChanged();
}

void ToolFilesController::reload()
{
    const QString id = m_selectedId;
    m_text = m_savedText; // what was typed is given up: the screen asked first
    open(id);
}

void ToolFilesController::keepEditing()
{
    m_conflict = false;
    emit messageChanged();
}

} // namespace sy

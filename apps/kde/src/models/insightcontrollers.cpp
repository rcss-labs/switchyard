#include "insightcontrollers.h"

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

void UsageController::refresh()
{
    const int generation = ++m_generation;
    m_rpc(QString::fromLatin1(method::UsageHistoryCall), QJsonObject{{"days", m_days}}, [this, generation](const RpcResult &r) {
        if (generation != m_generation) return;
        if (!r.ok) {
            m_state = r.errorCode == error_code::MethodNotFound ? QStringLiteral("unsupported") : QStringLiteral("error");
            m_error = r.errorCode == error_code::MethodNotFound ? QString::fromLatin1(kUnsupportedUsage) : r.errorMessage;
            emit stateChanged();
            return;
        }
        m_history = UsageHistory::fromJson(r.result.toObject());
        m_error.clear();
        rebuild();
    });
}

void UsageController::rebuild()
{
    if (!m_history) return;
    m_report = buildUsageReport(*m_history, m_metric);
    const auto &r = m_report;
    const QString period = QStringLiteral("last %1 days").arg(m_days);

    m_figures = {
        QVariantMap{{"label", "Estimated cost"}, {"value", formatCost(r.cost)},
                    {"note", r.unpricedModels.isEmpty() ? period
                    : r.cost ? period + QStringLiteral(", at least: no price for ") + r.unpricedModels.join(", ")
                             : period + QStringLiteral(", no price for ") + r.unpricedModels.join(", ")}},
        QVariantMap{{"label", "Tokens"}, {"value", formatCount(r.tokens)}, {"note", QStringLiteral("in and out")}},
        QVariantMap{{"label", "Agents worked"}, {"value", formatHours(r.workedSeconds)}, {"note", QStringLiteral("%1 agents").arg(r.sessionCount)}},
        QVariantMap{{"label", "Waited for me"}, {"value", formatHours(r.waitedSeconds)}, {"note", QStringLiteral("approvals, plans, questions")}}};

    m_notes.clear();
    if (r.timesSince.isValid())
        m_notes << QStringLiteral("Worked and waited times count only since %1, when Switchyard Core began to record state changes.").arg(QLocale::c().toString(r.timesSince.toLocalTime().date(), QStringLiteral("d MMM yyyy")));
    if (!r.unpricedModels.isEmpty())
        m_notes << (r.cost ? QStringLiteral("There is no price for %1, so the cost is at least this much.").arg(r.unpricedModels.join(", "))
                           : QStringLiteral("There is no price for %1, so its cost is not known.").arg(r.unpricedModels.join(", ")));

    m_chartMessage = r.metricKnown() ? QString()
        : (m_metric == UsageMetric::Cost && r.tokens ? QStringLiteral("No cost to draw: Core has no price for the models used in these days. Tokens are shown under Tokens.")
                                                     : QStringLiteral("Nothing to draw: Core has recorded no usage in these days."));
    double top = 0;
    for (const auto &d : r.days) top = qMax(top, d.total());
    const double max = niceCeiling(top * 1.05);
    m_ticks.clear();
    for (double f : {0.0, 0.5, 1.0}) m_ticks << QVariantMap{{"fraction", f}, {"label", valueText(max * f)}};
    m_chart.clear();
    for (const auto &d : r.days)
        m_chart << QVariantMap{{"day", d.day.toString(Qt::ISODate)}, {"label", dayLabel(d.day)},
                               {"claude", d.claude}, {"codex", d.codex}, {"other", d.other}, {"total", d.total()},
                               {"claudeFraction", d.claude / max}, {"codexFraction", d.codex / max}, {"otherFraction", d.other / max}};
    const bool known = r.metricKnown();
    m_legend = {QVariantMap{{"agent", "claude"}, {"label", "Claude Code"}, {"text", sumText(r.claudeSum(), known)}},
                QVariantMap{{"agent", "codex"}, {"label", "Codex"}, {"text", sumText(r.codexSum(), known)}}};
    const Sum other = r.otherSum();
    if (other.known + other.unknown > 0)
        m_legend << QVariantMap{{"agent", "other"}, {"label", "Deleted agents"}, {"text", sumText(other, known)}};
    Sum all;
    all.add(r.claudeSum());
    all.add(r.codexSum());
    all.add(other);
    m_summary = QStringLiteral("%1 per day over the last %2 days: %3 in total, Claude Code %4, Codex %5.")
                    .arg(m_metric == UsageMetric::Cost ? "Cost" : "Tokens").arg(m_days).arg(sumText(all, known), sumText(r.claudeSum(), known), sumText(r.codexSum(), known));

    m_groups.clear();
    const auto groups = groupUsage(*m_history, m_dimension, m_metric);
    const double topValue = groups.isEmpty() ? 1 : qMax(groups.first().value, 1e-9);
    m_groupsMessage = groups.isEmpty() ? QStringLiteral("Nobody to rank yet: no agent has a recorded %1 in these days.").arg(m_metric == UsageMetric::Cost ? "cost" : "token count") : QString();
    for (const auto &g : groups)
        m_groups << QVariantMap{{"name", g.name}, {"text", valueText(g.value)}, {"note", QString::number(qRound(g.share * 100)) + QLatin1String("%")},
                                {"bar", g.value / topValue}, {"agent", g.agent ? toWire(*g.agent) : QString()}};

    m_facts = {QVariantMap{{"name", "Agents finished"}, {"value", QString::number(r.finished)}},
               QVariantMap{{"name", "Pull requests opened"}, {"value", QString::number(r.pullRequests)}},
               QVariantMap{{"name", "Approvals I allowed"}, {"value", QString::number(r.approvalsAllowed)}},
               QVariantMap{{"name", "Approvals I denied"}, {"value", QString::number(r.approvalsDenied)}}};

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
    return {{"label", dayLabel(d.day)}, {"claude", sumText(d.claudeSum, known)}, {"codex", sumText(d.codexSum, known)},
            {"other", sumText(d.otherSum, known)}, {"total", sumText(d.totalSum(), known)}};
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
    if (id == m_selected) return;
    m_selected = id;
    emit selectedChanged();
    rebuild();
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

    // The sessions table, busiest first.
    m_sessions.setColumns({"Session", "State", m_period == "hour" ? "Processor, last hour" : "Processor, today", "Now", "Memory", "Disk writes", "Folder size"}, 2);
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
                     formatBytes(l.now.memoryBytes), formatRate(l.now.diskBytesPerSecond), formatBytes(folder)};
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
    case ToolFileKind::Settings: return f.agent == AgentKind::Codex ? QStringLiteral("Model, sandbox and connected servers") : QStringLiteral("Permissions, hooks and the default model");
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

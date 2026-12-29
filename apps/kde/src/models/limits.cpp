#include "models/limits.h"

#include <QDateTime>
#include <QJsonArray>
#include <QLocale>
#include <memory>

#include "models/question.h" // stepsFromJson
#include "models/questionscontroller.h"

namespace sy {

LimitsController::LimitsController(RpcFunction rpc, Sources sources, QuestionsController *terminals, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_sources(std::move(sources)), m_terminals(terminals) {}
void LimitsController::setSupported(bool on)
{
    m_supported = on;
    if (!on) {
        m_clock.stop();
        m_taken = ++m_asked;
        m_limits = {};
        bump();
        return;
    }
    m_clock.setInterval(30000);
    connect(&m_clock, &QTimer::timeout, this, &LimitsController::changed, Qt::UniqueConnection);
    m_clock.start();
    bump();
    const int asked = ++m_asked;
    m_rpc(QString::fromLatin1(method::LimitsGet), {}, [this, asked](const RpcResult &r) {
        if (asked <= m_taken || !r.ok) return;
        m_taken = asked;
        m_limits = r.result.toObject();
        bump();
    });
}

double LimitsController::now() const { return double(QDateTime::currentMSecsSinceEpoch()); }

void LimitsController::bump()
{
    ++m_revision;
    emit changed();
}

void LimitsController::took(const QJsonObject &limits)
{
    if (!m_supported) return;
    m_taken = ++m_asked; // an answer still on its way is older than this
    if (limits == m_limits) return;
    m_limits = limits;
    bump();
}

void LimitsController::sessionChanged(const Session &session)
{
    // Agents report often: only a stop that comes or goes redraws anything.
    const bool was = m_stopped.contains(session.id);
    if (session.limitStop) m_stopped.insert(session.id);
    else m_stopped.remove(session.id);
    if (was || session.limitStop) bump();
}

void LimitsController::settingsChanged() { bump(); }

namespace {
QDateTime timeOf(const QJsonObject &o, const char *key) { return QDateTime::fromString(o.value(QLatin1String(key)).toString(), Qt::ISODateWithMs); }

QString clockText(const QDateTime &at, const QDateTime &now)
{
    const QLocale english(QLocale::English);
    const QDateTime local = at.toLocalTime();
    const qint64 days = now.toLocalTime().date().daysTo(local.date());
    if (days == 0) return local.toString(QStringLiteral("HH:mm"));
    if (days > -7 && days < 7) return english.toString(local, QStringLiteral("dddd HH:mm"));
    return english.toString(local, QStringLiteral("d MMM HH:mm"));
}

QString lengthText(const QJsonObject &window)
{
    const QString id = window.value("id").toString();
    if (id == "five_hours") return QStringLiteral("5 hours");
    if (id == "week") return QStringLiteral("week");
    const int minutes = window.value("minutes").toInt();
    if (minutes >= 1440 && minutes % 1440 == 0) return QStringLiteral("%1 days").arg(minutes / 1440);
    if (minutes >= 60 && minutes % 60 == 0) return QStringLiteral("%1 hours").arg(minutes / 60);
    return minutes > 0 ? QStringLiteral("%1 minutes").arg(minutes) : QStringLiteral("other window");
}

bool past(const QDateTime &at, const QDateTime &now) { return at.isValid() && at <= now; }
}

QString LimitsController::clock(const QDateTime &at, double nowMs) const
{
    return clockText(at, QDateTime::fromMSecsSinceEpoch(qint64(nowMs)));
}

static bool atLimit(const QVariantMap &option, double nowMs)
{
    const QDateTime resets = option.value("resetsAt").toDateTime();
    return option.value("limitReached").toBool() && (!resets.isValid() || double(resets.toMSecsSinceEpoch()) > nowMs);
}

QVariantList LimitsController::offerOrder(const QVariantList &options, double nowMs) const
{
    QVariantList out = options;
    std::stable_partition(out.begin(), out.end(), [nowMs](const QVariant &option) { return !atLimit(option.toMap(), nowMs); });
    return out;
}

QString LimitsController::limitWords(const QVariantMap &option, double nowMs) const
{
    if (!atLimit(option, nowMs)) return {};
    const QDateTime resets = option.value("resetsAt").toDateTime();
    return resets.isValid() ? QStringLiteral("New at ") + clock(resets, nowMs) : QStringLiteral("At its limit");
}

QString LimitsController::toolName(const QString &agent) const
{
    return agent == "claude" ? QStringLiteral("Claude Code") : agent == "codex" ? QStringLiteral("Codex")
           : agent == "opencode" ? QStringLiteral("OpenCode") : agent;
}

QVariantList LimitsController::tools(double nowMs) const
{
    const QDateTime now = QDateTime::fromMSecsSinceEpoch(qint64(nowMs));
    QVariantList out;
    for (const auto &value : m_limits.value("tools").toArray()) {
        const QJsonObject tool = value.toObject();
        const QString host = tool.value("host").toString();
        const QString name = toolName(tool.value("agent").toString()) + (host.isEmpty() ? QString() : " on " + host);
        QVariantList windows;
        bool told = false;
        for (const auto &w : tool.value("windows").toArray()) {
            const QJsonObject window = w.toObject();
            const QDateTime resets = timeOf(window, "resets_at"), asOf = timeOf(window, "as_of"), full = timeOf(window, "full_at");
            const bool fresh = past(resets, now);
            const bool figure = window.value("used_percent").isDouble() && !fresh;
            const QString at = resets.isValid() ? clockText(resets, now) : QString();
            const QString newAt = at.isEmpty() ? QString() : "new at " + at;
            const auto and_ = [&newAt](const QString &first) { return newAt.isEmpty() ? first : first + ", " + newAt; };
            const QString outlook = window.value("outlook").toString();
            QString line;
            if (fresh) line = "new since " + at;
            else if (window.value("reached").toBool()) line = and_(QStringLiteral("limit reached"));
            else if (!figure) line = newAt.isEmpty() ? QStringLiteral("not told") : newAt;
            // A time of the past is never promised: then the outlook is unknown.
            else if (outlook == "full_before_reset" && full.isValid() && full > now) line = and_("at this speed full at " + clockText(full, now));
            else if (outlook == "enough") line = at.isEmpty() ? QStringLiteral("enough") : "enough until " + at;
            else line = newAt;
            told = told || figure || fresh;
            windows << QVariantMap{{"label", name + ", " + lengthText(window)},
                                   {"percent", figure ? qRound(window.value("used_percent").toDouble()) : -1},
                                   {"line", line},
                                   {"age", figure && asOf.isValid() && asOf.secsTo(now) > 300 ? "as of " + clockText(asOf, now) : QString()}};
        }
        const QJsonValue credits = tool.value("credits");
        out << QVariantMap{{"name", name},
                           {"problem", tool.value("problem").toString()},
                           {"credits", credits.isBool() ? (credits.toBool() ? QStringLiteral("Credits left: yes") : QStringLiteral("Credits left: no")) : QString()},
                           {"continues", tool.value("continues_itself").toBool() ? name + " continues by itself" : QString()},
                           {"notTold", told ? QString() : name + " does not tell how much is left"},
                           {"windows", windows}};
    }
    return out;
}

QString LimitsController::summary(double nowMs) const
{
    const QDateTime now = QDateTime::fromMSecsSinceEpoch(qint64(nowMs));
    QStringList parts;
    for (const auto &value : m_limits.value("tools").toArray()) {
        const QJsonObject tool = value.toObject();
        const QString host = tool.value("host").toString();
        QString name = tool.value("agent").toString() == "claude" ? QStringLiteral("Claude") : toolName(tool.value("agent").toString());
        if (!host.isEmpty()) name += " (" + host + ')';
        int most = -1;
        bool full = false;
        for (const auto &w : tool.value("windows").toArray()) {
            const QJsonObject window = w.toObject();
            if (past(timeOf(window, "resets_at"), now)) continue;
            full = full || window.value("reached").toBool();
            if (window.value("used_percent").isDouble()) most = std::max(most, qRound(window.value("used_percent").toDouble()));
        }
        parts << name + (full ? QStringLiteral(" full") : most < 0 ? QStringLiteral(" ?") : QStringLiteral(" %1%").arg(most));
    }
    return parts.join(QStringLiteral(" \u00b7 "));
}

QString LimitsController::waitingLine(double nowMs) const
{
    const QJsonArray waiting = m_limits.value("waiting").toArray();
    if (waiting.isEmpty()) return QStringLiteral("No agent waits for a limit.");
    QDateTime first;
    int timed = 0;
    for (const auto &value : waiting) {
        const QDateTime at = timeOf(value.toObject(), "continues_at");
        if (!at.isValid()) continue;
        ++timed;
        if (!first.isValid() || at < first) first = at;
    }
    if (timed == 0)
        return QStringLiteral("%1 stopped with no known reset time: nothing is typed")
            .arg(waiting.size() == 1 ? QStringLiteral("1 agent") : QStringLiteral("%1 agents").arg(waiting.size()));
    const QDateTime now = QDateTime::fromMSecsSinceEpoch(qint64(nowMs));
    if (first <= now)
        return QStringLiteral("%1: the limit reset at %2")
            .arg(timed == 1 ? QStringLiteral("1 agent waits") : QStringLiteral("%1 agents wait").arg(timed), clockText(first, now));
    const QString go = switchOn(QStringLiteral("continue_after_limit")) ? (timed == 1 ? "goes on" : "go on") : "would go on";
    return QStringLiteral("%1 %2 at %3")
        .arg(timed == 1 ? QStringLiteral("1 agent") : QStringLiteral("%1 agents").arg(timed), go, clockText(first, now));
}

QString LimitsController::suggested() const
{
    if (!m_supported || !switchOn(QStringLiteral("suggest_agent_by_limits"))) return {};
    return m_limits.value("suggested_agent").toString();
}

QString LimitsController::stopLine(const QString &session, double nowMs) const
{
    const auto s = m_sources.session(session);
    if (!m_supported || !s || !s->limitStop) return {};
    const LimitStop &stop = *s->limitStop;
    const QDateTime now = QDateTime::fromMSecsSinceEpoch(qint64(nowMs));
    QString line = !stop.resetsAt.isValid() ? QStringLiteral("Limit reached; no reset time is known")
        : stop.resetsAt > now ? "Limit reached, new at " + clockText(stop.resetsAt, now)
                              : "Limit reached; it reset at " + clockText(stop.resetsAt, now);
    if (stop.continued >= 3) line += QStringLiteral(". Continued %1 times; nothing more is typed").arg(stop.continued);
    return line;
}

bool LimitsController::switchOn(const QString &key) const
{
    const auto pending = m_pending.constFind(key);
    return pending != m_pending.constEnd() ? pending->second : m_sources.settings().value(key).toBool();
}

void LimitsController::setSwitch(const QString &key, bool on)
{
    if (!m_supported || on == switchOn(key)) return;
    const int save = ++m_saves;
    m_pending.insert(key, {save, on});
    m_problem.clear();
    bump();
    const auto done = [this, key, save] {
        if (m_pending.value(key).first == save) m_pending.remove(key);
        bump();
    };
    // Only the key that was changed: a second switch, changed meanwhile, is not put back by this one.
    m_rpc(QString::fromLatin1(method::SettingsSave), {{"settings", QJsonObject{{key, on}}}}, [this, done](const RpcResult &saved) {
        if (!saved.ok) {
            m_problem = saved.errorMessage;
            done();
            return;
        }
        m_rpc(QString::fromLatin1(method::SettingsGet), {}, [this, done](const RpcResult &read) {
            if (read.ok) m_sources.settingsRead(read.result.toObject());
            done();
        });
    });
}

void LimitsController::answer(const QString &typeId, const QString &refused)
{
    QJsonObject params{{"type_id", typeId}, {"typed", refused.isEmpty()}};
    if (!refused.isEmpty()) params.insert("reason", refused);
    m_rpc(QString::fromLatin1(method::TerminalsTyped), params, [](const RpcResult &) {});
}

/// A switch that is stopping, reading or starting the engine: the working one is about to change.
static bool switchEnds(const Session &s)
{
    return s.switching && (s.switching->phase == SwitchPhase::Stopping || s.switching->phase == SwitchPhase::Reading
                           || s.switching->phase == SwitchPhase::Starting);
}

void LimitsController::typeRequested(const QJsonObject &data)
{
    // Another app's request is that app's to answer.
    const QString reason = data.value("reason").toString();
    const bool reset = reason == QLatin1String("limit_reset");
    const bool windDown = reason == QLatin1String("wind_down");
    const bool checkOnly = reason == QLatin1String("check_empty");
    if (data.value("client_id").toString() != m_sources.clientId() || !(reset || windDown || checkOnly)) return;
    const QString typeId = data.value("type_id").toString(), id = data.value("session_id").toString();
    if (m_typedIds.contains(typeId)) return;
    m_typedIds.insert(typeId);
    const QDateTime submitted = timeOf(data, "submitted_at");
    const quint64 terminal = m_terminals->terminalOf(id);
    const TerminalUse first = m_terminals->terminalUse(id);
    // The engine that a wind-down was asked of: once the switch has taken its place, nothing more is typed for it.
    const auto asked = m_sources.session(id);
    const std::optional<AgentKind> workingAgent = asked ? std::optional<AgentKind>(asked->agent) : std::nullopt;

    // What holds before the line is pasted and must still hold before Return.
    const auto refusal = [this, id, submitted, terminal, reset, windDown, workingAgent](const TerminalUse &use) -> QString {
        const auto s = m_sources.session(id);
        if (!s) return reset ? QStringLiteral("no_mark") : QStringLiteral("failed");
        if (reset && !s->limitStop) return QStringLiteral("no_mark");
        if (terminal == 0 || m_terminals->terminalOf(id) != terminal) return QStringLiteral("no_terminal");
        if (windDown && (s->agent != workingAgent || switchEnds(*s))) return QStringLiteral("failed");
        // A dialog, also one known only by the reason the agent waits for: a paste or a Return would answer it.
        if (s->question || m_terminals->dialogOpen(id) || s->waitingReason == WaitingReason::Terminal || !submitted.isValid() || !use.started.isValid() || use.started >= submitted) return QStringLiteral("failed");
        return {};
    };
    QString refused = refusal(first);
    // Before the first step the switch that asked for a wind-down must still wait for the turn: an unknown phase does not.
    const auto notWaiting = [this, id] {
        const auto s = m_sources.session(id);
        return !s || !s->switching || s->switching->phase != SwitchPhase::Finishing;
    };
    if (refused.isEmpty() && windDown && notWaiting()) refused = QStringLiteral("failed");
    // Anything that stands in the prompt line would be sent along: only a line that a Return sent, before the agent took
    // its last message, is known to be empty.
    const bool dirty = first.inputAt.isValid() && (!first.lastWasReturn || (submitted.isValid() && first.inputAt > submitted));
    if (dirty && refused != QLatin1String("no_mark") && refused != QLatin1String("no_terminal") && submitted.isValid()) refused = QStringLiteral("owner_input");
    // An empty line is only looked at: it types nothing, so it needs no steps and no terminal reserved.
    if (checkOnly) {
        answer(typeId, refused);
        return;
    }
    const auto steps = stepsFromJson(data.value("steps").toArray());
    if (refused.isEmpty() && !steps) refused = QStringLiteral("failed");
    if (refused.isEmpty() && m_terminals->reserve(id) == 0) refused = QStringLiteral("failed");
    if (!refused.isEmpty()) {
        answer(typeId, refused);
        return;
    }
    // Since the request, the line has got nothing but what is typed here: not a key, and no other paste of the app,
    // such as the path of an attached file.
    const auto why = [this, id, refusal, notWaiting, windDown, seen = first.inputs](int pasted) -> QString {
        const TerminalUse use = m_terminals->terminalUse(id);
        const QString other = refusal(use);
        if (other == QLatin1String("no_mark") || other == QLatin1String("no_terminal")) return other;
        if (other.isEmpty() && windDown && pasted == 0 && notWaiting()) return QStringLiteral("failed");
        return use.inputs != seen + quint64(pasted) ? QStringLiteral("owner_input") : other;
    };
    const auto pasted = std::make_shared<int>(0); // as of the last step asked about
    m_terminals->typeSteps(id, terminal, *steps,
                           [this, typeId, why, pasted](const QString &problem) {
                               const QString reason = why(*pasted);
                               answer(typeId, problem.isEmpty() ? QString() : reason.isEmpty() ? QStringLiteral("failed") : reason);
                           },
                           [why, pasted](int typed) {
                               *pasted = typed;
                               return !why(typed).isEmpty();
                           });
}

} // namespace sy

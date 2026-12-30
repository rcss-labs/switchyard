#include "models/routines.h"

#include <QDateTime>
#include <QJsonArray>
#include <QLocale>
#include <QRegularExpression>

#include <algorithm>

#include "models/copies.h" // shownText
#include "models/servers.h"

namespace sy {

namespace {
const QStringList kWeek{"mon", "tue", "wed", "thu", "fri", "sat", "sun"};
const QString kStamp = QStringLiteral("yyyy-MM-dd'T'HH:mm");

/// Text with line breaks, each line shown as it is.
QString shownLines(const QString &text)
{
    QStringList lines = text.split('\n');
    for (QString &line : lines) line = shownText(line);
    return lines.join('\n');
}
QString shown(const QJsonValue &v) { return shownText(v.toString()); }
/// Characters that take no room or show nothing: in what the owner approves they are written out, by code point.
bool unseen(char32_t c)
{
    if (c == U'\n' || c == U'\t') return false;
    const QChar::Category kind = QChar::category(c);
    return kind == QChar::Other_Control || kind == QChar::Other_Format || kind == QChar::Separator_Line || kind == QChar::Separator_Paragraph
           || (c >= 0xE0000 && c <= 0xE007F) || (c >= 0xE0100 && c <= 0xE01EF) || (c >= 0xFFF9 && c <= 0xFFFB)
           // Blank "letters" and marks that draw nothing. U+FE0F stays: it only gives an emoji its form.
           || c == 0x3164 || c == 0x115F || c == 0x1160 || c == 0xFFA0 || c == 0x034F || (c >= 0xFE00 && c <= 0xFE0E);
}
QString revealed(const QString &text)
{
    QString out;
    for (const char32_t c : text.toUcs4()) {
        if (unseen(c)) out += QStringLiteral("\\u{%1}").arg(uint(c), 0, 16);
        else out += QString::fromUcs4(&c, 1);
    }
    return out;
}
/// Every string of a proposal, or of what it is compared with.
QJsonValue revealed(const QJsonValue &value)
{
    if (value.isString()) return revealed(value.toString());
    if (value.isArray()) {
        QJsonArray out;
        for (const auto &item : value.toArray()) out << revealed(item);
        return out;
    }
    if (!value.isObject()) return value;
    QJsonObject out = value.toObject();
    for (auto it = out.begin(); it != out.end(); ++it) it.value() = revealed(QJsonValue(it.value()));
    return out;
}
QStringList strings(const QJsonValue &v)
{
    QStringList out;
    for (const auto &item : v.toArray()) out << item.toString();
    return out;
}
QDateTime moment(const QJsonValue &v) { return QDateTime::fromString(v.toString(), Qt::ISODateWithMs).toLocalTime(); }
QString dayWord(const QString &day) { return shownText(day.left(1).toUpper() + day.mid(1)); }
QString english(const QDateTime &at, const QString &format) { return QLocale(QLocale::English).toString(at, format); }
QString when(const QDateTime &at)
{
    const QString time = english(at, QStringLiteral("HH:mm"));
    if (at.date() == QDate::currentDate()) return QStringLiteral("today at ") + time;
    return english(at, QStringLiteral("ddd d MMM")) + QStringLiteral(" at ") + time;
}
QString scheduleWords(const QJsonObject &schedule)
{
    const QString kind = schedule.value("kind").toString();
    if (kind == QLatin1String("once"))
        return QStringLiteral("Once, ") + shown(schedule.value("at")).replace('T', ' ');
    if (kind != QLatin1String("weekly")) return shownText(kind);
    const QStringList days = strings(schedule.value("days"));
    QStringList words, times;
    for (const QString &day : days) words << dayWord(day);
    for (const QString &time : strings(schedule.value("times"))) times << shownText(time);
    const bool daily = std::all_of(kWeek.begin(), kWeek.end(), [&days](const QString &d) { return days.contains(d); });
    return (daily ? QStringLiteral("Daily") : words.join(QStringLiteral(", "))) + QStringLiteral(" at ") + times.join(QStringLiteral(", "));
}
QString resultWords(const QString &state)
{
    static const QHash<QString, QString> words{{"starting", "Starting"}, {"running", "Running"}, {"waiting", "Waiting for you"},
        {"finished", "Finished"}, {"failed", "Failed"}, {"skipped", "Skipped"}, {"needs_you", "Needs you"}};
    return words.contains(state) ? words.value(state) : shownText(state);
}
QString protocolWord(const QString &protocol)
{
    if (protocol == QLatin1String("postgres")) return QStringLiteral("Postgres");
    if (protocol == QLatin1String("mongodb")) return QStringLiteral("MongoDB");
    return shownText(protocol.toUpper());
}
bool local(const QString &host) { return host.isEmpty() || host == QLatin1String("local"); }
/// "9:00" is "09:00"; empty when it is no time.
QString timeOf(const QString &typed)
{
    static const QRegularExpression pattern(QStringLiteral("^([01]?[0-9]|2[0-3]):([0-5][0-9])$"));
    const auto match = pattern.match(typed.trimmed());
    if (!match.hasMatch()) return {};
    return QStringLiteral("%1:%2").arg(match.captured(1).toInt(), 2, 10, QLatin1Char('0')).arg(match.captured(2));
}
QDateTime onceOf(const QVariantMap &form)
{
    const QDate date = QDate::fromString(form.value("date").toString().trimmed(), Qt::ISODate);
    const QString time = timeOf(form.value("time").toString());
    if (!date.isValid() || time.isEmpty()) return {};
    return QDateTime(date, QTime::fromString(time, QStringLiteral("HH:mm")));
}
}

RoutinesController::RoutinesController(RpcFunction rpc, Deps deps, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_deps(std::move(deps)), m_rows(this)
{
    if (m_deps.saved) connect(m_deps.saved, &ServersController::changed, this, &RoutinesController::rebuild);
}

void RoutinesController::setSupported(bool on)
{
    if (m_supported != on) {
        m_supported = on;
        if (!on) {
            m_list = {};
            m_runs.clear();
            m_loaded = false;
            m_taken = ++m_asked;
            rebuild();
        }
        emit supportedChanged();
    }
    if (on) reload();
}

void RoutinesController::reload()
{
    if (!m_supported) return;
    const int asked = ++m_asked;
    // An older Core has no such method: nothing to say then.
    m_rpc(QStringLiteral("routines.problem"), {}, [this](const RpcResult &r) {
        const QString problem = r.ok ? shown(r.result.toObject().value("problem")) : QString();
        if (problem == m_coreProblem) return;
        m_coreProblem = problem;
        emit changed();
    });
    m_rpc(QStringLiteral("routines.list"), {}, [this, asked](const RpcResult &r) {
        if (!m_supported || asked <= m_taken) return;
        m_taken = asked;
        if (r.ok) {
            m_list = r.result.toArray();
            m_loaded = true;
            m_error.clear();
        } else {
            m_error = shownText(r.errorMessage);
        }
        rebuild();
        for (const QString &id : std::as_const(m_open)) loadRuns(id);
    });
}

QString RoutinesController::connectionsError() const
{
    const QString why = m_deps.saved && m_deps.saved->supported() ? m_deps.saved->view().value("error").toString() : QString();
    return why.isEmpty() ? QString() : QStringLiteral("The saved connections could not be read: ") + why;
}

void RoutinesController::retry()
{
    if (m_deps.saved) m_deps.saved->reload();
    reload();
}

void RoutinesController::loadRuns(const QString &id)
{
    if (!m_supported || byId(id).isEmpty()) return;
    m_rpc(QStringLiteral("routines.runs"), {{"id", id}}, [this, id](const RpcResult &r) {
        if (r.ok) m_runs.insert(id, r.result.toArray());
        else m_problems.insert(id, shownText(r.errorMessage));
        rebuild();
    });
}

void RoutinesController::showRuns(const QString &id, bool on)
{
    if (on) m_open.insert(id);
    else m_open.remove(id);
    rebuild();
    if (on) loadRuns(id);
}

QJsonObject RoutinesController::byId(const QString &id) const
{
    for (const auto &value : m_list)
        if (value.toObject().value("id").toString() == id) return value.toObject();
    return {};
}
QJsonObject RoutinesController::savedById(const QString &id) const
{
    if (!m_deps.saved) return {};
    for (const auto &value : m_deps.saved->list())
        if (value.toObject().value("id").toString() == id) return value.toObject();
    return {};
}
bool RoutinesController::connectionsKnown() const { return m_deps.saved && m_deps.saved->loaded(); }

QString RoutinesController::connectionWords(const QString &id) const
{
    if (!connectionsKnown()) return QStringLiteral("a connection");
    const QJsonObject s = savedById(id);
    if (s.isEmpty()) return QStringLiteral("a deleted connection");
    return shown(s.value("name")) + QStringLiteral(" (") + protocolWord(s.value("protocol").toString()) + QLatin1Char(')');
}

int RoutinesController::proposals() const
{
    return int(std::count_if(m_list.begin(), m_list.end(), [](const QJsonValue &v) { return v.toObject().value("proposal").isObject(); }));
}

QString RoutinesController::place(const QJsonObject &input) const
{
    const QJsonObject workspace = input.value("workspace").toObject();
    const QString kind = workspace.value("kind").toString();
    QString words = shownText(kind);
    if (kind == QLatin1String("worktree")) {
        words = QStringLiteral("A new worktree of ") + shown(workspace.value("repo_path"));
        if (const QString base = shown(workspace.value("base_branch")); !base.isEmpty()) words += QStringLiteral(" from ") + base;
    } else if (kind == QLatin1String("folder")) {
        words = QStringLiteral("The folder ") + shown(workspace.value("path"));
    } else if (kind == QLatin1String("own")) {
        words = QStringLiteral("A folder of its own");
    }
    const QString host = input.value("host").toString();
    return words + QStringLiteral(" on ") + (local(host) ? QStringLiteral("this computer") : shownText(host));
}

/// What the owner approves; `before` is the approved value, only where the proposal differs from it.
QVariantList RoutinesController::approval(const QJsonObject &proposed, const QJsonObject &approved) const
{
    const auto values = [this](const QJsonObject &input) {
        QStringList connections;
        for (const QString &id : strings(input.value("connections"))) connections << connectionWords(id);
        const QString agent = input.value("agent").toString();
        const QJsonValue remote = input.value("remote_control");
        return QList<QPair<QString, QString>>{
            {"Name", shown(input.value("name"))},
            {"Prompt", shownLines(input.value("prompt").toString())},
            {"Schedule", scheduleWords(input.value("schedule").toObject())},
            {"Agent", agent.isEmpty() ? QStringLiteral("The default agent") : shownText(m_deps.kindName(agent))},
            {"Where", place(input)},
            {"Connections", connections.isEmpty() ? QStringLiteral("None") : connections.join(QStringLiteral(", "))},
            {"Remote Control", !remote.isBool() ? QStringLiteral("As in Settings") : remote.toBool() ? QStringLiteral("On") : QStringLiteral("Off")}};
    };
    const auto after = values(revealed(QJsonValue(proposed)).toObject());
    const auto before = approved.isEmpty() ? QList<QPair<QString, QString>>() : values(revealed(QJsonValue(approved)).toObject());
    QVariantList out;
    for (int i = 0; i < after.size(); ++i) {
        const bool differs = !before.isEmpty() && before[i].second != after[i].second;
        out << QVariantMap{{"label", after[i].first}, {"after", after[i].second}, {"changed", differs},
                           {"before", differs ? before[i].second : QString()}};
    }
    return out;
}

QVariantMap RoutinesController::runOf(const QJsonObject &run, const QString &heading) const
{
    const QString state = run.value("state").toString(), session = run.value("session_id").toString();
    QString line = (heading.isEmpty() ? QString() : heading + QStringLiteral(": ")) + resultWords(state)
                   + QStringLiteral(" \u00b7 ") + english(moment(run.value("at")), QStringLiteral("d MMM yyyy, HH:mm"));
    if (run.value("by_hand").toBool()) line += QStringLiteral(" \u00b7 Run now");
    QString words = run.value("reason").toString();
    if (words.isEmpty()) words = run.value("said").toString();
    const bool there = !session.isEmpty() && m_deps.hasSession(session);
    return {{"id", run.value("id").toString()}, {"line", line}, {"words", shownLines(words)},
            {"needsYou", state == QLatin1String("needs_you")},
            {"session", there ? session : QString()}, {"gone", !session.isEmpty() && !there}};
}

void RoutinesController::rebuild()
{
    QList<PlanRows::Row> rows;
    for (const auto &value : std::as_const(m_list)) {
        const QJsonObject r = value.toObject();
        const QString id = r.value("id").toString();
        const bool approved = r.value("approved").toBool(), enabled = r.value("enabled").toBool();
        const QDateTime next = moment(r.value("next_run"));
        // A proposal runs nothing, whatever else is said of it.
        const QString status = !approved ? QStringLiteral("Proposed. It does not run until you approve it.")
            : !enabled ? QStringLiteral("Off")
            : r.value("waits_for_app").toBool() ? QStringLiteral("Waits for Switchyard to open")
            : !next.isValid() ? QStringLiteral("Nothing to come") : QStringLiteral("Next run ") + when(next);
        QStringList reach;
        for (const QString &connection : strings(r.value("connections"))) reach << connectionWords(connection);

        QVariantMap proposal;
        if (const QJsonObject p = r.value("proposal").toObject(); !p.isEmpty()) {
            const QJsonObject input = p.value("routine").toObject();
            proposal = {{"at", p.value("at").toString()},
                        {"heading", QStringLiteral("%1 by the agent %2. Not in use.")
                                        .arg(approved ? QStringLiteral("A change proposed") : QStringLiteral("Proposed"), revealed(p.value("by").toString()))},
                        // What it would reach must be named before it can be approved.
                        {"known", input.value("connections").toArray().isEmpty() || connectionsKnown()},
                        {"why", input.value("connections").toArray().isEmpty() || connectionsKnown() ? QString() : connectionsError()},
                        {"rows", approval(input, approved ? r : QJsonObject())}};
        }
        QVariantList runs;
        for (const auto &run : m_runs.value(id)) runs << runOf(run.toObject(), {});
        rows << PlanRows::Row{id, {{"id", id},
            {"name", shown(r.value("name"))},
            {"approved", approved},
            {"on", approved && enabled},
            {"status", status},
            {"line", scheduleWords(r.value("schedule").toObject()) + QStringLiteral(" \u00b7 ") + place(r)},
            {"reach", QStringLiteral("Can reach: ") + (reach.isEmpty() ? QStringLiteral("no saved connections") : reach.join(QStringLiteral(", ")))},
            {"lastRun", r.value("last_run").isObject() ? runOf(r.value("last_run").toObject(), QStringLiteral("Last run")) : QVariantMap()},
            {"proposal", proposal},
            {"open", m_open.contains(id)},
            {"runs", runs},
            {"busy", m_busy.contains(id)},
            {"problem", m_problems.value(id)}}};
    }
    m_rows.set(rows);
    if (!m_wanted.isEmpty()) {
        QString found;
        for (const auto &value : std::as_const(m_list)) {
            const QJsonObject r = value.toObject();
            const QJsonObject p = r.value("proposal").toObject();
            if (!p.isEmpty() && (p.value("routine").toObject().value("name").toString() == m_wanted || r.value("name").toString() == m_wanted)) {
                found = r.value("id").toString();
                break;
            }
        }
        if (!found.isEmpty()) {
            m_wanted.clear();
            m_focused = found;
            emit focusedChanged();
        }
    }
    emit changed();
}

void RoutinesController::focus(const QString &name)
{
    m_wanted = name;
    m_focused.clear();
    emit focusedChanged();
    reload(); // the notice may be ahead of the list
    rebuild();
}

void RoutinesController::unfocus()
{
    if (m_focused.isEmpty()) return;
    m_focused.clear();
    emit focusedChanged();
}

/// One change of a row at a time; the list is read again whatever Core said.
void RoutinesController::change(const QString &id, const char *method, const QJsonObject &params)
{
    if (!m_supported || m_busy.contains(id)) return;
    m_busy.insert(id);
    m_problems.remove(id);
    rebuild();
    m_rpc(QStringLiteral("routines.") + QLatin1String(method), params, [this, id](const RpcResult &r) {
        m_busy.remove(id);
        if (!r.ok) m_problems.insert(id, shownText(r.errorMessage));
        rebuild();
        reload();
    });
}

void RoutinesController::enable(const QString &id, bool on) { change(id, "enable", {{"id", id}, {"on", on}}); }
void RoutinesController::runNow(const QString &id) { change(id, "run_now", {{"id", id}}); }
void RoutinesController::remove(const QString &id) { change(id, "delete", {{"id", id}}); }
void RoutinesController::approve(const QString &id, const QString &at) { change(id, "approve", {{"id", id}, {"at", at}}); }
void RoutinesController::reject(const QString &id, const QString &at) { change(id, "reject", {{"id", id}, {"at", at}}); }

QString RoutinesController::deleteQuestion(const QString &id) const
{
    const QJsonObject r = byId(id);
    QString words = QStringLiteral("Delete %1? ").arg(shown(r.value("name")));
    if (r.value("workspace").toObject().value("kind").toString() == QLatin1String("own")) {
        const QString host = r.value("host").toString();
        words += QStringLiteral("Its folder %1/routines/%2 stays%3. ")
                     .arg(shownText(m_deps.scratchRoot()), shownText(id), local(host) ? QString() : QStringLiteral(" on ") + shownText(host));
    }
    return words + QStringLiteral("Agents it started stay.");
}

QStringList RoutinesController::usedBy(const QString &connection) const
{
    QStringList names;
    for (const auto &value : m_list) {
        const QJsonObject r = value.toObject();
        if (r.value("approved").toBool() && strings(r.value("connections")).contains(connection)) names << shown(r.value("name"));
    }
    return names;
}

QVariantMap RoutinesController::draft(const QString &id) const
{
    const QJsonObject r = byId(id);
    const QDateTime soon = QDateTime::currentDateTime().addSecs(3600);
    QString agent = r.isEmpty() ? m_deps.defaultAgent() : r.value("agent").toString();
    // A routine without one stays without: Core takes the default at each run.
    if ((r.isEmpty() && agent.isEmpty()) || agent == QLatin1String("opencode")) agent = QStringLiteral("claude");
    const QJsonObject schedule = r.value("schedule").toObject(), workspace = r.value("workspace").toObject();
    const bool repeats = schedule.value("kind").toString() != QLatin1String("once");
    const QDateTime once = QDateTime::fromString(schedule.value("at").toString(), kStamp);
    const QString host = r.value("host").toString();
    QVariantMap form{
        {"id", r.value("id").toString()},
        {"name", r.value("name").toString()},
        {"prompt", r.value("prompt").toString()},
        {"repeats", repeats},
        {"weekdays", !r.isEmpty() && repeats ? strings(schedule.value("days")) : QStringList{"mon", "tue", "wed", "thu", "fri"}},
        {"times", !r.isEmpty() && repeats ? strings(schedule.value("times")) : QStringList{"09:00"}},
        {"date", (once.isValid() ? once : soon).date().toString(Qt::ISODate)},
        {"time", (once.isValid() ? once : soon).time().toString(QStringLiteral("HH:mm"))},
        {"agent", agent},
        {"host", local(host) ? QStringLiteral("local") : host},
        {"place", r.isEmpty() ? QStringLiteral("own") : workspace.value("kind").toString()},
        {"repoPath", workspace.value("repo_path").toString()},
        {"baseBranch", workspace.value("base_branch").toString()},
        {"folder", workspace.value("path").toString()},
        {"connections", strings(r.value("connections"))}};
    if (r.value("remote_control").isBool()) form.insert("remoteControl", r.value("remote_control").toBool());
    return form;
}

QString RoutinesController::problem(const QVariantMap &form) const
{
    const auto text = [&form](const char *key) { return form.value(QLatin1String(key)).toString().trimmed(); };
    if (text("name").isEmpty()) return QStringLiteral("Give it a name.");
    if (text("prompt").isEmpty()) return QStringLiteral("Say what the agent should do.");
    if (form.value("repeats").toBool()) {
        if (form.value("weekdays").toStringList().isEmpty()) return QStringLiteral("Choose at least one day.");
        const QStringList times = form.value("times").toStringList();
        if (times.isEmpty()) return QStringLiteral("Add at least one time.");
        for (const QString &time : times)
            if (timeOf(time).isEmpty()) return QStringLiteral("A time is written like 09:00.");
    } else {
        const QDateTime once = onceOf(form);
        if (!once.isValid()) return QStringLiteral("A date is written like 2027-01-04, a time like 09:00.");
        if (once <= QDateTime::currentDateTime()) return QStringLiteral("That time has passed.");
    }
    if (text("place") == QLatin1String("worktree") && text("repoPath").isEmpty()) return QStringLiteral("Choose a repository.");
    if (text("place") == QLatin1String("folder") && text("folder").isEmpty()) return QStringLiteral("Choose a folder.");
    if (!form.value("connections").toStringList().isEmpty() && !local(text("host")))
        return QStringLiteral("With connections a routine runs on this computer.");
    return {};
}

QVariantMap RoutinesController::input(const QVariantMap &form) const
{
    const auto text = [&form](const char *key) { return form.value(QLatin1String(key)).toString().trimmed(); };
    QVariantMap schedule;
    if (form.value("repeats").toBool()) {
        const QStringList chosen = form.value("weekdays").toStringList();
        QStringList days, times;
        for (const QString &day : kWeek)
            if (chosen.contains(day)) days << day;
        for (const QString &time : form.value("times").toStringList()) times << timeOf(time);
        times.sort();
        times.removeDuplicates();
        schedule = {{"kind", "weekly"}, {"days", days}, {"times", times}};
    } else {
        schedule = {{"kind", "once"}, {"at", onceOf(form).toString(kStamp)}};
    }
    const QString place = text("place");
    QVariantMap workspace{{"kind", place}};
    if (place == QLatin1String("worktree")) {
        workspace.insert("repo_path", text("repoPath"));
        if (!text("baseBranch").isEmpty()) workspace.insert("base_branch", text("baseBranch"));
    } else if (place == QLatin1String("folder")) {
        workspace.insert("path", text("folder"));
    }
    QVariantMap out{{"name", text("name")}, {"prompt", form.value("prompt").toString()}, {"schedule", schedule},
                    {"workspace", workspace}, {"connections", form.value("connections").toStringList()}};
    if (!text("id").isEmpty()) out.insert("id", text("id"));
    if (!text("agent").isEmpty()) out.insert("agent", text("agent"));
    if (!local(text("host"))) out.insert("host", text("host"));
    if (form.value("remoteControl").typeId() == QMetaType::Bool) out.insert("remote_control", form.value("remoteControl").toBool());
    return out;
}

QStringList RoutinesController::neededBy(const QStringList &chosen, const QString &id) const
{
    QStringList names;
    if (!m_deps.saved) return names;
    for (const auto &value : m_deps.saved->list()) {
        const QJsonObject s = value.toObject();
        if (s.value("through").toString() == id && chosen.contains(s.value("id").toString())) names << shown(s.value("name"));
    }
    return names;
}

QStringList RoutinesController::toggled(const QStringList &chosen, const QString &id) const
{
    QStringList out = chosen;
    if (out.contains(id)) {
        if (neededBy(chosen, id).isEmpty()) out.removeAll(id);
        return out;
    }
    out << id;
    const QString through = savedById(id).value("through").toString();
    if (!through.isEmpty() && !out.contains(through)) out << through;
    return out;
}

QVariantList RoutinesController::choices(const QStringList &chosen, bool remote) const
{
    QVariantList out;
    QStringList listed;
    if (m_deps.saved) {
        for (const auto &value : m_deps.saved->list()) {
            const QJsonObject s = value.toObject();
            const QString id = s.value("id").toString();
            listed << id;
            const QStringList by = neededBy(chosen, id);
            const QJsonObject server = savedById(s.value("through").toString());
            QString note;
            if (!by.isEmpty())
                note = QStringLiteral("%1 %2 through it, so it is chosen too.").arg(by.join(QStringLiteral(", ")), by.size() == 1 ? "goes" : "go");
            else if (!server.isEmpty())
                note = QStringLiteral("It goes through %1, which is chosen with it.").arg(shown(server.value("name")));
            const bool checked = chosen.contains(id);
            out << QVariantMap{{"id", id}, {"label", connectionWords(id)}, {"checked", checked},
                               {"blocked", !by.isEmpty() || (remote && !checked)}, {"note", note}};
        }
    }
    if (connectionsKnown())
        for (const QString &id : chosen)
            if (!listed.contains(id))
                out << QVariantMap{{"id", id}, {"label", "A deleted connection"}, {"checked", true}, {"blocked", false}, {"note", QString()}};
    return out;
}

void RoutinesController::save(int number, const QVariantMap &form)
{
    if (!m_supported || !problem(form).isEmpty()) return;
    m_rpc(QStringLiteral("routines.save"), {{"routine", QJsonObject::fromVariantMap(input(form))}}, [this, number](const RpcResult &r) {
        if (!r.ok) {
            emit refused(number, shownText(r.errorMessage));
            return;
        }
        emit saved(number);
        reload();
    });
}

} // namespace sy

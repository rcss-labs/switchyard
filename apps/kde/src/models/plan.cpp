#include "models/plan.h"

#include <QDateTime>
#include <QJsonArray>
#include <QLocale>
#include <algorithm>

#include "models/question.h" // stepsFromJson
#include "models/questionscontroller.h"

namespace sy {

QVariant PlanRows::data(const QModelIndex &index, int role) const
{
    if (!index.isValid() || index.row() >= m_rows.size()) return {};
    if (role == KeyRole) return m_rows[index.row()].key;
    if (role == RowRole) return m_rows[index.row()].data;
    return {};
}

void PlanRows::set(const QList<Row> &rows)
{
    const int before = rowCount();
    QSet<QString> wanted;
    wanted.reserve(rows.size());
    for (const Row &r : rows) wanted.insert(r.key);
    for (int i = int(m_rows.size()) - 1; i >= 0; --i) {
        if (wanted.contains(m_rows[i].key)) continue;
        int first = i;
        while (first > 0 && !wanted.contains(m_rows[first - 1].key)) --first;
        beginRemoveRows({}, first, i);
        m_rows.remove(first, i - first + 1);
        endRemoveRows();
        i = first;
    }
    QSet<QString> present;
    present.reserve(m_rows.size());
    for (const Row &r : std::as_const(m_rows)) present.insert(r.key);
    for (int i = 0; i < rows.size(); ++i) {
        const Row &row = rows[i];
        if (i < m_rows.size() && m_rows[i].key == row.key) {
            if (m_rows[i].data == row.data) continue;
            m_rows[i].data = row.data;
            emit dataChanged(index(i), index(i), {RowRole});
            continue;
        }
        if (present.contains(row.key)) {
            int from = i + 1;
            while (from < m_rows.size() && m_rows[from].key != row.key) ++from;
            if (from < m_rows.size()) {
                beginMoveRows({}, from, from, {}, i);
                m_rows.move(from, i);
                endMoveRows();
                if (m_rows[i].data != row.data) {
                    m_rows[i].data = row.data;
                    emit dataChanged(index(i), index(i), {RowRole});
                }
                continue;
            }
        }
        beginInsertRows({}, i, i);
        m_rows.insert(i, row);
        endInsertRows();
    }
    // What is left over when an id came twice.
    if (m_rows.size() > rows.size()) {
        beginRemoveRows({}, int(rows.size()), int(m_rows.size()) - 1);
        m_rows.resize(rows.size());
        endRemoveRows();
    }
    if (before != rowCount()) emit countChanged();
}

void PlanRows::update(int row, const QVariantMap &data)
{
    if (row < 0 || row >= m_rows.size() || m_rows[row].data == data) return;
    m_rows[row].data = data;
    emit dataChanged(index(row), index(row), {RowRole});
}

int PlanRows::rowOf(const QString &key) const
{
    for (int i = 0; i < m_rows.size(); ++i)
        if (m_rows[i].key == key) return i;
    return -1;
}

namespace {
/// An agent's text on one line; it is shown as plain text and cut where it does not fit.
/// Marks that turn the direction of a text are spelled out: they can make a line read as something else.
QString shown(const QString &text)
{
    QString out;
    for (const QChar c : text.simplified()) {
        const char16_t u = c.unicode();
        if (u == 0x061C || u == 0x200E || u == 0x200F || (u >= 0x202A && u <= 0x202E) || (u >= 0x2066 && u <= 0x2069))
            out += QStringLiteral("\\u{%1}").arg(uint(u), 4, 16, QLatin1Char('0'));
        else
            out += c;
    }
    return out;
}
QString line(const QJsonValue &v) { return shown(v.toString()); }
QDateTime timeOf(const QJsonValue &v) { return QDateTime::fromString(v.toString(), Qt::ISODateWithMs); }

QString clockText(const QDateTime &at, const QDateTime &now)
{
    const QDateTime local = at.toLocalTime();
    const qint64 days = local.date().daysTo(now.toLocalTime().date());
    if (days == 0) return local.toString(QStringLiteral("HH:mm"));
    if (days == 1) return "yesterday " + local.toString(QStringLiteral("HH:mm"));
    return QLocale(QLocale::English).toString(local, QStringLiteral("d MMM HH:mm"));
}

QString plural(int n, const QString &one) { return QStringLiteral("%1 %2%3").arg(n).arg(one, n == 1 ? QString() : QStringLiteral("s")); }

/// How long something has lasted.
QString lasted(const QDateTime &since, const QDateTime &now)
{
    const qint64 minutes = std::max<qint64>(0, since.secsTo(now) / 60);
    if (minutes < 1) return QStringLiteral("just now");
    if (minutes < 60) return QStringLiteral("%1 min").arg(minutes);
    if (minutes < 24 * 60) return QStringLiteral("%1 h %2 min").arg(minutes / 60).arg(minutes % 60);
    return plural(int(minutes / (24 * 60)), QStringLiteral("day"));
}

QString stateWord(const QString &state) { return state == "todo" ? QStringLiteral("to come") : state; }

QString sourceWord(const QString &source)
{
    static const QHash<QString, QString> words{{"stated", "stated"}, {"list", "list"}, {"worker", "subagent"}, {"session", "agent"},
                                               {"pull", "pull request"}, {"check", "checks"}, {"tag", "tag"}, {"release", "release"}, {"owner", "yours"}};
    return words.value(source, source);
}

bool allDone(const QJsonObject &goal) { return goal.value("total").toInt() > 0 && goal.value("done").toInt() >= goal.value("total").toInt(); }
bool ended(const std::optional<Session> &s) { return !s || s->state == SessionState::Done || s->state == SessionState::Failed; }
}

PlanController::PlanController(RpcFunction rpc, SessionLookup session, QuestionsController *terminals, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_session(std::move(session)), m_terminals(terminals), m_rows(this), m_agentRows(this), m_agentPage(this)
{
    m_now = [] { return QDateTime::currentDateTimeUtc(); };
    // While the screen is visible: this also keeps Core reading the subagents of all agents.
    m_poll.setInterval(10000);
    connect(&m_poll, &QTimer::timeout, this, [this] {
        tick();
        read();
    });
    m_unmark.setSingleShot(true);
    m_unmark.setInterval(1500);
    connect(&m_unmark, &QTimer::timeout, this, [this] {
        m_marked.clear();
        emit markedChanged();
    });
    m_gap.setSingleShot(true);
    m_gap.setInterval(60000);
    connect(&m_gap, &QTimer::timeout, this, [this] {
        if (m_glanceDue) glance();
    });
    // A failed reading for Settings is made again sooner: the owner is looking at what it should replace.
    m_again.setSingleShot(true);
    m_again.setInterval(2000);
    connect(&m_again, &QTimer::timeout, this, [this] {
        if (m_glanceDue) glance();
    });
    m_later.setSingleShot(true);
    m_later.setInterval(100);
    connect(&m_later, &QTimer::timeout, this, &PlanController::agentsTick);
}

void PlanController::tick()
{
    rebuild();
    tellAbove();
}

void PlanController::tellAbove()
{
    // What is above and beside the list is made anew by a change, so only a real one says so.
    const QVariantList now{sinceLine(), waits(), changes(), m_current, m_head, m_choices};
    if (now == m_above) return;
    m_above = now;
    emit changed();
}

/// What of an agent the screen shows: its name, its state and whether it asks.
QString PlanController::signature(const QString &session) const
{
    const auto s = m_session(session);
    return s ? QStringLiteral("%1 %2 %3").arg(int(s->state)).arg(s->question ? s->question->id : QString(), s->name) : QString();
}

// Agents report often: only the lines of one whose name, state or question changed are made again.
void PlanController::agentsTick()
{
    QSet<QString> changed;
    for (auto it = m_asShown.begin(); it != m_asShown.end(); ++it) {
        const QString now = signature(it.key());
        if (now == it.value()) continue;
        it.value() = now;
        changed << it.key();
    }
    if (changed.isEmpty()) return;
    rebuildAgents(m_now());
    for (int i = 0; i < m_rows.rowCount(); ++i) {
        QVariantMap row = m_rows.at(i);
        const QString kind = row.value("kind").toString();
        if (kind == "step" && changed.contains(row.value("agent").toString())) {
            const QString goal = row.value("goal").toString(), id = row.value("step").toString();
            for (const auto &step : goalById(goal).value("steps").toArray()) {
                if (step.toObject().value("id").toString() != id) continue;
                const QVariant last = row.value("last");
                row = stepRow(goal, step.toObject(), m_now());
                if (last.isValid()) row.insert("last", last);
                m_rows.update(i, row);
                break;
            }
        } else if (kind == "goal") {
            const QJsonObject goal = goalById(row.value("id").toString());
            const QJsonArray ids = goal.value("session_ids").toArray();
            if (std::none_of(ids.begin(), ids.end(), [&](const QJsonValue &v) { return changed.contains(v.toString()); })) continue;
            row.insert("sessions", sessionsOf(goal));
            m_rows.update(i, row);
        }
    }
    tellAbove();
}

QVariantList PlanController::sessionsOf(const QJsonObject &goal) const
{
    QVariantList out;
    for (const auto &value : goal.value("session_ids").toArray())
        if (const auto s = m_session(value.toString())) out << QVariantMap{{"id", s->id}, {"name", shown(s->name)}, {"askable", !ended(s)}};
    return out;
}

void PlanController::setSupported(bool on)
{
    m_supported = on;
    m_readThisVisit = m_sawAll = false; // another connection: what was on screen says nothing about what comes now
    if (!on) {
        m_taken = ++m_asked;
        m_plan = {};
        m_loaded = false;
        rebuild();
    }
    if (on && m_shown) {
        m_poll.start();
        read();
    } else {
        m_poll.stop();
        m_gap.stop(); // a new connection reads at once
        if (on) glance();
    }
    emit changed();
}

void PlanController::setWindowShown(bool shown)
{
    m_window = shown;
    if (shown && m_glanceDue && !m_shown) glance();
}

void PlanController::setSettingsShown(bool shown)
{
    if (shown == m_settings) return;
    m_settings = shown;
    if (shown) glance();
}

// For the mark and the Settings while the screen is closed: Core answers from what it holds and reads nothing.
void PlanController::glance()
{
    if (!m_supported || m_shown) return;
    m_glanceDue = !m_window || (!m_settings && m_gap.isActive());
    if (m_glanceDue) return;
    m_gap.start();
    const int asked = ++m_asked;
    m_rpc(QStringLiteral("plan.get"), {{"look", false}}, [this, asked](const RpcResult &r) { take(asked, r, false); });
}

void PlanController::setShown(bool shown)
{
    if (shown == m_shown) return;
    m_shown = shown;
    if (shown) {
        m_readThisVisit = m_sawAll = false;
        m_current.clear(); // it opens on the one picked last
        rebuild(); // what was read before, with the times of now
        emit changed(); // and with the agents as they are now: the mark may have read before they were there
        if (m_supported) {
            m_poll.start();
            read();
        }
        return;
    }
    m_poll.stop();
    m_problem.clear();
    m_askStates.clear();
    ++m_askRevision;
    // Only what the owner could see is seen: the page of one agent shows a part.
    if (m_sawAll) seen();
    m_readThisVisit = m_sawAll = false;
    emit changed();
}

void PlanController::planChanged()
{
    if (m_shown) read();
    else glance();
}


void PlanController::read()
{
    if (!m_supported) return;
    const int asked = ++m_asked;
    m_rpc(QStringLiteral("plan.get"), {}, [this, asked](const RpcResult &r) { take(asked, r); });
}

void PlanController::seen()
{
    // Not sent again later when it fails, and not while the last reading failed: it would mark as seen what was never shown.
    if (!m_supported || !m_unread.isEmpty()) return;
    const int asked = ++m_asked;
    m_rpc(QStringLiteral("plan.seen"), {}, [this, asked](const RpcResult &r) { take(asked, r); });
}

void PlanController::markSeen() { seen(); }

void PlanController::take(int asked, const RpcResult &result, bool looked)
{
    if (asked <= m_taken) return; // older than what is here
    const QJsonObject plan = result.result.toObject();
    const QString unread = !result.ok ? result.errorMessage
        : !plan.value("groups").isArray() ? QStringLiteral("The plan could not be read.") : QString();
    if (!unread.isEmpty()) {
        if (!looked) { // a quiet reading is not forgotten: nothing else would make it again
            m_glanceDue = true;
            if (m_settings) m_again.start();
            else if (!m_gap.isActive()) m_gap.start();
        }
        if (m_unread == unread) return;
        m_unread = unread; // what was read before stays
        emit changed();
        return;
    }
    m_taken = asked;
    if (m_shown && looked) m_readThisVisit = true;
    const bool news = !m_loaded || !m_unread.isEmpty() || plan != m_plan;
    m_unread.clear();
    m_loaded = true;
    if (!news) {
        noteSeen();
        return;
    }
    const QJsonArray before = m_plan.value("changes").toArray(), after = plan.value("changes").toArray();
    const bool unheard = std::any_of(after.begin(), after.end(), [&before](const QJsonValue &v) { return !before.contains(v); });
    m_plan = plan;
    rebuild(); // notes it, once the choice is settled
    // What is new and was not on screen stays unseen.
    if (unheard && m_current != "all") m_sawAll = false;
    emit changed();
}

void PlanController::agentsChanged()
{
    // Agents report often; only what is on screen needs it.
    if (m_shown && m_loaded && !m_later.isActive()) m_later.start();
}

void PlanController::edit(const QVariantMap &op)
{
    if (!m_supported) return;
    m_problem.clear();
    emit changed();
    const int asked = ++m_asked;
    m_rpc(QStringLiteral("plan.edit"), QJsonObject::fromVariantMap(op), [this, asked](const RpcResult &r) {
        if (r.ok) return take(asked, r);
        m_problem = r.errorMessage;
        emit changed();
    });
}

QJsonObject PlanController::goalById(const QString &id) const
{
    for (const auto &group : m_plan.value("groups").toArray())
        for (const auto &goal : group.toObject().value("goals").toArray())
            if (goal.toObject().value("id").toString() == id) return goal.toObject();
    return {};
}

void PlanController::drop(const QString &goal, const QString &targetKey)
{
    const QJsonObject source = goalById(goal);
    if (source.isEmpty()) return;
    QString groupOfSource, targetGroup;
    const QString target = targetKey.mid(2);
    for (const auto &group : m_plan.value("groups").toArray()) {
        const QString id = group.toObject().value("id").toString();
        for (const auto &g : group.toObject().value("goals").toArray()) {
            if (g.toObject().value("id").toString() == goal) groupOfSource = id;
            if (targetKey.startsWith("o:") && g.toObject().value("id").toString() == target) targetGroup = id;
        }
        if (targetKey.startsWith("g:") && id == target) targetGroup = id;
    }
    if (targetGroup.isEmpty()) return;
    const QJsonArray sessions = source.value("session_ids").toArray();
    if (targetKey.startsWith("o:")) {
        if (target == goal) return;
        if (!sessions.isEmpty()) {
            for (const auto &session : sessions) edit({{"op", "assign"}, {"session_id", session.toString()}, {"goal", target}});
        } else {
            edit({{"op", "move"}, {"id", goal}, {"group", targetGroup}, {"before", target}});
        }
    } else if (targetGroup != groupOfSource) {
        edit({{"op", "move"}, {"id", goal}, {"group", targetGroup}});
    }
}

QVariantMap PlanController::stepRow(const QString &goal, const QJsonObject &step, const QDateTime &now) const
{
    const QString state = step.value("state").toString(), id = step.value("id").toString(), session = step.value("session_id").toString();
    const QDateTime since = timeOf(step.value("since"));
    const QString at = since.isValid() ? clockText(since, now) : QString();
    const auto s = session.isEmpty() ? std::nullopt : m_session(session);
    const bool stale = step.value("stale").toBool();
    QString head, who, tail, text, answer;
    const QString what = line(step.value("waiting_for"));
    if (stale) {
        const QString why = ended(s) ? QStringLiteral("the agent ended")
            : s->state == SessionState::WaitingOnMe ? QStringLiteral("the agent waits for you") : QStringLiteral("the agent does not work");
        head = "said " + state + (state == "waiting" && !what.isEmpty() ? " for " + what : QString()) + (at.isEmpty() ? QString() : " at " + at) + "; " + why;
    } else if (state == "done") {
        head = at.isEmpty() ? QStringLiteral("done") : "done " + at;
    } else if (state == "running") {
        head = QStringLiteral("running");
        who = line(step.value("by"));
        // What Core observes itself is not run by an agent.
        const QString source = step.value("source").toString();
        if (who.isEmpty() && s && source != "check" && source != "pull" && source != "tag") who = "agent " + shown(s->name);
        if (since.isValid()) tail = lasted(since, now);
    } else if (state == "waiting") {
        head = what.isEmpty() ? QStringLiteral("waiting") : QStringLiteral("waits for");
        who = what;
        if (!at.isEmpty()) tail = "since " + at;
        if (what == "you" && s && s->question) answer = session;
    } else {
        head = stateWord(state);
    }
    text = head;
    if (!who.isEmpty()) text += (state == "waiting" ? QStringLiteral(" ") : QStringLiteral(" \u00b7 ")) + who;
    if (!tail.isEmpty()) text += QStringLiteral(" \u00b7 ") + tail;
    QString said;
    if (const QJsonObject word = step.value("said").toObject(); !word.isEmpty())
        {
        const QDateTime when = timeOf(word.value("at"));
        said = "the agent said " + stateWord(word.value("state").toString()) + (when.isValid() ? " at " + clockText(when, now) : QString());
    }
    return {{"kind", "step"},
            {"agent", session},
            {"goal", goal},
            {"step", id},
            {"title", line(step.value("title"))},
            {"state", stale ? QStringLiteral("stale") : state},
            {"text", text},
            {"head", head},
            {"who", who},
            {"tail", tail},
            {"note", line(step.value("note"))},
            {"said", said},
            {"source", sourceWord(step.value("source").toString())},
            {"answer", answer},
            {"openable", !step.value("link").toObject().value("url").toString().isEmpty() || s.has_value()}};
}

QVariantMap PlanController::goalRow(const QJsonObject &goal, const QDateTime &now) const
{
    const QDateTime stated = timeOf(goal.value("stated_at"));
    return {{"kind", "goal"},
            {"id", goal.value("id").toString()},
            {"title", line(goal.value("title"))},
            {"count", QStringLiteral("%1 of %2").arg(goal.value("done").toInt()).arg(goal.value("total").toInt())},
            {"note", stated.isValid() ? "stated " + clockText(stated, now) : QString()},
            {"sessions", sessionsOf(goal)},
            {"owner", goal.value("source").toString() == "owner"},
            {"hidden", goal.value("hidden").toBool()}};
}

void PlanController::rebuild()
{
    const QDateTime now = m_now();
    QList<PlanRows::Row> out, finishedGroups;
    for (const auto &groupValue : m_plan.value("groups").toArray()) {
        const QJsonObject group = groupValue.toObject();
        const QString groupId = group.value("id").toString();
        const QJsonArray goals = group.value("goals").toArray();
        QList<QJsonObject> unfinished, finished;
        int inWork = 0, shownGoals = 0, started = 0, done = 0;
        for (const auto &goalValue : goals) {
            const QJsonObject goal = goalValue.toObject();
            if (goal.value("hidden").toBool() && !m_hidden) continue;
            ++shownGoals;
            bool active = false, begun = false;
            for (const auto &step : goal.value("steps").toArray()) {
                const QString state = step.toObject().value("state").toString();
                active = active || state == "running" || state == "waiting" || state == "failed";
                begun = begun || state != "todo";
            }
            inWork += active && !allDone(goal);
            started += begun;
            done += allDone(goal);
            if (!allDone(goal)) unfinished << goal;
            else if (!goal.value("folded").toBool() || m_finished) finished << goal;
        }
        const bool over = shownGoals > 0 && done == shownGoals;
        const bool mine = group.value("source").toString() == "owner";
        if (unfinished.isEmpty() && finished.isEmpty() && !mine && !over) continue; // a finished one stays as a line
        QString note;
        if (over) note = QStringLiteral("done");
        else if (shownGoals == 0) note = QString();
        else if (started == 0) note = QStringLiteral("not started");
        else note = QStringLiteral("%1 of %2 %3 in work").arg(inWork).arg(shownGoals).arg(shownGoals == 1 ? "goal is" : "goals are");
        QList<PlanRows::Row> &into = over ? finishedGroups : out;
        into << PlanRows::Row{"g:" + groupId,
                              {{"kind", "group"}, {"id", groupId}, {"title", line(group.value("title"))}, {"note", note}, {"owner", mine}}};
        for (const QJsonObject &goal : unfinished + finished) {
            const QString id = goal.value("id").toString();
            const bool open = m_open.value(id, !allDone(goal) && !goal.value("folded").toBool());
            const QVariantList sessions = sessionsOf(goal);
            const QDateTime stated = timeOf(goal.value("stated_at"));
            const QJsonArray steps = goal.value("steps").toArray();
            QStringList alerts;
            if (!open) {
                int failed = 0, forYou = 0;
                for (const auto &value : steps) {
                    const QJsonObject step = value.toObject();
                    failed += step.value("state").toString() == "failed";
                    forYou += !step.value("stale").toBool() && step.value("state").toString() == "waiting" && step.value("waiting_for").toString() == "you";
                }
                if (failed) alerts << QStringLiteral("%1 failed").arg(failed);
                if (forYou) alerts << QStringLiteral("%1 %2 for you").arg(forYou).arg(forYou == 1 ? "waits" : "wait");
            }
            into << PlanRows::Row{"o:" + id,
                                  {{"kind", "goal"},
                                   {"id", id},
                                   {"title", line(goal.value("title"))},
                                   {"count", QStringLiteral("%1 of %2").arg(goal.value("done").toInt()).arg(goal.value("total").toInt())},
                                   {"note", stated.isValid() ? "stated " + clockText(stated, now) : QString()},
                                   {"alerts", alerts.join(QStringLiteral(" \u00b7 "))},
                                   {"open", open},
                                   {"last", !open || steps.isEmpty()},
                                   {"sessions", sessions},
                                   {"owner", goal.value("source").toString() == "owner"},
                                   {"hidden", goal.value("hidden").toBool()}}};
            if (!open) continue;
            // In a goal that is in work, what is done is one line until it is asked for.
            const auto isDone = [](const QJsonValue &v) { return v.toObject().value("state").toString() == "done"; };
            const int done = allDone(goal) ? 0 : int(std::count_if(steps.begin(), steps.end(), isDone));
            const bool unfolded = m_unfolded.contains(id);
            bool told = false;
            for (int i = 0; i < steps.size(); ++i) {
                if (done > 1 && isDone(steps.at(i))) {
                    if (!told) {
                        told = true;
                        const bool alone = !unfolded && done == steps.size();
                        into << PlanRows::Row{"d:" + id, {{"kind", "done"}, {"goal", id}, {"title", QStringLiteral("%1 done").arg(done)}, {"open", unfolded}, {"last", alone}}};
                    }
                    if (!unfolded) continue;
                }
                QVariantMap row = stepRow(id, steps.at(i).toObject(), now);
                into << PlanRows::Row{"s:" + id + '/' + row.value("step").toString(), row};
            }
            // The last line of a goal closes its card.
            into.last().data.insert("last", true);
        }
    }
    m_rows.set(out + finishedGroups);
    // Of every agent the plan names, what was shown of it.
    m_asShown.clear();
    const auto note = [this](const QString &id) {
        if (!id.isEmpty() && !m_asShown.contains(id)) m_asShown.insert(id, signature(id));
    };
    for (const auto &group : m_plan.value("groups").toArray())
        for (const auto &goal : group.toObject().value("goals").toArray()) {
            for (const auto &id : goal.toObject().value("session_ids").toArray()) note(id.toString());
            for (const auto &step : goal.toObject().value("steps").toArray()) note(step.toObject().value("session_id").toString());
        }
    for (const auto &wait : m_plan.value("waits").toArray()) note(wait.toObject().value("session_id").toString());
    rebuildAgents(now);
}

QVariantMap PlanController::counts() const { return m_plan.value("counts").toObject().toVariantMap(); }

QString PlanController::otherCounts() const
{
    const QJsonObject counts = m_plan.value("counts").toObject();
    QStringList out;
    if (const int n = counts.value("skipped").toInt(); n > 0) out << QStringLiteral("%1 skipped").arg(n);
    static const QStringList own{"done", "running", "waiting", "failed", "todo", "skipped", "stale"};
    for (auto it = counts.begin(); it != counts.end(); ++it)
        if (!own.contains(it.key()) && it.value().toInt() > 0) out << QStringLiteral("%1 %2").arg(it.value().toInt()).arg(shown(it.key()));
    return out.join(QStringLiteral(" \u00b7 "));
}

QString PlanController::summary() const
{
    int groups = 0, goals = 0, steps = 0;
    for (const auto &group : m_plan.value("groups").toArray()) {
        ++groups;
        for (const auto &value : group.toObject().value("goals").toArray()) {
            const QJsonObject goal = value.toObject();
            if (goal.value("hidden").toBool()) continue;
            ++goals;
            steps += int(goal.value("steps").toArray().size());
        }
    }
    if (!m_loaded) return {};
    return plural(groups, QStringLiteral("group")) + QStringLiteral(" \u00b7 ") + plural(goals, QStringLiteral("goal"))
         + QStringLiteral(" \u00b7 ") + plural(steps, QStringLiteral("step"));
}

QString PlanController::sinceLine() const
{
    const QDateTime seenAt = timeOf(m_plan.value("seen_at")), now = m_now();
    if (!seenAt.isValid()) return {};
    const qint64 minutes = std::max<qint64>(0, seenAt.secsTo(now) / 60);
    const QString ago = minutes < 1 ? QStringLiteral("just now")
        : (minutes < 60 ? plural(int(minutes), QStringLiteral("minute"))
           : minutes < 24 * 60 ? plural(int(minutes / 60), QStringLiteral("hour")) : plural(int(minutes / (24 * 60)), QStringLiteral("day"))) + " ago";
    int done = 0, failed = 0, waiting = 0, forYou = 0, started = 0, added = 0, other = 0;
    for (const auto &value : m_plan.value("changes").toArray()) {
        const QJsonObject change = value.toObject();
        const QString to = change.value("to").toString();
        if (to == "done") ++done;
        else if (to == "failed") ++failed;
        else if (to == "waiting") {
            ++waiting;
            for (const auto &step : goalById(change.value("goal").toString()).value("steps").toArray())
                if (step.toObject().value("id") == change.value("step") && step.toObject().value("waiting_for").toString() == "you") ++forYou;
        } else if (to == "running") ++started;
        else if (!change.contains("from")) ++added;
        else ++other;
    }
    QStringList parts;
    if (done) parts << plural(done, QStringLiteral("step")) + (done == 1 ? " was finished" : " were finished");
    if (failed) parts << QStringLiteral("%1 failed").arg(failed);
    if (forYou) parts << QStringLiteral("%1 now %2 for you").arg(forYou).arg(forYou == 1 ? "waits" : "wait");
    if (waiting > forYou) parts << QStringLiteral("%1 now %2").arg(waiting - forYou).arg(waiting - forYou == 1 ? "waits" : "wait");
    if (started) parts << QStringLiteral("%1 started").arg(started);
    if (added) parts << QStringLiteral("%1 new").arg(added);
    if (other) parts << QStringLiteral("%1 changed").arg(other);
    return "Since you looked " + ago + ": " + (parts.isEmpty() ? QStringLiteral("nothing changed") : parts.join(QStringLiteral(", "))) + '.';
}

QVariantList PlanController::changes() const
{
    const QDateTime now = m_now();
    QVariantList out;
    for (const auto &value : m_plan.value("changes").toArray()) {
        const QJsonObject change = value.toObject();
        bool leads = false;
        for (const auto &step : goalById(change.value("goal").toString()).value("steps").toArray())
            leads = leads || step.toObject().value("id") == change.value("step");
        out << QVariantMap{{"leads", leads},
                           {"goal", change.value("goal").toString()},
                           {"step", change.value("step").toString()},
                           {"title", line(change.value("title"))},
                           {"goalTitle", line(goalById(change.value("goal").toString()).value("title"))},
                           {"text", (timeOf(change.value("at")).isValid() ? clockText(timeOf(change.value("at")), now) + QStringLiteral(" \u00b7 ") : QString()) + stateWord(change.value("to").toString())
                                       + (leads ? QString() : QStringLiteral(" \u00b7 no longer in the plan"))}};
    }
    return out;
}

QVariantList PlanController::waits() const { return waitsAt(m_now()); }

QVariantList PlanController::waitsAt(const QDateTime &now) const
{
    QVariantList out;
    for (const auto &value : m_plan.value("waits").toArray()) {
        const QJsonObject wait = value.toObject();
        const auto s = m_session(wait.value("session_id").toString());
        const QString kind = wait.value("kind").toString();
        QString action, why;
        if (kind == "question") {
            if (s && s->question) action = QStringLiteral("Answer");
            else if (s) why = QStringLiteral("already answered");
            else why = QStringLiteral("its agent is gone");
        } else if (kind == "pull") {
            if (s || !wait.value("url").toString().isEmpty()) action = QStringLiteral("Open");
            else why = QStringLiteral("its agent is gone");
        } else if (kind != "step" && !wait.contains("step")) {
            // A kind this app does not know: its word, and nowhere to go.
        } else {
            bool there = false;
            for (const auto &step : goalById(wait.value("goal").toString()).value("steps").toArray())
                there = there || step.toObject().value("id") == wait.value("step");
            if (there) action = QStringLiteral("Show");
            else why = QStringLiteral("no longer in the plan");
        }
        out << QVariantMap{{"action", action},
                           {"why", why},
                           {"kind", kind},
                           {"session", wait.value("session_id").toString()},
                           {"title", line(wait.value("title"))},
                           {"text", kind == "question" || kind == "step" || kind == "pull" ? line(wait.value("text"))
                                    : wait.contains("text") ? kind + ": " + line(wait.value("text")) : kind},
                           {"agent", s ? shown(s->name) : QString()},
                           {"since", timeOf(wait.value("since")).isValid() ? "since " + clockText(timeOf(wait.value("since")), now) : QString()},
                           {"goal", wait.value("goal").toString()},
                           {"step", wait.value("step").toString()},
                           {"url", wait.value("url").toString()}};
    }
    return out;
}

QStringList PlanController::notes() const
{
    QStringList out;
    for (const auto &note : m_plan.value("notes").toArray()) out << line(note);
    return out;
}

QVariantList PlanController::groups() const
{
    QVariantList out;
    for (const auto &value : m_plan.value("groups").toArray())
        out << QVariantMap{{"id", value.toObject().value("id").toString()}, {"title", line(value.toObject().value("title"))}};
    return out;
}

QVariantList PlanController::goals() const
{
    QVariantList out;
    for (const auto &group : m_plan.value("groups").toArray())
        for (const auto &value : group.toObject().value("goals").toArray())
            out << QVariantMap{{"id", value.toObject().value("id").toString()}, {"title", line(value.toObject().value("title"))}};
    return out;
}

QVariantList PlanController::sources() const
{
    QStringList order;
    QHash<QString, int> counts;
    for (const auto &group : m_plan.value("groups").toArray())
        for (const auto &goal : group.toObject().value("goals").toArray()) {
            if (goal.toObject().value("hidden").toBool()) continue;
            for (const auto &step : goal.toObject().value("steps").toArray()) {
                const QString word = sourceWord(step.toObject().value("source").toString());
                if (!counts.contains(word)) order << word;
                ++counts[word];
            }
        }
    QVariantList out;
    for (const QString &word : std::as_const(order)) out << QVariantMap{{"source", word}, {"count", counts.value(word)}};
    return out;
}

void PlanController::shift(const QString &id, int by)
{
    QList<QStringList> lists{{}};
    for (const auto &group : m_plan.value("groups").toArray()) {
        lists[0] << group.toObject().value("id").toString();
        QStringList goals;
        for (const auto &goal : group.toObject().value("goals").toArray()) goals << goal.toObject().value("id").toString();
        lists << goals;
    }
    for (const QStringList &list : std::as_const(lists)) {
        const int at = int(list.indexOf(id)), to = at + by;
        if (at < 0) continue;
        if (to < 0 || to >= list.size()) return;
        // "before" names what it is to stand in front of; without it, it goes to the end.
        const QString before = list.value(by < 0 ? to : to + 1);
        QVariantMap op{{"op", "move"}, {"id", id}};
        if (!before.isEmpty()) op.insert("before", before);
        edit(op);
        return;
    }
}

void PlanController::setShowFinished(bool on)
{
    if (m_finished == on) return;
    m_finished = on;
    rebuild();
    emit changed();
}

void PlanController::setShowHidden(bool on)
{
    if (m_hidden == on) return;
    m_hidden = on;
    rebuild();
    emit changed();
}

void PlanController::unfold(const QString &goal)
{
    if (!m_unfolded.remove(goal)) m_unfolded.insert(goal);
    rebuild();
}

void PlanController::toggle(const QString &goal)
{
    const QJsonObject g = goalById(goal);
    if (g.isEmpty()) return;
    m_open.insert(goal, !m_open.value(goal, !allDone(g) && !g.value("folded").toBool()));
    rebuild();
}

int PlanController::reveal(const QString &goal, const QString &step)
{
    const QJsonObject g = goalById(goal);
    if (g.isEmpty()) return -1;
    if (g.value("folded").toBool()) m_finished = true;
    if (g.value("hidden").toBool()) m_hidden = true;
    m_open.insert(goal, true);
    for (const auto &value : g.value("steps").toArray())
        if (value.toObject().value("id").toString() == step && value.toObject().value("state").toString() == "done") m_unfolded.insert(goal);
    rebuild();
    emit changed();
    const QString key = "s:" + goal + '/' + step;
    const int row = m_rows.rowOf(key);
    mark(row >= 0 ? key : "o:" + goal);
    return row >= 0 ? row : m_rows.rowOf("o:" + goal);
}

void PlanController::mark(const QString &key)
{
    m_unmark.start();
    if (m_marked == key) return;
    m_marked = key;
    emit markedChanged();
}

int PlanController::next(const QString &state)
{
    QList<std::pair<QString, QString>> found;
    for (const auto &group : m_plan.value("groups").toArray())
        for (const auto &value : group.toObject().value("goals").toArray()) {
            const QJsonObject goal = value.toObject();
            if (goal.value("hidden").toBool()) continue; // not counted
            for (const auto &v : goal.value("steps").toArray()) {
                const QJsonObject step = v.toObject();
                if ((step.value("stale").toBool() ? QStringLiteral("stale") : step.value("state").toString()) == state)
                    found << std::pair{goal.value("id").toString(), step.value("id").toString()};
            }
        }
    if (found.isEmpty()) return -1;
    int at = 0;
    for (int i = 0; i < found.size(); ++i)
        if (m_gone.value(state) == found[i].first + '/' + found[i].second) at = (i + 1) % int(found.size());
    m_gone.insert(state, found[at].first + '/' + found[at].second);
    return reveal(found[at].first, found[at].second);
}

QString PlanController::staleLine() const
{
    const int n = m_plan.value("counts").toObject().value("stale").toInt();
    if (n <= 0) return {};
    return n == 1 ? QStringLiteral("1 said running, its agent stopped") : QStringLiteral("%1 said running, their agents stopped").arg(n);
}

void PlanController::open(const QString &goal, const QString &step)
{
    for (const auto &value : goalById(goal).value("steps").toArray()) {
        const QJsonObject o = value.toObject();
        if (o.value("id").toString() != step) continue;
        const QString session = o.value("session_id").toString(), worker = o.value("worker").toString();
        const bool here = !session.isEmpty() && m_session(session).has_value();
        const QJsonObject link = o.value("link").toObject();
        const QString kind = link.value("kind").toString(), url = link.value("url").toString();
        if (!worker.isEmpty() && here) emit workerRequested(session, worker);
        else if (kind == "pull" || kind == "check") openPullUrl(session, url);
        else if (!url.isEmpty()) emit linkRequested(url);
        else if (here) emit agentRequested(session, QStringLiteral("terminal"));
        return;
    }
}

void PlanController::openPull(const QString &session, const QString &url) { openPullUrl(session, url); }

// An agent can have several pull requests over time, and its panel shows only the present one.
void PlanController::openPullUrl(const QString &session, const QString &url)
{
    const auto s = m_session(session);
    const bool held = s && !s->prUrl.isEmpty() && (url == s->prUrl || url.startsWith(s->prUrl + '/') || url.startsWith(s->prUrl + '#'));
    if (held) emit agentRequested(session, QStringLiteral("pull"));
    else if (!url.isEmpty()) emit linkRequested(url);
}

void PlanController::answer(const QString &session)
{
    if (m_session(session)) emit answerRequested(session);
}

void PlanController::ask(const QString &session)
{
    if (!m_supported || m_asks.contains(session) || m_askStates.value(session) == "Asked.") return;
    const auto say = [this, session](const QString &what) {
        m_askStates.insert(session, what);
        ++m_askRevision;
        emit changed();
    };
    const auto asks = [this, session] {
        const auto ask = m_terminals->ask(session);
        return ask && ask->kind != AgentAsk::Kind::Finished;
    };
    const QString asked = QStringLiteral("The agent asks something. Nothing was sent.");
    if (asks()) {
        say(asked);
        return;
    }
    if (m_terminals->lineStands(session)) {
        say(QuestionsController::lineStandsText());
        return;
    }
    const quint64 seen = m_terminals->inputsOf(session);
    const quint64 terminal = m_terminals->reserve(session);
    if (terminal == 0) {
        say(m_terminals->canType(session) ? QStringLiteral("Something else is being typed into this terminal. Nothing was sent.")
                                          : QStringLiteral("This agent's terminal is not open in this app. Nothing was sent."));
        return;
    }
    m_asks.insert(session);
    say(QStringLiteral("Asking\u2026"));
    const auto finish = [this, session, say](const QString &problem) {
        m_asks.remove(session);
        say(problem.isEmpty() ? QStringLiteral("Asked.") : problem);
    };
    m_rpc(QStringLiteral("plan.ask"), {{"session_id", session}}, [this, session, terminal, seen, finish, asks, asked](const RpcResult &r) {
        const auto steps = r.ok ? stepsFromJson(r.result.toObject().value("type").toArray()) : std::nullopt;
        if (steps && asks()) { // it began to ask meanwhile
            m_terminals->typeSteps(session, terminal, {}, [](const QString &) {});
            finish(asked);
            return;
        }
        if (steps) {
            m_terminals->typeMessage(session, terminal, *steps, seen, finish);
            return;
        }
        m_terminals->typeSteps(session, terminal, {}, [](const QString &) {}); // gives the terminal back
        finish(r.ok ? QStringLiteral("This app does not know how to type it. Nothing was sent.") : r.errorMessage);
    });
}

// ---- one agent at a time ----------------------------------------------------------------------------------------------

namespace {
/// A step is an agent's when it says so, or says nothing and the goal is that agent's alone. "none": nobody's goal.
bool stepOf(const QString &agent, const QJsonObject &goal, const QJsonObject &step)
{
    const QString session = step.value("session_id").toString();
    const QJsonArray ids = goal.value("session_ids").toArray();
    if (agent == "none") return session.isEmpty() && ids.isEmpty();
    return session.isEmpty() ? ids.size() == 1 && ids.at(0).toString() == agent : session == agent;
}

QList<QJsonObject> allGoals(const QJsonObject &plan, bool hidden)
{
    QList<QJsonObject> out;
    for (const auto &group : plan.value("groups").toArray())
        for (const auto &value : group.toObject().value("goals").toArray()) {
            const QJsonObject goal = value.toObject();
            if (hidden || !goal.value("hidden").toBool()) out << goal;
        }
    return out;
}
}

/// The goals an agent has a part in: it works on them, or a step of them is its own.
QList<QJsonObject> PlanController::goalsOf(const QString &agent) const
{
    QList<QJsonObject> out;
    for (const QJsonObject &goal : allGoals(m_plan, m_hidden)) {
        const QJsonArray ids = goal.value("session_ids").toArray(), steps = goal.value("steps").toArray();
        const bool mine = std::any_of(steps.begin(), steps.end(), [&](const QJsonValue &v) { return stepOf(agent, goal, v.toObject()); });
        if (mine || (agent == "none" ? false : ids.contains(agent))) out << goal;
    }
    return out;
}

void PlanController::rebuildAgents(const QDateTime &now)
{
    // In the order the plan first names them, so that a line does not move but from one group to another.
    QStringList ids;
    const auto named = [&ids](const QString &id) {
        if (!id.isEmpty() && !ids.contains(id)) ids << id;
    };
    const QList<QJsonObject> goals = allGoals(m_plan, m_hidden);
    bool nobody = false;
    struct Of {
        QString title; ///< of its first goal
        int done = 0, open = 0, total = 0;
    };
    QHash<QString, Of> of;
    for (const QJsonObject &goal : goals) {
        const QJsonArray sessions = goal.value("session_ids").toArray();
        const QString title = line(goal.value("title"));
        const auto part = [&](const QString &id) {
            named(id);
            if (!id.isEmpty() && of[id].title.isEmpty()) of[id].title = title;
        };
        for (const auto &id : sessions) part(id.toString());
        bool anyones = !sessions.isEmpty();
        for (const auto &value : goal.value("steps").toArray()) {
            const QJsonObject step = value.toObject();
            const QString session = step.value("session_id").toString(), state = step.value("state").toString();
            part(session);
            anyones = anyones || !session.isEmpty();
            // As stepOf says.
            const QString owner = !session.isEmpty() ? session : sessions.size() == 1 ? sessions.at(0).toString() : QString();
            if (owner.isEmpty()) continue;
            Of &o = of[owner];
            ++o.total;
            o.done += state == "done";
            o.open += state != "done" && state != "skipped";
        }
        nobody = nobody || !anyones;
    }
    QHash<QString, int> waiting;
    for (const auto &wait : m_plan.value("waits").toArray()) {
        const QString id = wait.toObject().value("session_id").toString();
        named(id);
        ++waiting[id];
    }

    struct Line {
        QVariantMap data;
        int group; ///< 0 needs you, 1 working, 2 finished
    };
    QList<Line> lines;
    for (const QString &id : std::as_const(ids)) {
        const auto s = m_session(id);
        const auto [title, done, open, total] = of.value(id);
        const bool failed = s && s->state == SessionState::Failed;
        const bool asks = s && s->state == SessionState::WaitingOnMe && !isFinishedTurn(*s);
        const bool works = s && (s->state == SessionState::Running || s->state == SessionState::Preparing);
        const int badge = waiting.value(id);
        const int group = badge > 0 || asks || failed ? 0 : ended(s) || (total > 0 && open == 0 && !works) ? 2 : 1;
        QString tone;
        if (failed) tone = "bad";
        else if (asks) tone = "attention";
        else if (s && s->state == SessionState::WaitingOnMe) tone = "teal";
        else if (works) tone = "good";
        else if (s && s->state == SessionState::Review) tone = "info";
        lines << Line{{{"kind", "agent"},
                       {"id", id},
                       // An agent that is gone has no name left: its goal says which it was.
                       {"name", s ? shown(s->name) : title},
                       {"gone", !s.has_value()},
                       {"tone", tone},
                       {"badge", badge},
                       {"count", total > 0 ? QStringLiteral("%1/%2").arg(done).arg(total) : QString()}},
                      group};
    }
    // What waits for an answer stands above what only failed.
    std::stable_sort(lines.begin(), lines.end(), [](const Line &a, const Line &b) {
        if (a.group != b.group) return a.group < b.group;
        return a.group == 0 && a.data.value("badge").toInt() > 0 && b.data.value("badge").toInt() == 0;
    });

    QList<PlanRows::Row> rows;
    QVariantList choices;
    QStringList present{"all"};
    if (m_loaded) {
        int done = 0, total = 0;
        for (const QJsonObject &goal : goals)
            for (const auto &step : goal.value("steps").toArray()) {
                ++total;
                done += step.toObject().value("state").toString() == "done";
            }
        rows << PlanRows::Row{"all", {{"kind", "all"}, {"id", "all"}, {"name", "All agents"}, {"count", QStringLiteral("%1/%2").arg(done).arg(total)}, {"badge", 0}}};
        choices << QVariantMap{{"id", "all"}, {"label", "All agents"}};
        static const char *const heads[] = {"Needs you", "Working", "Finished"};
        static const char *const words[] = {"needs you", "working", "finished"};
        int group = -1;
        for (const Line &l : std::as_const(lines)) {
            const QString id = l.data.value("id").toString();
            if (l.group != group) {
                group = l.group;
                rows << PlanRows::Row{QStringLiteral("h:%1").arg(group), {{"kind", "head"}, {"name", heads[group]}}};
            }
            QVariantMap data = l.data;
            data.insert("group", words[group]);
            rows << PlanRows::Row{"a:" + id, data};
            choices << QVariantMap{{"id", id}, {"label", l.data.value("name").toString() + QStringLiteral(" \u00b7 ") + words[group]}};
            present << id;
        }
        if (nobody) {
            rows << PlanRows::Row{"none", {{"kind", "none"}, {"id", "none"}, {"name", "No agent"}, {"count", QString()}, {"badge", 0}}};
            choices << QVariantMap{{"id", "none"}, {"label", "No agent"}};
            present << "none";
        }
    }
    m_choices = choices;
    m_agentRows.set(rows);

    if (!m_loaded) m_current.clear();
    else if (m_ruled || !present.contains(m_current)) {
        m_ruled = false;
        if (present.contains(m_wanted)) m_current = m_wanted;
        else {
            // The first that needs the owner, else the first that works.
            m_current = !lines.isEmpty() && lines.first().group < 2 ? lines.first().data.value("id").toString() : QStringLiteral("all");
            m_ruled = m_current == "all";
        }
    }
    noteSeen();
    showPage(now);
}

void PlanController::showPage(const QDateTime &now)
{
    const bool one = !m_current.isEmpty() && m_current != "all";
    m_head = one ? headOf(m_current, now) : QVariantMap();
    m_agentPage.set(one ? pageOf(m_current, now) : QList<PlanRows::Row>());
}

void PlanController::noteSeen()
{
    if (m_shown && m_readThisVisit && m_current == "all") m_sawAll = true;
}

void PlanController::showAll()
{
    m_ruled = false;
    m_current = QStringLiteral("all");
    noteSeen();
    showPage(m_now());
    tellAbove();
}

QVariantMap PlanController::headOf(const QString &agent, const QDateTime &now) const
{
    const QList<QJsonObject> goals = goalsOf(agent);
    QVariantMap head{{"id", agent}, {"open", false}, {"askable", false}};
    // One goal is named here; more are headings on the page.
    if (goals.size() == 1) head.insert("goal", goalRow(goals.first(), now));
    if (agent == "none") {
        head.insert("name", "No agent");
        head.insert("line", "Goals that no agent works on");
        return head;
    }
    const auto s = m_session(agent);
    if (!s) {
        head.insert("name", goals.isEmpty() ? QStringLiteral("An agent") : line(goals.first().value("title")));
        head.insert("line", "This agent is gone");
        return head;
    }
    QString state;
    if (s->state == SessionState::Running || s->state == SessionState::Preparing) {
        state = QStringLiteral("working");
        if (s->progress && s->progress->workingSince.isValid()) state += " for " + lasted(s->progress->workingSince, now);
    } else if (s->state == SessionState::WaitingOnMe) state = isFinishedTurn(*s) ? QStringLiteral("finished its turn") : QStringLiteral("waits for you");
    else if (s->state == SessionState::Review) state = QStringLiteral("in review");
    else if (s->state == SessionState::Failed) state = QStringLiteral("failed");
    else state = QStringLiteral("finished");
    QStringList facts{s->agent == AgentKind::Codex ? QStringLiteral("Codex") : QStringLiteral("Claude")};
    if (!s->repoPath.isEmpty()) facts << shown(s->repoPath.section('/', -1, -1, QString::SectionSkipEmpty));
    if (!s->host.isEmpty() && s->host != "local") facts << shown(s->host);
    facts << state;
    head.insert("name", shown(s->name));
    head.insert("line", facts.join(QStringLiteral(" \u00b7 ")));
    head.insert("failure", s->state == SessionState::Failed ? line(s->failureReason.section('\n', 0, 0)) : QString());
    head.insert("open", true);
    head.insert("askable", !ended(s));
    return head;
}

/// Waits for you, Failed, Now, Next, Done.
QList<PlanRows::Row> PlanController::pageOf(const QString &agent, const QDateTime &now)
{
    const QString prefix = "p/" + agent + '/';
    const QList<QJsonObject> goals = goalsOf(agent);
    QList<PlanRows::Row> out;
    const auto section = [&](const QString &id, const QString &title, int count, const QString &fold) {
        out << PlanRows::Row{prefix + id, {{"kind", "section"}, {"title", title}, {"count", count}, {"fold", fold},
                                           {"open", m_sections.contains(agent + '/' + id)}}};
    };

    QSet<QString> waited; // goal/step that is shown as a wait
    QList<PlanRows::Row> waits;
    int n = 0;
    for (const auto &value : waitsAt(now)) {
        QVariantMap wait = value.toMap();
        if (wait.value("session").toString() != agent) continue;
        const QString goal = wait.value("goal").toString(), step = wait.value("step").toString();
        const QString kind = wait.value("kind").toString();
        QString note;
        if (kind == "step")
            for (const auto &v : goalById(goal).value("steps").toArray()) {
                if (v.toObject().value("id").toString() != step) continue;
                waited << goal + '/' + step;
                note = line(v.toObject().value("note"));
                // Core sends the note as the wait's text: once is enough.
                if (note == wait.value("text").toString()) note.clear();
                // It stands here already: the action leads to what a click on the step opens, when there is that.
                const bool leads = stepRow(goal, v.toObject(), now).value("openable").toBool();
                wait.insert("action", leads ? "Open" : "");
                wait.insert("why", leads ? "" : "its agent is gone");
            }
        // Its title is the agent's name, which the header already says.
        if (kind == "question") wait.insert("title", "Asks you");
        wait.insert("what", kind);
        wait.insert("kind", "wait");
        wait.insert("note", note);
        const QString id = kind == "step" ? goal + '/' + step : kind + '/' + wait.value("url").toString() + QString::number(n++);
        waits << PlanRows::Row{prefix + "w:" + id, wait};
    }
    if (!waits.isEmpty()) {
        section("waits", "Waits for you", int(waits.size()), {});
        out += waits;
    }

    struct Step {
        QJsonObject goal, step;
    };
    QList<Step> failed, current, next, done;
    int skipped = 0;
    for (const QJsonObject &goal : goals)
        for (const auto &value : goal.value("steps").toArray()) {
            const QJsonObject step = value.toObject();
            if (!stepOf(agent, goal, step) || waited.contains(goal.value("id").toString() + '/' + step.value("id").toString())) continue;
            const QString state = step.value("state").toString();
            if (state == "failed") failed << Step{goal, step};
            else if (state == "todo") next << Step{goal, step};
            else if (state == "done" || state == "skipped") done << Step{goal, step};
            else current << Step{goal, step};
            skipped += state == "skipped";
        }

    const bool headings = goals.size() > 1 || agent == "none";
    const auto lay = [&](const QString &id, const QList<Step> &steps) {
        QString goal;
        for (const Step &s : steps) {
            const QString in = s.goal.value("id").toString();
            const bool first = in != goal;
            if (first && headings) {
                QVariantMap name = goalRow(s.goal, now);
                name.insert("kind", "goalname");
                out << PlanRows::Row{prefix + id + "/g:" + in, name};
            }
            QVariantMap row = stepRow(in, s.step, now);
            // On its own page a step need not say whose it is, nor under "Next" that it is to come.
            const QString by = line(s.step.value("by"));
            if (row.value("state") == "running" && by.isEmpty()) row.insert("who", QString());
            if (row.value("state") == "todo") row.insert("head", QString());
            row.insert("alone", true);
            row.insert("first", headings ? first : &s == &steps.first());
            row.insert("last", false);
            goal = in;
            out << PlanRows::Row{prefix + "s:" + in + '/' + s.step.value("id").toString(), row};
            const bool last = &s == &steps.last() || (headings && (&s + 1)->goal.value("id").toString() != in);
            if (last) out.last().data.insert("last", true);
        }
    };
    if (!failed.isEmpty()) {
        section("failed", "Failed", int(failed.size()), {});
        lay("failed", failed);
    }
    if (!current.isEmpty()) {
        section("now", "Now", 0, {});
        lay("now", current);
    }
    if (!next.isEmpty()) {
        // A few say what comes; one more is shown rather than folded away.
        const bool folds = next.size() > 4, open = m_sections.contains(agent + "/next");
        const int rest = int(next.size()) - 3;
        section("next", "Next", 0, {});
        lay("next", folds && !open ? next.mid(0, 3) : next);
        if (folds)
            out << PlanRows::Row{prefix + "more", {{"kind", "more"}, {"fold", "next"}, {"title", open ? QStringLiteral("Show less") : QStringLiteral("%1 more to come").arg(rest)}}};
    }
    if (!done.isEmpty()) {
        section("done", "Done", int(done.size()) - skipped, "done");
        if (skipped) out.last().data.insert("skipped", skipped);
        if (m_sections.contains(agent + "/done")) lay("done", done);
    }
    if (out.isEmpty()) out << PlanRows::Row{prefix + "empty", {{"kind", "empty"}, {"title", "No steps yet."}}};
    return out;
}

void PlanController::choose(const QString &id)
{
    if (id.isEmpty()) return;
    m_ruled = false;
    m_current = id;
    if (m_wanted != id) {
        m_wanted = id;
        emit chose(id);
    }
    noteSeen();
    showPage(m_now());
    tellAbove();
}

void PlanController::chooseNext(int by)
{
    QStringList ids;
    for (const QVariant &choice : std::as_const(m_choices)) ids << choice.toMap().value("id").toString();
    const int at = int(ids.indexOf(m_current));
    if (at >= 0 && at + by >= 0 && at + by < ids.size()) choose(ids.at(at + by));
}

void PlanController::unfoldAgent(const QString &section)
{
    const QString key = m_current + '/' + section;
    if (!m_sections.remove(key)) m_sections.insert(key);
    showPage(m_now());
}

void PlanController::openAgent(const QString &session)
{
    if (m_session(session)) emit agentRequested(session, QStringLiteral("terminal"));
}

} // namespace sy

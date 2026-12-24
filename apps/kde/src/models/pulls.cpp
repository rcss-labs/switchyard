#include "models/pulls.h"

#include <QJsonArray>
#include <QDateTime>

#include "models/noticeplan.h"
#include "models/question.h"
#include "models/questionscontroller.h"

namespace sy {

namespace {
const QString kAnswerFirst = QStringLiteral("The agent asks something. Answer that first.");
const QString kLost = QStringLiteral("No answer arrived. Look at the pull request before trying again.");
constexpr int kLimitMs = 90000, kLogLines = 200, kLineLength = 2000;

QStringList ids(const QJsonValue &list, const QString &state = {})
{
    QStringList out;
    for (const auto &value : list.toArray()) {
        const QJsonObject o = value.toObject();
        if (state.isEmpty() || o.value("state").toString() == state) out << o.value("id").toString();
    }
    return out;
}
/// What is drawn of a log: the last lines, a very long line cut.
QString shownText(const QString &text)
{
    QStringList lines = text.split(QLatin1Char('\n'));
    if (lines.size() > kLogLines) lines = lines.mid(lines.size() - kLogLines);
    for (QString &line : lines)
        if (line.size() > kLineLength) line = line.left(kLineLength) + QStringLiteral(" \u2026");
    return lines.join(QLatin1Char('\n'));
}
QString words(const QJsonObject &check)
{
    const QString state = check.value("state").toString();
    const int seconds = check.value("duration_seconds").toInt(-1);
    const QString time = seconds < 0 ? QString() : seconds < 60 ? QStringLiteral("%1 s").arg(seconds) : QStringLiteral("%1 min").arg(seconds / 60);
    if (time.isEmpty()) return state;
    if (state == "failed") return "failed after " + time;
    return state == "passed" ? "passed, " + time : state;
}
QString methodLabel(const QString &method)
{
    if (method == "merge") return QStringLiteral("Merge commit");
    return method == "squash" ? QStringLiteral("Squash and merge") : QStringLiteral("Rebase and merge");
}
QString ago(const QString &at)
{
    const QDateTime time = QDateTime::fromString(at, Qt::ISODate);
    return time.isValid() ? time.toLocalTime().toString(QStringLiteral("d MMM, HH:mm")) : QString();
}
} // namespace

PullsController::PullsController(RpcFunction rpc, SessionLookup session, QuestionsController *answers, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_session(std::move(session)), m_answers(answers)
{
    m_poll.setInterval(30000); // Core counts a pulls.get as an open panel for 70 s
    connect(&m_poll, &QTimer::timeout, this, [this] { load(false); });
}

void PullsController::bump()
{
    ++m_revision;
    emit changed();
}

void PullsController::setSupported(bool on)
{
    if (m_supported == on) return;
    m_supported = on;
    bump();
    poll();
}

QJsonObject PullsController::pullOf(const QString &id) const { return m_views.value(id).value("pull").toObject(); }

bool PullsController::has(const QString &id) const
{
    if (!m_supported) return false;
    const auto s = m_session(id);
    return (s && !s->prUrl.isEmpty()) || !pullOf(id).isEmpty();
}

/// Starts or stops asking, as the panel and the window say.
void PullsController::poll()
{
    const bool on = m_supported && m_shown && !m_id.isEmpty();
    if (on && !m_poll.isActive()) {
        m_poll.start();
        load(false);
    } else if (!on) {
        m_poll.stop();
    }
}

// Core says it on the agent: asking about each pull request would count as an open panel.
bool PullsController::needsOwner(const QString &id) const
{
    const auto s = m_session(id);
    return s && s->pullNeedsYou;
}

bool PullsController::stillTrue(const QString &id, const QString &kind) const
{
    if (!m_views.contains(id) || kind == "pull_request_merged") return true;
    const QJsonObject pull = pullOf(id);
    const QString state = pull.value("state").toString();
    if (state != "open" && state != "draft") return false;
    if (kind == "pull_request_checks") return !ids(pull.value("checks"), "failed").isEmpty();
    if (kind == "pull_request_ready") return pull.value("merge_state").toString() == "ready";
    return true; // a review need not leave a comment to resolve
}

void PullsController::watch(const QString &id)
{
    if (m_id != id) {
        m_id = id;
        m_method.clear();
        m_open.clear();
        m_marked.clear();
        m_logs.clear();
        m_poll.stop();
    }
    bump();
    poll();
    emit opened(id);
}

void PullsController::unwatch(const QString &id)
{
    if (m_id != id) return;
    m_id.clear();
    poll();
}

void PullsController::setShown(bool shown)
{
    if (m_shown == shown) return;
    m_shown = shown;
    poll();
}

void PullsController::load(bool refresh)
{
    const QString id = m_id;
    QJsonObject params{{"id", id}};
    if (refresh) params.insert("refresh", true);
    m_rpc(QStringLiteral("pulls.get"), params, [this, id, asked = m_changes.value(id)](const RpcResult &r) {
        if (asked != m_changes.value(id)) return;
        if (r.ok) {
            if (m_getNotes.remove(id)) bump();
            take(r.result.toObject());
        } else if (!r.sent) {
            m_getNotes.insert(id, r.errorMessage);
            bump();
        }
    });
}

void PullsController::refresh() { load(true); }

void PullsController::take(const QJsonObject &view)
{
    const QString id = view.value("session_id").toString();
    if (id.isEmpty()) return;
    const QJsonObject now = view.value("pull").toObject(), old = pullOf(id);
    // Stopped or replaced by now: what was still on its way does not bring it back.
    if (const auto s = m_session(id); !now.isEmpty() && s && now.value("url").toString() != s->prUrl) return;
    // An answer that was read before what is shown does not replace it.
    if (!now.isEmpty() && now.value("url") == old.value("url") && now.value("fetched_at").toString() < old.value("fetched_at").toString()) return;
    if (m_views.value(id) == view) return;
    m_views.insert(id, view);
    bump();
    emit viewChanged(id);
}

void PullsController::sessionsChanged()
{
    m_notes.removeIf([this](QHash<QString, QString>::iterator note) {
        if (note.value() != kAnswerFirst) return false;
        const auto session = m_session(note.key());
        const auto ask = session ? askOf(*session) : std::nullopt;
        return !ask || ask->kind == AgentAsk::Kind::Finished;
    });
    if (!m_id.isEmpty() || m_supported) bump();
}

QString PullsController::logKey(const QString &check) const { return pullOf(m_id).value("head_sha").toString() + '/' + check; }

QVariantMap PullsController::card() const
{
    if (m_id.isEmpty()) return {};
    const QJsonObject view = m_views.value(m_id), pull = pullOf(m_id);
    QVariantMap out{{"known", !view.isEmpty()}, {"pull", !pull.isEmpty()}, {"problem", view.value("problem").toString()},
                    {"note", noteOf(m_id)}, {"busy", m_busy.contains(m_id)}};
    if (pull.isEmpty()) return out;
    const QString state = pull.value("state").toString(), merge = pull.value("merge_state").toString(), base = pull.value("base_branch").toString();
    QString chip, tone = QStringLiteral("neutral");
    if (state == "merged") { chip = "Merged"; tone = "good"; }
    else if (state == "closed") chip = "Closed";
    else if (state == "draft") chip = "Draft";
    else if (merge == "ready") { chip = "Ready to merge"; tone = "good"; }
    else if (merge == "conflicts") { chip = "Conflicts"; tone = "bad"; }
    else if (merge == "behind") { chip = "Behind " + base; tone = "attention"; }
    else if (merge == "review_missing") { chip = "Review missing"; tone = "attention"; }
    else if (merge == "blocked") { chip = "Blocked"; tone = "attention"; }
    else if (!merge.isEmpty()) chip = "GitHub is checking";

    QVariantList checks;
    for (const auto &value : pull.value("checks").toArray()) {
        const QJsonObject c = value.toObject();
        const QString id = c.value("id").toString(), checkState = c.value("state").toString();
        const Log log = m_logs.value(logKey(id));
        checks << QVariantMap{{"id", id}, {"name", c.value("name").toString()}, {"state", checkState}, {"words", words(c)},
                              {"url", c.value("url").toString()}, {"text", c.value("text").toString()},
                              {"hasLog", c.value("has_log").toBool() && checkState == "failed"}, {"open", m_open.contains(id)},
                              {"logState", log.state}, {"log", log.text}, {"step", log.step}, {"truncated", log.truncated},
                              {"marked", m_marked.contains(id)}};
    }
    QVariantList threads;
    QString path;
    for (const auto &value : pull.value("threads").toArray()) {
        const QJsonObject t = value.toObject();
        QVariantList comments;
        for (const auto &c : t.value("comments").toArray()) {
            const QJsonObject o = c.toObject();
            QStringList who{o.value("author").toString(), ago(o.value("at").toString())};
            who.removeAll(QString());
            comments << QVariantMap{{"who", who.join(QStringLiteral(" \u00b7 "))}, {"body", o.value("body").toString()}};
        }
        const QString id = t.value("id").toString(), its = t.value("path").toString();
        threads << QVariantMap{{"id", id}, {"path", its}, {"showPath", its != path},
                               {"line", t.value("line").isDouble() ? QStringLiteral("Line %1").arg(t.value("line").toInt()) : QStringLiteral("The file")},
                               {"outdated", t.value("outdated").toBool()}, {"url", t.value("url").toString()}, {"comments", comments},
                               {"marked", m_marked.contains(id)}};
        path = its;
    }
    QVariantList methods;
    for (const auto &value : pull.value("merge_methods").toArray()) methods << QVariantMap{{"id", value.toString()}, {"label", methodLabel(value.toString())}};
    const QString method = !m_method.isEmpty() ? m_method : pull.value("merge_methods").toArray().at(0).toString();
    QStringList notes;
    for (const auto &value : pull.value("notes").toArray()) notes << value.toString();
    const QStringList failed = ids(pull.value("checks"), "failed"), open = ids(pull.value("threads"));
    int marked = 0;
    for (const QString &id : failed + open) marked += m_marked.contains(id);
    const auto s = m_session(m_id);

    out.insert({{"title", pull.value("title").toString()},
                {"ref", QStringLiteral("%1 #%2 \u00b7 %3").arg(pull.value("repo").toString()).arg(pull.value("number").toInt()).arg(state)},
                {"branch", pull.value("branch").toString() + " into " + base + (pull.value("from_fork").toBool() ? QStringLiteral(" \u00b7 from a fork") : QString())},
                {"chipText", chip}, {"chipTone", tone},
                {"changesRequested", pull.value("changes_requested").toBool() && (state == "open" || state == "draft")}, {"notes", notes}, {"checks", checks}, {"threads", threads}, {"methods", methods},
                {"method", method}, {"state", state}, {"canMerge", state == "open" && merge == "ready" && !method.isEmpty()},
                {"repo", pull.value("repo").toString()}, {"number", pull.value("number").toInt()}, {"base", base},
                {"from", pull.value("branch").toString()}, {"head", pull.value("head_sha").toString()}, {"url", pull.value("url").toString()},
                {"canSend", (state == "open" || state == "draft") && !(failed.isEmpty() && open.isEmpty())},
                {"sendLabel", marked == 0 ? QStringLiteral("Send all to agent") : QStringLiteral("Send %1 to agent").arg(marked)},
                {"canFinish", state == "merged" && s && s->state != SessionState::Done}});
    return out;
}

void PullsController::toggleLog(const QString &check)
{
    if (m_open.remove(check)) return bump();
    m_open.insert(check);
    const QString id = m_id, key = logKey(check); // a log belongs to the commit it was read for
    if (m_logs.value(key).state == "loaded") return bump();
    m_logs.insert(key, {"loading", {}, {}, false});
    bump();
    m_rpc(QStringLiteral("pulls.log"), {{"id", id}, {"check_id", check}}, [this, key](const RpcResult &r) {
        const QJsonObject log = r.result.toObject();
        if (r.ok) m_logs.insert(key, {"loaded", shownText(log.value("text").toString()), log.value("step").toString(), log.value("truncated").toBool()});
        else m_logs.insert(key, {"failed", r.errorMessage, {}, false});
        bump();
    });
}

void PullsController::mark(const QString &id, bool on)
{
    if (on) m_marked.insert(id);
    else m_marked.remove(id);
    bump();
}

void PullsController::setMethod(const QString &method)
{
    m_method = method;
    bump();
}

void PullsController::sendOne(const QString &item)
{
    const QJsonObject pull = pullOf(m_id);
    const bool check = ids(pull.value("checks")).contains(item);
    send(check ? QStringList{item} : QStringList(), check ? QStringList() : QStringList{item}, false);
}

void PullsController::sendMarked()
{
    const QJsonObject pull = pullOf(m_id);
    QStringList checks, threads;
    for (const QString &id : ids(pull.value("checks"), "failed"))
        if (m_marked.contains(id)) checks << id;
    for (const QString &id : ids(pull.value("threads")))
        if (m_marked.contains(id)) threads << id;
    send(checks, threads, checks.isEmpty() && threads.isEmpty());
}

/// Writes what failed to the agent by the way of the dropdown's answers. Core continues an agent that had ended.
void PullsController::send(const QStringList &checks, const QStringList &threads, bool all)
{
    const QString id = m_id;
    const auto session = m_session(id);
    if (!session || m_busy.contains(id)) return;
    const bool ended = session->state == SessionState::Done || session->state == SessionState::Failed || session->state == SessionState::Review
                       || session->waitingReason == WaitingReason::Interrupted;
    m_notes.remove(id);
    quint64 terminal = 0, seen = 0;
    if (!ended) {
        const auto ask = askOf(*session);
        if (ask && ask->kind != AgentAsk::Kind::Finished) {
            m_notes.insert(id, kAnswerFirst);
            return bump();
        }
        // The message ends with Return and would take the owner's half-typed line along.
        if (m_answers->lineStands(id)) {
            m_notes.insert(id, QuestionsController::lineStandsText());
            return bump();
        }
        seen = m_answers->inputsOf(id);
        // Before the call: Core's message must have somewhere to go.
        terminal = m_answers->reserve(id);
        if (terminal == 0) {
            m_notes.insert(id, m_answers->canType(id) ? QStringLiteral("Something is already being sent to this agent.")
                                                      : QStringLiteral("This agent's terminal is not open here. Open the agent, then send."));
            return bump();
        }
    }
    QJsonObject params{{"id", id}};
    if (all) params.insert("all", true);
    else {
        params.insert("checks", QJsonArray::fromStringList(checks));
        params.insert("threads", QJsonArray::fromStringList(threads));
    }
    m_busy.insert(id);
    bump();
    auto finish = [this, id](const QString &note, bool sent) {
        m_busy.remove(id);
        m_notes.insert(id, note);
        if (sent && m_id == id) m_marked.clear();
        bump();
    };
    m_rpc(QStringLiteral("pulls.send"), params, [this, id, terminal, seen, finish](const RpcResult &r) {
        const QJsonObject send = r.result.toObject();
        const bool continued = r.ok && send.value("continued").toBool();
        const auto steps = r.ok && !continued ? stepsFromJson(send.value("type").toArray()) : std::optional<QList<TerminalStep>>(QList<TerminalStep>());
        const QString problem = !r.ok ? (r.sent ? kLost : r.errorMessage)
                                : !steps ? QStringLiteral("It was not sent: this version of the app does not know what to type. Update Switchyard.")
                                : QString();
        const QString done = continued ? QStringLiteral("The agent was continued with the message.") : QStringLiteral("Sent to the agent.");
        if (terminal == 0) return finish(problem.isEmpty() ? done : problem, problem.isEmpty());
        // Frees the agent also when there is nothing to type.
        m_answers->typeMessage(id, terminal, steps.value_or(QList<TerminalStep>()), seen, [finish, problem, done](const QString &notTyped) {
            const QString why = !problem.isEmpty() ? problem : notTyped;
            finish(why.isEmpty() ? done : why, why.isEmpty());
        });
    });
}

/// One request of an agent's panel at a time; what did not work is said in it.
void PullsController::request(const QString &method, const QJsonObject &params, const QString &id)
{
    if (m_busy.contains(id)) return;
    m_busy.insert(id);
    m_notes.remove(id);
    bump();
    auto *limit = new QTimer(this);
    limit->setSingleShot(true);
    auto waiting = std::make_shared<bool>(true);
    connect(limit, &QTimer::timeout, this, [this, limit, waiting, id] {
        limit->deleteLater();
        *waiting = false;
        m_busy.remove(id);
        m_notes.insert(id, kLost);
        bump();
    });
    limit->start(kLimitMs);
    const bool url = method == "pulls.set_url";
    if (url) ++m_changes[id];
    m_rpc(method, params, [this, id, url, params, limit = QPointer<QTimer>(limit), waiting](const RpcResult &r) {
        if (!*waiting) return;
        *waiting = false;
        if (limit) { limit->stop(); limit->deleteLater(); }
        m_busy.remove(id);
        if (url) ++m_changes[id];
        if (r.ok && url) {
            // Another pull request, or none, whatever was shown.
            m_views.insert(id, r.result.toObject());
            m_getNotes.remove(id);
            if (m_id == id) {
                m_open.clear();
                m_marked.clear();
            }
            emit viewChanged(id);
            if (!params.value("url").toString().isEmpty()) emit urlSet(id);
        } else if (r.ok) {
            take(r.result.toObject());
        } else {
            m_notes.insert(id, r.sent ? kLost : url && r.errorCode == error_code::InvalidParams
                                                    ? QStringLiteral("That is not the address of a GitHub pull request.") : r.errorMessage);
        }
        bump();
    });
}

// Core refuses when the agent's pull request is another by now than the one that was shown.
void PullsController::ready(const QString &id, const QString &url) { request(QStringLiteral("pulls.ready"), {{"id", id}, {"url", url}}, id); }

void PullsController::merge(const QString &id, const QString &method, const QString &head)
{
    request(QStringLiteral("pulls.merge"), {{"id", id}, {"method", method}, {"head_sha", head}}, id);
}

void PullsController::setUrl(const QString &id, const QString &url)
{
    request(QStringLiteral("pulls.set_url"), {{"id", id}, {"url", url.trimmed()}}, id);
}

} // namespace sy

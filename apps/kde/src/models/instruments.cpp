#include "models/instruments.h"

#include <QClipboard>
#include <QGuiApplication>
#include <QLocale>
#include <QRegularExpression>
#include <algorithm>

#include "client/markdown.h"              // isSafeLink

#include "models/listmodels.h"          // stateLabel
#include "models/question.h"            // pasteInput
#include "models/questionscontroller.h" // AnswerTerminals

namespace sy {

namespace {
const auto kNotKnown = QStringLiteral("not known");

QString str(const QJsonObject &o, const char *key) { return o.value(QLatin1String(key)).toString(); }
bool has(const QJsonObject &o, const char *key) { return o.value(QLatin1String(key)).isDouble(); }
/// A text from outside, on one line.
QString plain(const QJsonObject &o, const char *key) { return shownText(str(o, key)); }
QString number(qint64 n) { return QLocale(QLocale::English).toString(n); }
QString size(const QJsonValue &bytes) { return QLocale(QLocale::English).formattedDataSize(bytes.toInteger(), 0, QLocale::DataSizeTraditionalFormat); }
QDateTime time(const QJsonObject &o, const char *key) { return QDateTime::fromString(str(o, key), Qt::ISODate); }
QString when(const QDateTime &t)
{
    if (!t.isValid()) return kNotKnown;
    const QDateTime local = t.toLocalTime();
    return QLocale(QLocale::English).toString(local, local.date() == QDate::currentDate() ? QStringLiteral("HH:mm") : QStringLiteral("d MMM HH:mm"));
}
QString ago(const QDateTime &t)
{
    if (!t.isValid()) return kNotKnown;
    const qint64 minutes = std::max<qint64>(0, t.secsTo(QDateTime::currentDateTimeUtc()) / 60);
    auto some = [](qint64 n, const char *unit) { return QStringLiteral("%1 %2%3 ago").arg(n).arg(QLatin1String(unit), n == 1 ? "" : "s"); };
    if (minutes < 1) return QStringLiteral("just now");
    if (minutes < 60) return some(minutes, "minute");
    if (minutes < 48 * 60) return some(minutes / 60, "hour");
    return some(minutes / (24 * 60), "day");
}
QStringList names(const QJsonValue &list)
{
    QStringList out;
    for (const auto &v : list.toArray()) out << shownText(v.toString());
    return out;
}
void toClipboard(const QString &text)
{
    if (!text.isEmpty()) QGuiApplication::clipboard()->setText(text);
}
}

void Instrument::setSupported(bool on)
{
    const bool other = m_supported != on;
    m_supported = on;
    if (other) emit supportedChanged();
    bump();
    if (on) reload();
}

QString Instrument::agentName(const QString &id) const
{
    const auto s = m_session(id);
    return s ? shownText(s->name) : shownText(id);
}

void ListInstrument::show(const QList<QVariantMap> &rows)
{
    m_items.clear();
    QStringList ids;
    for (const QVariantMap &row : rows) {
        QString id = row.value(QStringLiteral("id")).toString();
        while (m_items.contains(id)) id += QLatin1Char('#');
        m_items.insert(id, row);
        ids << id;
    }
    m_ids.set(ids);
}

// ---- branches -------------------------------------------------------------------------------------------

BranchesController::BranchesController(RpcFunction rpc, AgentLookup session, QObject *parent)
    : ListInstrument(std::move(rpc), std::move(session), parent)
{
    m_timer.setInterval(30000);
    connect(&m_timer, &QTimer::timeout, this, &BranchesController::reload);
}

void BranchesController::setShown(bool shown)
{
    if (m_shown == shown) return;
    m_shown = shown;
    shown ? m_timer.start() : m_timer.stop();
    reload();
}

void BranchesController::reload()
{
    if (!m_shown || !m_supported) return;
    const int number = ++m_asked;
    m_rpc(QStringLiteral("branches.list"), {}, [this, number](const RpcResult &r) {
        if (number < m_taken) return;
        m_taken = number;
        if (r.ok) take(r.result.toObject());
        else m_error = r.errorMessage, rebuild();
    });
}

void BranchesController::take(const QJsonObject &o)
{
    m_data = o;
    m_loaded = !o.value("reading").toBool(); // nothing read yet: `branches_changed` brings the rows
    m_error.clear();
    rebuild();
}

void BranchesController::setSort(const QString &column)
{
    m_sort = column;
    rebuild();
}

void BranchesController::rebuild()
{
    QList<QVariantMap> out;
    for (const auto &value : m_data.value("repos").toArray()) {
        const QJsonObject repo = value.toObject();
        const QString key = str(repo, "host") + QLatin1Char('|') + str(repo, "repo");
        const bool hasBase = !str(repo, "base").isEmpty();
        out << QVariantMap{{"id", "repo:" + key}, {"kind", "repo"}, {"name", plain(repo, "name")}, {"host", plain(repo, "host")},
                           {"repo", str(repo, "repo")}, {"base", plain(repo, "base")},
                           {"fetched", !hasBase ? QString() : repo.contains("fetched_at") ? "Remote as of the last fetch, " + ago(time(repo, "fetched_at")) + "."
                                                                                          : QStringLiteral("When the last fetch was is not known.")},
                           {"fetching", repo.value("fetching").toBool() || m_fetching.contains("repo:" + key)},
                           {"error", m_fetchProblems.value("repo:" + key, plain(repo, "error"))}, {"canFetch", hasBase}};
        QList<std::pair<QJsonObject, QVariantMap>> rows;
        for (const auto &entry : repo.value("rows").toArray()) {
            const QJsonObject row = entry.toObject();
            const QString session = str(row, "session_id");
            // A worktree that did not answer has only its agent.
            const bool answered = row.contains("branch") || row.contains("head") || row.contains("changed");
            QString branch = !str(row, "branch").isEmpty() ? plain(row, "branch")
                           : !str(row, "head").isEmpty() ? "no branch, at " + plain(row, "head") : "branch " + kNotKnown;
            const QString base = !hasBase ? QString()
                               : has(row, "ahead") && has(row, "behind") ? QStringLiteral("%1 ahead, %2 behind").arg(row.value("ahead").toInt()).arg(row.value("behind").toInt())
                                                                         : kNotKnown;
            const bool notPushed = answered && !row.value("has_remote").toBool();
            const QString remote = !hasBase ? QString() : !answered ? kNotKnown : notPushed ? QStringLiteral("not pushed at all")
                                 : !has(row, "unpushed") ? kNotKnown
                                 : row.value("unpushed").toInt() == 0 ? QStringLiteral("pushed") : QStringLiteral("%1 not pushed").arg(row.value("unpushed").toInt());
            QString changes = QStringLiteral("changes ") + kNotKnown;
            if (has(row, "changed") && has(row, "untracked")) {
                const int changed = row.value("changed").toInt(), fresh = row.value("untracked").toInt();
                changes = !changed && !fresh ? QStringLiteral("nothing uncommitted") : QStringLiteral("%1 changed, %2 new").arg(changed).arg(fresh);
            }
            QStringList notes;
            QStringList same;
            for (const auto &other : row.value("same_branch_as").toArray()) same << agentName(other.toString());
            if (!same.isEmpty()) notes << "The same branch as " + same.join(", ") + ".";
            if (!str(row, "merged_by").isEmpty()) notes << "The pull request of " + agentName(str(row, "merged_by")) + " already merged this branch.";
            const QJsonObject commit = row.value("last_commit").toObject(), pull = row.value("pull").toObject();
            const bool needs = row.value("behind").toInt() > 0 || row.value("unpushed").toInt() > 0 || notPushed || !str(row, "in_progress").isEmpty();
            rows.append({row, QVariantMap{{"id", "row:" + key + QLatin1Char('|') + session}, {"kind", "row"}, {"sessionId", session},
                                          {"agent", agentName(session)}, {"state", m_session(session) ? stateLabel(m_session(session)->state) : QString()}, {"branch", branch}, {"branchName", str(row, "branch")}, {"base", base},
                                          {"remote", remote}, {"changes", changes}, {"inProgress", plain(row, "in_progress")},
                                          {"commit", commit.isEmpty() ? QString() : plain(commit, "subject") + " \u00b7 " + ago(time(commit, "at"))},
                                          {"pull", pull.isEmpty() ? QString() : QStringLiteral("#%1 %2").arg(pull.value("number").toInt()).arg(plain(pull, "state"))},
                                          {"notes", notes}, {"needsYou", needs}}});
        }
        std::stable_sort(rows.begin(), rows.end(), [this](const auto &a, const auto &b) {
            const auto &[left, l] = a;
            const auto &[right, r] = b;
            if (m_sort == "branch") return str(left, "branch") < str(right, "branch");
            if (m_sort == "base") return left.value("behind").toInt() > right.value("behind").toInt();
            if (m_sort == "changes")
                return left.value("changed").toInt() + left.value("untracked").toInt() > right.value("changed").toInt() + right.value("untracked").toInt();
            if (m_sort == "commit") return str(left.value("last_commit").toObject(), "at") > str(right.value("last_commit").toObject(), "at");
            if (m_sort.isEmpty() && l.value("needsYou").toBool() != r.value("needsYou").toBool()) return l.value("needsYou").toBool();
            return l.value("agent").toString().compare(r.value("agent").toString(), Qt::CaseInsensitive) < 0;
        });
        for (const auto &row : std::as_const(rows)) out << row.second;
    }
    const QStringList skipped = names(m_data.value("not_listed"));
    m_view = {{"loaded", m_loaded}, {"error", m_error}, {"sort", m_sort}, {"empty", m_loaded && out.isEmpty()},
              {"notListed", skipped.isEmpty() ? QString() : "Update Switchyard on " + skipped.join(", ") + " to list its agents."}};
    show(out);
    bump();
}

void BranchesController::fetch(const QString &id)
{
    const QVariantMap repo = item(id);
    if (repo.value("kind") != "repo" || repo.value("fetching").toBool()) return;
    m_fetchProblems.remove(id);
    m_fetching.insert(id);
    rebuild();
    QJsonObject params{{"repo", repo.value("repo").toString()}};
    const QString host = id.mid(5).section(QLatin1Char('|'), 0, 0);
    if (!host.isEmpty()) params.insert("host", host);
    const int number = ++m_asked;
    m_rpc(QStringLiteral("branches.fetch"), params, [this, id, number](const RpcResult &r) {
        m_fetching.remove(id);
        if (!r.ok) m_fetchProblems.insert(id, shownText(r.errorMessage)), rebuild();
        else if (number >= m_taken) m_taken = number, take(r.result.toObject());
        else rebuild();
    });
}

void BranchesController::copyBranch(const QString &id) const { toClipboard(item(id).value("branchName").toString()); }

// ---- left running ---------------------------------------------------------------------------------------

RunningController::RunningController(RpcFunction rpc, AgentLookup session, QObject *parent)
    : ListInstrument(std::move(rpc), std::move(session), parent)
{
    m_timer.setInterval(10000);
    connect(&m_timer, &QTimer::timeout, this, &RunningController::reload);
}

void RunningController::setShown(bool shown)
{
    if (m_shown == shown) return;
    m_shown = shown;
    shown ? m_timer.start() : m_timer.stop();
    if (!shown) m_ended.clear(), m_problems.clear(), m_placed.clear(), m_held = false;
    reload();
}

void RunningController::reload()
{
    if (!m_shown || !m_supported) return;
    const int number = ++m_asked;
    m_rpc(QStringLiteral("running.list"), {}, [this, number](const RpcResult &r) {
        if (number < m_taken) return;
        m_taken = number;
        if (r.ok) take(r.result.toObject());
        else m_error = r.errorMessage, rebuild();
    });
}

void RunningController::take(const QJsonObject &o)
{
    m_data = o;
    m_loaded = true;
    m_error.clear();
    rebuild();
}

void RunningController::stop(const QString &id, bool force)
{
    if (!m_supported || id.isEmpty() || m_stopping.contains(id)) return;
    QJsonObject row;
    for (const auto &v : m_data.value("rows").toArray())
        if (str(v.toObject(), "id") == id) row = v.toObject();
    if (row.isEmpty()) return;
    m_stopping.insert(id);
    m_problems.remove(id);
    rebuild();
    QJsonObject params{{"id", id}};
    if (force) params.insert("force", true);
    const int number = ++m_asked;
    m_rpc(QStringLiteral("running.stop"), params, [this, id, row, number](const RpcResult &r) {
        m_stopping.remove(id);
        if (r.ok) {
            if (number >= m_taken) m_taken = number, m_data = r.result.toObject();
        } else {
            if (r.errorCode == -32001) m_ended.insert(id, row), m_problems.insert(id, QStringLiteral("It already ended."));
            else m_problems.insert(id, shownText(r.errorMessage));
        }
        rebuild();
    });
}

QString readablePath(const QString &folder, const QString &path)
{
    static const QSet<QString> binary{"png", "jpg", "jpeg", "gif", "webp", "ico", "pdf", "zip", "tar", "tgz", "7z", "xz", "bz2", "zst",
                                      "jar", "class", "so", "o", "a", "bin", "exe", "dll", "dylib", "core", "dump", "pcap", "db",
                                      "sqlite", "woff", "woff2", "ttf", "mp3", "mp4", "mov"};
    if (path.isEmpty() || binary.contains(path.section('.', -1).toLower())) return {};
    if (path.startsWith('/')) return path;
    return folder.isEmpty() ? QString() : folder + '/' + path;
}

void RunningController::rebuild()
{
    QList<QJsonObject> rows;
    QSet<QString> seen;
    for (const auto &v : m_data.value("rows").toArray()) rows << v.toObject(), seen.insert(str(v.toObject(), "id"));
    for (auto it = m_ended.cbegin(); it != m_ended.cend(); ++it)
        if (!seen.contains(it.key())) rows << it.value();
    // Under the pointer every row keeps its place: one that went stays and says so, a new one comes last.
    QSet<QString> gone;
    if (m_held) {
        QList<QJsonObject> placed;
        for (const QJsonObject &old : std::as_const(m_placed)) {
            const auto now = std::find_if(rows.begin(), rows.end(), [&](const QJsonObject &r) { return str(r, "id") == str(old, "id"); });
            if (now == rows.end()) {
                placed << old;
                gone.insert(str(old, "id"));
            } else {
                placed << *now;
                rows.erase(now);
            }
        }
        rows = placed + rows;
    }
    m_placed = rows;
    QList<QVariantMap> out;
    for (const QJsonObject &row : std::as_const(rows)) {
        const QString id = str(row, "id"), host = str(row, "host");
        QStringList where;
        int port = 0;
        for (const auto &v : row.value("ports").toArray()) {
            const QJsonObject p = v.toObject();
            const QString address = plain(p, "address");
            const int number = p.value("port").toInt();
            if (!port) port = number;
            if (!p.value("open_to_network").toBool()) where << QStringLiteral("%1:%2").arg(address).arg(number);
            else if (address == "0.0.0.0" || address == "::") where << QStringLiteral("all addresses, port %1: reachable from the network").arg(number);
            else where << QStringLiteral("%1:%2: reachable from the network").arg(address).arg(number);
        }
        QVariantList urls;
        if (host.isEmpty())
            for (const auto &v : row.value("ports").toArray()) {
                const int number = v.toObject().value("port").toInt();
                QString at = str(v.toObject(), "address");
                if (at.isEmpty() || at == "0.0.0.0" || at == "::" || at == "*") at = QStringLiteral("localhost");
                else if (at.contains(':')) at = '[' + at + ']';
                const QString url = QStringLiteral("http://%1:%2").arg(at).arg(number);
                if (number && sy::isSafeLink(url)) urls << QVariantMap{{"port", number}, {"url", url}};
            }
        // A server on a host is reached through a tunnel, at the address it listens on there.
        QVariantList here;
        if (!host.isEmpty() && !m_ended.contains(id) && !gone.contains(id))
            for (const auto &v : row.value("ports").toArray()) {
                const int number = v.toObject().value("port").toInt();
                QString at = str(v.toObject(), "address");
                if (at.isEmpty() || at == "0.0.0.0" || at == "::" || at == "*") at = QStringLiteral("127.0.0.1");
                if (number) here << QVariantMap{{"port", number}, {"target", at}};
            }
        const QString agent = plain(row, "session_name");
        const bool byFolder = str(row, "by") == "folder";
        QString owner;
        if (row.contains("ended_at")) {
            const QDateTime ended = time(row, "ended_at");
            const QString on = ended.isValid() ? QLocale(QLocale::English).toString(ended.toLocalTime(), QStringLiteral("d MMM")) : QString();
            owner = !agent.isEmpty() ? agent + ", ended" + (on.isEmpty() ? QString() : " on " + on)
                                     : "an agent that ended" + (on.isEmpty() ? QString() : " on " + on);
        } else if (!agent.isEmpty()) owner = byFolder ? "stands in the folder of " + agent : agent + ", " + plain(row, "session_state").replace('_', ' ');
        else if (!str(row, "session_id").isEmpty()) owner = "an agent that was removed";
        const int below = row.value("below").toInt();
        out << QVariantMap{
            {"id", id}, {"name", plain(row, "name")}, {"host", shownText(host)}, {"where", where.isEmpty() ? QStringList{"no port"} : where},
            {"chain", names(row.value("chain")).join(" > ")}, {"folder", plain(row, "folder")},
            {"since", row.contains("since") ? "started " + ago(time(row, "since")) : QString()},
            {"memory", has(row, "memory_bytes") ? size(row.value("memory_bytes")) : "memory " + kNotKnown},
            {"image", plain(row.value("container").toObject(), "image")}, {"container", str(row, "kind") == "container"},
            {"owner", owner}, {"byFolder", byFolder}, {"sessionId", str(row, "session_id")},
            {"below", below == 0 ? QString() : below == 1 ? QStringLiteral("1 process below it will go on") : QStringLiteral("%1 processes below it will go on").arg(below)},
            {"urls", urls}, {"here", here}, {"hostName", host},
            {"address", !port ? QString() : (host.isEmpty() ? QStringLiteral("localhost") : host) + QLatin1Char(':') + QString::number(port)},
            {"canForce", row.value("can_force").toBool() && !m_ended.contains(id) && !gone.contains(id)}, {"stopping", m_stopping.contains(id)},
            {"ended", m_ended.contains(id) || gone.contains(id)},
            {"problem", m_problems.value(id, gone.contains(id) ? QStringLiteral("It ended.") : QString())}};
    }
    const QStringList skipped = names(m_data.value("not_listed"));
    m_view = {{"loaded", m_loaded}, {"error", m_error}, {"empty", m_loaded && out.isEmpty()},
              {"notes", names(m_data.value("notes"))},
              {"notListed", skipped.isEmpty() ? QString() : "Update Switchyard on " + skipped.join(", ") + " to list what runs there."}};
    show(out);
    bump();
}

void RunningController::setHeld(bool held)
{
    if (m_held == held) return;
    m_held = held;
    if (!held) rebuild();
}

void RunningController::copyAddress(const QString &id) const { toClipboard(item(id).value("address").toString()); }

// ---- files ----------------------------------------------------------------------------------------------

FilesController::FilesController(RpcFunction rpc, AgentLookup session, QObject *parent)
    : ListInstrument(std::move(rpc), std::move(session), parent)
{
    m_typing.setInterval(250); // one question for a word, not one a letter
    m_typing.setSingleShot(true);
    connect(&m_typing, &QTimer::timeout, this, &FilesController::reload);
}

void FilesController::showFor(const QString &agent, bool shown)
{
    if (agent == m_agent && shown == m_shown) return; // its counts say when to read again
    if (agent != m_agent) {
        m_agent = agent;
        m_data = {};
        m_loaded = false;
        m_error.clear();
        m_query.clear();
        ++m_asked;
        rebuild();
    }
    m_shown = shown;
    const auto s = m_session(agent);
    m_counts = s && s->files ? *s->files : QJsonObject();
    if (shown) reload();
}

void FilesController::setAgainst(const QString &against)
{
    if (m_against == against) return;
    m_against = against;
    rebuild();
    reload();
}

void FilesController::setQuery(const QString &query)
{
    if (m_query == query) return;
    m_query = query;
    m_typing.start();
}

void FilesController::sessionChanged(const Session &session)
{
    if (!m_shown || session.id != m_agent) return;
    const QJsonObject counts = session.files.value_or(QJsonObject());
    if (counts == m_counts) return;
    m_counts = counts;
    reload();
}

void FilesController::reload()
{
    if (!m_shown || !m_supported || m_agent.isEmpty()) return;
    QJsonObject params{{"id", m_agent}, {"against", m_against}};
    if (!m_query.isEmpty()) params.insert("query", m_query);
    const int number = ++m_asked;
    m_rpc(QStringLiteral("sessions.files"), params, [this, number](const RpcResult &r) {
        if (number != m_asked) return;
        if (r.ok) m_data = r.result.toObject(), m_loaded = true, m_error.clear();
        else m_error = shownText(r.errorMessage);
        rebuild();
    });
}

void FilesController::rebuild()
{
    QList<QVariantMap> out;
    const bool readsKnown = m_data.value("reads_known").toBool();
    const auto s = m_session(m_agent);
    const bool local = s && (s->host.isEmpty() || s->host == "local");
    auto note = [&](const QString &id, const QString &text) { out << QVariantMap{{"id", "note:" + id}, {"kind", "note"}, {"text", text}}; };
    auto file = [&](const char *list, const QJsonObject &f, bool never) {
        const QString path = str(f, "path");
        const bool outside = path.startsWith('/');
        QStringList detail;
        const int times = f.value("times").toInt();
        if (f.value("by_command").toBool()) detail << QStringLiteral("changed by a command");
        else if (times > 0) detail << (times == 1 ? QStringLiteral("once") : QStringLiteral("%1 times").arg(times));
        if (f.value("partial").toBool()) detail << QStringLiteral("in part");
        if (f.contains("first_at")) {
            const QString first = when(time(f, "first_at")), last = when(time(f, "last_at"));
            detail << (first == last ? first : first + " to " + last);
        }
        const QStringList workers = names(f.value("workers"));
        if (!workers.isEmpty()) detail << "by " + workers.join(", ");
        if (outside) detail << QStringLiteral("outside the folder");
        out << QVariantMap{{"id", QLatin1String(list) + QLatin1Char(':') + path}, {"kind", "file"}, {"path", path}, {"shown", shownText(path)},
                           {"detail", detail.join(" \u00b7 ")}, {"outside", outside}, {"canOpen", local}, {"read", s ? readablePath(s->path, path) : QString()},
                           {"canTell", never && shownText(path) == path}}; // a path with line breaks is not typed anywhere
    };
    auto section = [&](const char *key, const QString &title, const QJsonArray &list, int total, bool paths) {
        out << QVariantMap{{"id", QStringLiteral("head:") + key}, {"kind", "head"}, {"title", QStringLiteral("%1 (%2)").arg(title).arg(number(total))}};
        for (const auto &v : list) {
            if (paths) file(key, QJsonObject{{"path", v.toString()}}, QLatin1String(key) == QLatin1String("never"));
            else file(key, v.toObject(), false);
        }
        if (list.isEmpty()) note(QStringLiteral("none-") + key, QStringLiteral("None."));
        const int more = total - int(list.size());
        if (more > 0) note(QStringLiteral("more-") + key, number(more) + " more are not shown.");
        if (readsKnown) note(QStringLiteral("unseen-") + key, QStringLiteral("Reads through shell commands are not seen."));
    };
    if (m_loaded) {
        const QStringList told = names(m_data.value("notes"));
        for (int i = 0; i < told.size(); ++i) note(QStringLiteral("note%1").arg(i), told.at(i));
        const QJsonObject more = m_data.value("more").toObject();
        auto whole = [&](const char *key) { return int(m_data.value(QLatin1String(key)).toArray().size()) + more.value(QLatin1String(key)).toInt(); };
        if (readsKnown) section("read", "Read", m_data.value("read").toArray(), whole("read"), false);
        else {
            const QString tool = str(m_data, "tool") == "codex" ? QStringLiteral("Codex") : QStringLiteral("The agent");
            note("reads", tool + " reads through shell commands; Switchyard cannot see which files.");
        }
        section("changed", "Changed", m_data.value("changed").toArray(), whole("changed"), false);
        section("created", "Created", m_data.value("created").toArray(), whole("created"), false);
        if (readsKnown) {
            section("unread", "Changed without reading", m_data.value("unread_changed").toArray(), int(m_data.value("unread_changed").toArray().size()), true);
            const QJsonArray never = m_data.value("never").toArray();
            if (m_data.value("never_known").toBool(true))
                section("never", "Never opened", never, std::max(int(never.size()), m_data.value("never_total").toInt()), true);
            else {
                out << QVariantMap{{"id", "head:never"}, {"kind", "head"}, {"title", "Never opened"}};
                note(QStringLiteral("none-never"), QStringLiteral("Not known."));
            }
        }
    }
    m_view = {{"loaded", m_loaded}, {"error", m_error}, {"against", m_against}, {"readsKnown", readsKnown}, {"agent", m_agent},
              {"since", m_data.contains("since") ? "Counted since " + when(time(m_data, "since")) + "." : QString()}};
    show(out);
    bump();
}

void FilesController::copyPath(const QString &id) const { toClipboard(item(id).value("path").toString()); }

// ---- tools and variables --------------------------------------------------------------------------------

void ToolboxController::showFor(const QString &agent, bool shown)
{
    if (agent == m_agent && shown == m_shown) return; // `toolbox_changed` says when to read again
    if (agent != m_agent) {
        m_agent = agent;
        m_data = {};
        m_error.clear();
        m_pathTaken = false;
        ++m_asked;
        bump();
    }
    m_shown = shown;
    ask(false);
}

void ToolboxController::toolboxChanged(const QString &agent)
{
    if (agent == m_agent) ask(false);
}

void ToolboxController::ask(bool refresh)
{
    if (!m_shown || !m_supported || m_agent.isEmpty()) return;
    QJsonObject params{{"id", m_agent}};
    if (refresh) params.insert("refresh", true);
    const int number = ++m_asked;
    m_rpc(QStringLiteral("sessions.toolbox"), params, [this, number](const RpcResult &r) {
        if (number != m_asked) return;
        if (r.ok) m_data = r.result.toObject(), m_error.clear();
        else m_error = shownText(r.errorMessage);
        bump();
    });
}

void ToolboxController::refreshPath()
{
    const auto s = m_session(m_agent);
    QJsonObject params;
    if (s && !s->host.isEmpty() && s->host != "local") params.insert("host", s->host);
    const QString agent = m_agent;
    m_rpc(QStringLiteral("agents.refresh_path"), params, [this, agent](const RpcResult &r) {
        if (agent != m_agent) return;
        if (r.ok) m_pathTaken = true;
        else m_error = shownText(r.errorMessage);
        bump();
    });
}

QVariantMap ToolboxController::view() const
{
    auto found = [](const QJsonValue &v) {
        if (!v.isObject()) return QStringLiteral("not found");
        const QJsonObject f = v.toObject();
        return plain(f, "path") + " \u00b7 " + (!str(f, "problem").isEmpty() ? plain(f, "problem")
                                               : !str(f, "version").isEmpty() ? plain(f, "version") : QStringLiteral("version not known"));
    };
    QVariantList tools, variables, agentPath, terminalPath;
    for (const auto &v : m_data.value("tools").toArray()) {
        const QJsonObject t = v.toObject(), agent = t.value("agent").toObject(), terminal = t.value("terminal").toObject();
        QString mark;
        if (t.value("differs").toBool()) {
            if (agent.isEmpty()) mark = QStringLiteral("the agent does not find it");
            else if (terminal.isEmpty()) mark = QStringLiteral("only the agent finds it");
            else if (str(agent, "version") != str(terminal, "version")) mark = QStringLiteral("other version");
            else mark = QStringLiteral("other path");
        }
        tools << QVariantMap{{"name", plain(t, "name")}, {"agent", found(t.value("agent"))}, {"terminal", found(t.value("terminal"))}, {"mark", mark}};
    }
    std::stable_partition(tools.begin(), tools.end(), [](const QVariant &t) { return !t.toMap().value("mark").toString().isEmpty(); });
    // Names only: whatever else an entry holds is never looked at.
    for (const auto &v : m_data.value("variables").toArray()) {
        const QJsonObject o = v.toObject();
        QStringList note;
        if (!str(o, "source").isEmpty()) note << plain(o, "source");
        if (o.value("only_agent").toBool()) note << QStringLiteral("only the agent has it");
        else if (o.value("differs").toBool()) note << QStringLiteral("differs from your terminal");
        variables << QVariantMap{{"name", plain(o, "name")}, {"note", note.join(" \u00b7 ")},
                                 {"differs", o.value("differs").toBool() || o.value("only_agent").toBool()}};
    }
    const QJsonObject path = m_data.value("path").toObject();
    const QJsonArray mine = path.value("agent").toArray(), theirs = path.value("terminal").toArray();
    for (const auto &d : mine) agentPath << QVariantMap{{"dir", shownText(d.toString())}, {"only", !theirs.isEmpty() && !theirs.contains(d)}};
    for (const auto &d : theirs) terminalPath << QVariantMap{{"dir", shownText(d.toString())}, {"only", !mine.contains(d)}};
    const QString state = !str(m_data, "state").isEmpty() ? str(m_data, "state") : m_error.isEmpty() ? QStringLiteral("reading") : QStringLiteral("not_known");
    return {{"state", state}, {"error", m_error}, {"readAt", m_data.contains("read_at") ? "Looked " + when(time(m_data, "read_at")) : QString()},
            {"tools", tools}, {"variables", variables}, {"pathAgent", agentPath}, {"pathTerminal", terminalPath},
            {"notes", names(m_data.value("notes"))}, {"canRefreshPath", !theirs.isEmpty() && mine != theirs},
            {"pathNote", m_pathTaken ? QStringLiteral("New agents get your terminal's PATH. This agent keeps the one it has.") : QString()}};
}

// ---- account --------------------------------------------------------------------------------------------

namespace {
QString awsState(const QJsonObject &aws)
{
    const QString state = str(aws, "state"), profile = plain(aws, "profile");
    if (state == "known") return {};
    if (state == "not_asked") return QStringLiteral("account not asked");
    if (state == "expired")
        return "not known: the login has expired. Run `aws sso login" + (profile.isEmpty() ? QString() : " --profile " + profile) + "`.";
    if (state == "no_credentials") return QStringLiteral("not known: there are no credentials");
    if (state == "no_answer") return QStringLiteral("not known: AWS did not answer");
    if (state == "no_tool") return QStringLiteral("not known: the aws program was not found");
    return kNotKnown;
}

QVariantList accountLines(const QJsonObject &a)
{
    QVariantList out;
    auto line = [&](const char *label, const QStringList &parts) {
        QStringList kept = parts;
        kept.removeAll(QString());
        if (!kept.isEmpty()) out << QVariantMap{{"label", QLatin1String(label)}, {"text", kept.join(", ")}};
    };
    auto named = [](const char *what, const QString &value) { return value.isEmpty() ? QString() : QLatin1String(what) + value; };
    const QJsonObject aws = a.value("aws").toObject(), kube = a.value("kube").toObject(), github = a.value("github").toObject(), git = a.value("git").toObject();
    if (!aws.isEmpty())
        line("AWS", {str(aws, "state") == "known" ? (str(aws, "account").isEmpty() ? "account " + kNotKnown : "account " + plain(aws, "account")) : awsState(aws),
                     plain(aws, "principal"), named("region ", plain(aws, "region")), named("profile ", plain(aws, "profile")), named("from ", plain(aws, "source")),
                     aws.contains("asked_at") ? "asked at " + when(time(aws, "asked_at")) : QString()});
    if (!kube.isEmpty())
        line("Kubernetes", {named("context ", plain(kube, "context")), named("cluster ", plain(kube, "cluster")), named("namespace ", plain(kube, "namespace"))});
    if (!github.isEmpty()) line("GitHub", {plain(github, "login") + " on " + plain(github, "host"), named("from ", plain(github, "source"))});
    if (!git.isEmpty()) {
        const QString email = plain(git, "email");
        line("Git", {(plain(git, "name") + (email.isEmpty() ? QString() : " <" + email + ">")).trimmed()});
    }
    line("Docker", {named("context ", plain(a, "docker_context"))});
    line("Computer", {plain(a, "computer")});
    return out;
}
}

AccountController::AccountController(RpcFunction rpc, AgentLookup session, QObject *parent)
    : Instrument(std::move(rpc), std::move(session), parent)
{
    m_timer.setInterval(60000); // a context switched in a terminal is seen
    connect(&m_timer, &QTimer::timeout, this, &AccountController::tick);
}

void AccountController::showFor(const QString &agent, bool shown)
{
    if (agent == m_agent && shown == m_shown) return; // read again every minute
    if (agent != m_agent) {
        m_agent = agent;
        m_data = {};
        m_error.clear();
        m_askingAws = false;
        ++m_asked;
        bump();
    }
    m_shown = shown;
    shown ? m_timer.start() : m_timer.stop();
    reload();
}

void AccountController::tick()
{
    if (!m_askingAws) ask(true, false); // a newer question would throw the answer of AWS away
}

void AccountController::ask(bool refresh, bool askAws)
{
    if (!m_shown || !m_supported || m_agent.isEmpty()) return;
    QJsonObject params{{"id", m_agent}};
    if (refresh) params.insert("refresh", true);
    if (askAws) params.insert("ask_aws", true);
    const int number = ++m_asked;
    m_askingAws = askAws;
    if (askAws) bump();
    m_rpc(QStringLiteral("sessions.account"), params, [this, number](const RpcResult &r) {
        if (number != m_asked) return;
        m_askingAws = false;
        if (r.ok) m_data = r.result.toObject(), m_error.clear();
        else m_error = shownText(r.errorMessage);
        bump();
    });
}

namespace {
QString previewKey(const QString &repo, const QString &host) { return (host == "local" ? QString() : host) + QLatin1Char('\n') + repo; }
}

void AccountController::previewFor(const QString &repo, const QString &host, bool askAws)
{
    if (!m_supported) return;
    const QString key = previewKey(repo, host);
    QJsonObject params;
    if (!repo.isEmpty()) params.insert("repo", repo);
    if (!host.isEmpty() && host != "local") params.insert("host", host);
    if (askAws) params.insert("ask_aws", true);
    const int number = ++m_previewAsked[key];
    if (askAws) m_previewAskingAws.insert(key), bump();
    else m_previewAskingAws.remove(key);
    m_rpc(QStringLiteral("accounts.preview"), params, [this, key, number](const RpcResult &r) {
        if (number != m_previewAsked.value(key)) return;
        m_previewAskingAws.remove(key);
        if (r.ok) m_previews.insert(key, r.result.toObject());
        else m_previews.remove(key);
        bump();
    });
}

QVariantMap AccountController::view() const
{
    return {{"loaded", !m_data.isEmpty()}, {"error", m_error}, {"lines", accountLines(m_data)},
            {"account", m_data.toVariantMap()}, {"notes", names(m_data.value("notes"))}, {"askingAws", m_askingAws}};
}

QVariantMap AccountController::previewOf(const QString &repo, const QString &host) const
{
    const QJsonObject preview = m_previews.value(previewKey(repo, host));
    return {{"loaded", !preview.isEmpty()}, {"account", preview.toVariantMap()},
            {"askable", preview.value("aws").toObject().value("state").toString() == "not_asked"},
            {"asking", m_previewAskingAws.contains(previewKey(repo, host))}};
}

QVariantList AccountController::marks(const QVariantMap &account, const QVariantList &marks) const
{
    const QJsonObject a = QJsonObject::fromVariantMap(account);
    QVariantList out;
    auto add = [&](const char *key, const QString &kind, const QString &value, const QString &text) {
        QString name, colour;
        for (const QVariant &v : marks) {
            const QVariantMap m = v.toMap();
            if (kind.isEmpty() || value.isEmpty() || m.value("kind").toString() != kind || m.value("value").toString() != value) continue;
            name = shownText(m.value("name").toString());
            colour = m.value("colour").toString();
        }
        out << QVariantMap{{"key", QLatin1String(key)}, {"text", text}, {"name", name}, {"colour", colour}};
    };
    const QJsonObject aws = a.value("aws").toObject(), kube = a.value("kube").toObject(), github = a.value("github").toObject();
    if (!aws.isEmpty()) {
        const QString state = str(aws, "state");
        const QString text = state == "known" && !str(aws, "account").isEmpty() ? "AWS " + plain(aws, "account")
                           : state == "not_asked" ? QStringLiteral("AWS account not asked")
                           : state == "expired" ? QStringLiteral("AWS login expired") : "AWS account " + kNotKnown;
        add("aws", "aws_account", str(aws, "account"), text);
    }
    if (!kube.isEmpty()) add("kube", "kube_context", str(kube, "context"), "Kubernetes " + plain(kube, "context"));
    if (!github.isEmpty()) add("github", "github_login", str(github, "login"), "GitHub " + plain(github, "login"));
    const QString computer = plain(a, "computer");
    if (!computer.isEmpty() && computer != "this computer") add("computer", {}, {}, computer);
    return out;
}

// ---- log bundles ----------------------------------------------------------------------------------------

namespace {
bool finished(const QJsonObject &b) { return str(b, "state") == "ready" || str(b, "state") == "given_as_is"; }
bool working(const QJsonObject &b) { return str(b, "state") == "unpacking" || str(b, "state") == "counting"; }

QString leftOutReason(const QString &reason)
{
    static const QHash<QString, QString> words{{"leaves_folder", "would leave the folder"}, {"link", "a link"}, {"not_a_file", "not a file"},
                                               {"too_deep", "too deep"}, {"over_limit", "over a limit"},
                                               {"archive_inside", "an archive inside, not unpacked"}, {"unreadable", "could not be read"}};
    return words.value(reason, shownText(reason));
}

QVariantMap bundleRow(const QJsonObject &b)
{
    const QString state = str(b, "state");
    static const QHash<QString, QString> states{{"unpacking", "Unpacking"}, {"counting", "Counting"}, {"ready", "Ready"}, {"failed", "Failed"},
                                                {"cancelled", "Cancelled"}, {"given_as_is", "Given as it is"}};
    QString progress;
    if (working(b) && has(b, "done"))
        progress = number(b.value("done").toInt()) + (has(b, "total") ? " of about " + number(b.value("total").toInt()) : QString()) + " files";
    auto files = [](int n) { return n == 1 ? QStringLiteral("1 file") : number(n) + " files"; };
    QStringList folders, errors, largest, leftOut;
    for (const auto &v : b.value("folders").toArray()) {
        const QJsonObject f = v.toObject();
        folders << plain(f, "path") + " \u00b7 " + files(f.value("files").toInt()) + " \u00b7 " + size(f.value("bytes"));
    }
    for (const auto &v : b.value("errors").toArray()) {
        const QJsonObject f = v.toObject();
        errors << plain(f, "path") + " \u00b7 " + number(f.value("errors").toInt()) + " errors, " + number(f.value("warnings").toInt()) + " warnings";
    }
    for (const auto &v : b.value("largest").toArray()) largest << plain(v.toObject(), "path") + " \u00b7 " + size(v.toObject().value("bytes"));
    for (const auto &v : b.value("left_out").toArray()) {
        const QJsonObject l = v.toObject();
        const QStringList which = names(l.value("names"));
        leftOut << number(l.value("count").toInt()) + " left out, " + leftOutReason(str(l, "reason")) + (which.isEmpty() ? QString() : ": " + which.join(", "));
    }
    const QJsonObject counted = b.value("counted").toObject();
    QStringList notes = names(b.value("notes"));
    if (!b.contains("from")) notes.removeAll(QStringLiteral("No times were recognised in the files.")); // the span line says it
    return {{"id", str(b, "id")}, {"name", plain(b, "name")}, {"path", plain(b, "path")}, {"state", state},
            {"stateText", states.value(state, shownText(state))}, {"reason", plain(b, "reason")}, {"progress", progress},
            {"fraction", has(b, "done") && b.value("total").toInt() > 0 ? b.value("done").toDouble() / b.value("total").toDouble() : -1.0},
            {"summary", working(b) ? QString() : files(b.value("files").toInt()) + " \u00b7 " + size(b.value("bytes"))},
            {"span", b.contains("from") && b.contains("to") ? "Logs from " + when(time(b, "from")) + " to " + when(time(b, "to"))
                     : state == "ready" ? QStringLiteral("Times in the logs were not recognised.") : QString()},
            // Core sends `counted` only when not every file was: nothing found and not looked are two things.
            {"noErrors", state != "ready" || !errors.isEmpty() ? QString()
                         : counted.isEmpty() || counted.value("done") == counted.value("total") ? QStringLiteral("No error lines.")
                         : counted.value("done").toInt() == 0 ? QStringLiteral("Error lines were not counted.") : QString()},
            {"folders", folders}, {"errors", errors}, {"largest", largest}, {"leftOut", leftOut}, {"stopped", plain(b, "stopped")},
            {"counted", counted.isEmpty() || counted.value("done") == counted.value("total") ? QString()
                        : "Errors counted in " + number(counted.value("done").toInt()) + " of " + number(counted.value("total").toInt()) + " files"},
            {"notes", notes}, {"canCancel", working(b)}, {"canRemove", !working(b)}, {"canTell", finished(b)}};
}
}

BundlesController::BundlesController(RpcFunction rpc, AgentLookup session, std::function<bool(const QString &)> asking, QObject *parent)
    : ListInstrument(std::move(rpc), std::move(session), parent), m_asking(std::move(asking)) {}

bool BundlesController::isBundle(const QString &path)
{
    static const QRegularExpression name(QStringLiteral("\\.(zip|rar|tar|tgz|tbz|tbz2|txz|gz|bz2|xz|zst|7z|log)$|\\.log\\.[0-9]+$"), QRegularExpression::CaseInsensitiveOption);
    return name.match(path).hasMatch();
}

void BundlesController::showFor(const QString &agent, bool shown)
{
    const bool other = agent != m_agent;
    if (!other && shown == m_shown) return; // `bundle_changed` says what moves
    m_agent = agent;
    m_shown = shown;
    if (other) {
        m_problems.clear(); // said of what was looked at then
        rebuild();
    }
    reload();
}

void BundlesController::reload()
{
    if (!m_supported) return;
    const QString mine = m_shown ? m_agent : QString();
    // One still to be told of is looked up even when its panel is closed: its event may have been lost.
    QSet<QString> agents;
    for (const QString &agent : std::as_const(m_toTell)) agents.insert(agent);
    agents.insert(mine);
    agents.remove(QString());
    for (const QString &agent : std::as_const(agents)) read(agent);
}

void BundlesController::read(const QString &agent)
{
    const int sent = ++m_sequence;
    m_rpc(QStringLiteral("bundles.list"), {{"session_id", agent}}, [this, agent, sent](const RpcResult &r) {
        if (!r.ok) { fail(agent, r.errorMessage); return; }
        succeeded(agent, sent);
        QList<QJsonObject> list;
        for (const auto &v : r.result.toArray()) list << v.toObject();
        m_bundles.insert(agent, list);
        rebuild();
        // One that finished while the answer of its event was lost.
        const QStringList waiting = m_toTell.keys(agent);
        for (const QString &id : waiting) {
            const auto found = std::find_if(list.cbegin(), list.cend(), [&](const QJsonObject &b) { return str(b, "id") == id; });
            if (found != list.cend() && finished(*found)) tellAgent(agent, id);
            else if (found == list.cend() || !working(*found)) m_toTell.remove(id);
        }
    });
}

void BundlesController::took(const QString &agent, const QJsonObject &bundle)
{
    const QString id = str(bundle, "id");
    bool known = false;
    for (QJsonObject &b : m_bundles[agent])
        if (str(b, "id") == id) b = bundle, known = true;
    if (!known) m_bundles[agent] << bundle;
}

void BundlesController::bundleChanged(const QJsonObject &data)
{
    const QString agent = str(data, "session_id");
    const QJsonObject bundle = data.value("bundle").toObject();
    const QString id = str(bundle, "id");
    if (agent.isEmpty() || id.isEmpty()) return;
    took(agent, bundle);
    rebuild();
    if (!m_toTell.contains(id)) return;
    if (finished(bundle)) tellAgent(agent, id);
    else if (!working(bundle)) m_toTell.remove(id);
}

void BundlesController::fail(const QString &agent, const QString &problem)
{
    m_problems.insert(agent, shownText(problem));
    m_problemAt.insert(agent, ++m_sequence);
    rebuild();
}

/// A success takes away what was said before its request went, not what came while it was out.
void BundlesController::succeeded(const QString &agent, int sent)
{
    if (m_problemAt.value(agent) < sent) m_problems.remove(agent);
}

/// The answer of a request that gave a bundle. `bundle_changed` may have come first and then knows more.
void BundlesController::given(const QString &agent, const QJsonObject &bundle)
{
    const QString id = str(bundle, "id");
    bool known = false;
    QJsonObject now = bundle;
    for (const QJsonObject &b : m_bundles.value(agent))
        if (str(b, "id") == id) known = true, now = b;
    if (!known) took(agent, bundle);
    if (finished(now)) tellAgent(agent, id);
    else if (working(now)) m_toTell.insert(id, agent);
    rebuild();
}

void BundlesController::add(const QString &agent, const QString &path, bool onHost)
{
    if (!m_supported || agent.isEmpty() || path.trimmed().isEmpty()) return;
    QJsonObject params{{"session_id", agent}, {"path", path}};
    if (onHost) params.insert("on_host", true);
    m_problems.remove(agent);
    rebuild();
    const int sent = ++m_sequence;
    m_rpc(QStringLiteral("bundles.add"), params, [this, agent, sent](const RpcResult &r) {
        if (!r.ok) {
            const QString file = r.errorData.toObject().value("path").toString();
            fail(agent, file.isEmpty() ? r.errorMessage : file.section('/', -1) + ": " + r.errorMessage);
            return;
        }
        succeeded(agent, sent);
        given(agent, r.result.toObject());
    });
}

void BundlesController::fromTicket(const QString &agent, const QString &item, const QString &attachment)
{
    if (!m_supported || agent.isEmpty()) return;
    m_problems.remove(agent);
    const int sent = ++m_sequence;
    m_rpc(QStringLiteral("bundles.from_ticket"), {{"session_id", agent}, {"item_id", item}, {"attachment_id", attachment}},
          [this, agent, sent](const RpcResult &r) {
        if (!r.ok) { fail(agent, r.errorMessage); return; }
        succeeded(agent, sent);
        given(agent, r.result.toObject());
    });
}

void BundlesController::change(const char *method, const QString &id)
{
    const QString agent = m_agent;
    m_toTell.remove(id);
    const int sent = ++m_sequence;
    m_rpc(QLatin1String(method), {{"session_id", agent}, {"id", id}}, [this, agent, sent](const RpcResult &r) {
        if (!r.ok) { fail(agent, r.errorMessage); return; }
        succeeded(agent, sent);
        QList<QJsonObject> list;
        for (const auto &v : r.result.toArray()) list << v.toObject();
        m_bundles.insert(agent, list);
        rebuild();
    });
}

void BundlesController::copyPath(const QString &id) const { toClipboard(item(id).value("path").toString()); }

void BundlesController::tell(const QString &id) { tellAgent(m_agent, id); }

void BundlesController::tellAgent(const QString &agent, const QString &id)
{
    m_toTell.remove(id);
    const quint64 terminal = m_terminals ? m_terminals->typable(agent) : 0;
    if (!terminal) {
        m_problems.insert(agent, QStringLiteral("The agent was not told: it has no terminal to type into."));
        rebuild();
        return;
    }
    // Nothing goes into a line the owner has not sent.
    const TerminalUse use = m_terminals->use(agent);
    if (use.inputAt.isValid() && !use.lastWasReturn) {
        m_problems.insert(agent, QuestionsController::lineStandsText());
        rebuild();
        return;
    }
    const quint64 seen = use.inputs;
    m_rpc(QStringLiteral("bundles.told"), {{"session_id", agent}, {"id", id}}, [this, agent, terminal, seen](const RpcResult &r) {
        if (!r.ok) m_problems.insert(agent, shownText(r.errorMessage));
        else if (m_terminals->typable(agent) != terminal) m_problems.insert(agent, QStringLiteral("The terminal changed: nothing was pasted."));
        else if (m_asking(agent)) m_problems.insert(agent, QStringLiteral("The agent was not told: answer its question first."));
        else if (m_terminals->use(agent).inputs != seen) m_problems.insert(agent, QuestionsController::lineStandsText());
        else {
            // Only pastes: nothing here presses a key.
            for (const auto &step : r.result.toObject().value("type").toArray()) {
                const QString text = step.toObject().value("paste").toString();
                if (!text.isEmpty()) m_terminals->type(agent, pasteInput(text));
            }
            m_problems.remove(agent);
        }
        rebuild();
    });
}

void BundlesController::rebuild()
{
    QList<QVariantMap> out;
    const auto s = m_session(m_agent);
    for (const QJsonObject &b : m_bundles.value(m_agent)) {
        QVariantMap row = bundleRow(b);
        const QString folder = s && !s->path.isEmpty() ? readablePath(s->path, str(b, "path")) : QString();
        for (const auto &[from, to] : {std::pair{"errors", "errorReads"}, std::pair{"largest", "largestReads"}}) {
            QStringList reads;
            for (const auto &v : b.value(QLatin1String(from)).toArray())
                reads << (folder.isEmpty() ? QString() : readablePath(folder, str(v.toObject(), "path")));
            row.insert(QLatin1String(to), reads);
        }
        out << row;
    }
    m_view = {{"agent", m_agent}, {"empty", out.isEmpty()}, {"problem", m_problems.value(m_agent)},
              {"host", s && !s->host.isEmpty() && s->host != "local" ? shownText(s->host) : QString()}};
    show(out);
    bump();
}

} // namespace sy

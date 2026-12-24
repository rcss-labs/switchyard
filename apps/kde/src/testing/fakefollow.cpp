// pulls.* and search.* of the fake daemon (docs/api.md "Pull requests", "Search old work"). Invented data only.
#include "testing/fakedaemon.h"

#include <QJsonArray>
#include <QJsonDocument>

using namespace sy;

namespace {
QJsonArray spans(const QString &text, const QStringList &words)
{
    QJsonArray out;
    qsizetype from = 0;
    while (from < text.size()) {
        qsizetype at = -1, length = 0;
        for (const QString &word : words) {
            const qsizetype found = text.indexOf(word, from, Qt::CaseInsensitive);
            if (found >= 0 && (at < 0 || found < at)) { at = found; length = word.size(); }
        }
        if (at < 0) break;
        if (at > from) out << QJsonObject{{"text", text.mid(from, at - from)}};
        out << QJsonObject{{"text", text.mid(at, length)}, {"mark", true}};
        from = at + length;
    }
    if (from < text.size()) out << QJsonObject{{"text", text.mid(from)}};
    return out;
}
const char *const kPullView = R"json({
"url":"https://github.com/example/shop-api/pull/415","repo":"example/shop-api","number":415,"title":"Send large files in parts",
"state":"open","branch":"fix/agent-image","base_branch":"main","head_sha":"a1b2c3d4","from_fork":false,"merge_state":"blocked",
"merge_methods":["squash","merge"],"fetched_at":"2026-12-23T10:00:00Z",
"checks":[
 {"id":"c1","name":"Lint","state":"failed","duration_seconds":41,"url":"https://ci.example.com/job/1","has_log":true},
 {"id":"c2","name":"Unit tests","state":"passed","duration_seconds":130},
 {"id":"c3","name":"Browser tests","state":"running"}],
"threads":[{"id":"t1","path":"src/upload.rs","line":43,"url":"https://github.com/example/shop-api/pull/415#discussion_r1",
 "comments":[{"author":"dana-levi","body":"Send a part again when it fails. Three tries are enough.","at":"2026-12-23T09:45:00Z"}]}]})json";
} // namespace

QJsonObject FakeDaemon::pullView(const QString &id) const
{
    QJsonObject out{{"session_id", id}};
    if (pulls.contains(id)) out.insert("pull", pulls.value(id));
    if (pullProblems.contains(id)) out.insert("problem", pullProblems.value(id));
    return out;
}

void FakeDaemon::pushPull(const QString &id)
{
    m_server.pushEvent({{"type", "pull_request_changed"}, {"data", pullView(id)}});
}

void FakeDaemon::seedPulls()
{
    pulls["s3"] = QJsonDocument::fromJson(kPullView).object();
    sessions["s3"].prUrl = pulls["s3"].value("url").toString();
    sessions["s3"].pullNeedsYou = true;
    checkLogs["c1"] = "Compiling shop-api v0.4.0\nerror: unused variable: `total`\n  --> src/upload.rs:44:9\nError: Process completed with exit code 101.";
}

void FakeDaemon::seedSearch()
{
    auto conversation = [this](const QString &key, const QString &agent, const QString &title, const QString &project, const QString &at,
                               const QList<QPair<QString, QString>> &messages) {
        Conversation c;
        c.key = key; c.agent = agent; c.title = title; c.project = project; c.folder = "/home/sam/IdeaProjects/" + project; c.at = at;
        for (const auto &[kind, text] : messages) c.messages << QPair<QString, QString>{kind, text};
        conversations << c;
    };
    conversation("k1", "codex", "Timeouts behind the proxy", "infra", "2026-12-20T09:00:00Z",
                 {{"owner", "The multipart upload times out behind nginx."}, {"agent", "proxy_read_timeout is 60 s. I raised it to 300 s."}});
    conversations.last().gone = true;
    conversation("k2", "claude", QString::fromUtf8("תיקון העלאת קבצים"), "shop-web", "2026-12-14T09:00:00Z",
                 {{"owner", QString::fromUtf8("העלאת קבצים גדולים נכשלת בדפדפן. תקן את ה-multipart.")},
                  {"agent", QString::fromUtf8("תיקנתי את multipart: כל חלק נשלח שוב אחרי כישלון.")}});
    conversation("k3", "claude", "Send large files in parts", "shop-api", "2026-11-12T09:00:00Z",
                 {{"owner", "Uploads over 100 MB fail. Send large files in parts."}, {"agent", "I will use multipart upload with parts of 8 MB."},
                  {"command", "cargo test -p shop-api upload"}, {"agent", "A part that fails is sent again. The multipart upload is aborted after the third."},
                  {"owner", "Good. Also write it in the README."}, {"agent", "Done: the README says how multipart upload is retried."}});
}

void FakeDaemon::installFollow()
{
    auto &s = m_server;
    s.setHandler("pulls.get", [this](const QJsonObject &p) {
        ++pullGets;
        if (pullGetDeferred) return FakeReply::defer();
        if (!pullGetFails.isEmpty()) return FakeReply::error(error_code::ConnectorRefused, pullGetFails);
        return FakeReply::ok(pullView(p.value("id").toString()));
    });
    s.setHandler("pulls.set_url", [this](const QJsonObject &p) {
        const QString id = p.value("id").toString(), url = p.value("url").toString();
        pullCalls << p;
        if (url.isEmpty()) {
            pulls.remove(id);
            if (sessions.contains(id)) {
                Session x = sessions.value(id);
                x.prUrl.clear();
                x.pullNeedsYou = false;
                pushSession(x);
            }
        }
        else if (!url.startsWith("https://github.com/") || !url.contains("/pull/")) return FakeReply::error(error_code::InvalidParams, "not a pull request");
        else {
            QJsonObject pull = QJsonDocument::fromJson(kPullView).object();
            pull.insert("url", url);
            pulls[id] = pull;
            if (sessions.contains(id)) {
                Session x = sessions.value(id);
                x.prUrl = url;
                pushSession(x);
            }
        }
        return FakeReply::ok(pullView(id));
    });
    s.setHandler("pulls.log", [this](const QJsonObject &p) {
        const QString check = p.value("check_id").toString();
        if (!checkLogs.contains(check)) return FakeReply::error(error_code::ConnectorRefused, "The token may not read logs.");
        return FakeReply::ok(QJsonObject{{"check_id", check}, {"step", "cargo clippy"}, {"text", checkLogs.value(check)}, {"truncated", true}});
    });
    s.setHandler("pulls.send", [this](const QJsonObject &p) {
        pullSends << p;
        const Session x = sessions.value(p.value("id").toString());
        const bool ended = x.state == SessionState::Done || x.state == SessionState::Failed || x.state == SessionState::Review;
        const QJsonArray steps{QJsonObject{{"paste", "Lint failed:\nunused variable"}}, QJsonObject{{"key", "enter"}}};
        return FakeReply::ok(QJsonObject{{"text", "Lint failed"}, {"type", ended ? QJsonArray() : steps}, {"continued", ended}});
    });
    auto change = [this](const QJsonObject &p, const QString &state) {
        pullCalls << p;
        const QString id = p.value("id").toString();
        if (pullLosesAnswer) {
            pullProblems[id] = "No answer arrived from GitHub. Look at the pull request before trying again.";
        } else {
            QJsonObject pull = pulls.value(id);
            pull.insert("state", state);
            pull.insert("fetched_at", "2026-12-23T11:00:00Z");
            pull.remove("merge_state");
            pulls[id] = pull;
        }
        return FakeReply::ok(pullView(id));
    };
    s.setHandler("pulls.ready", [change](const QJsonObject &p) { return change(p, "open"); });
    s.setHandler("pulls.merge", [change](const QJsonObject &p) { return change(p, "merged"); });

    auto status = [this] {
        return QJsonObject{{"indexing", indexing}, {"files_done", indexing ? 120 : 480}, {"files_total", 480}, {"bytes_done", indexing ? 30000000 : 128000000},
                           {"bytes_total", 128000000}, {"conversations", int(conversations.size())}, {"index_bytes", 40960},
                           {"projects", QJsonArray{"infra", "shop-api", "shop-web"}}};
    };
    s.setHandler("search.status", [status](const QJsonObject &) { return FakeReply::ok(status()); });
    s.setHandler("search.rebuild", [this, status](const QJsonObject &) { ++rebuilds; return FakeReply::ok(status()); });
    s.setHandler("search.query", [this](const QJsonObject &p) {
        searches << p;
        if (searchDeferred) return FakeReply::defer();
        return FakeReply::ok(searchResults(p));
    });
    s.setHandler("search.conversation", [this](const QJsonObject &p) {
        conversationCalls << p;
        if (conversationDeferred) return FakeReply::defer();
        for (const Conversation &c : std::as_const(conversations)) {
            if (c.key != p.value("key").toString()) continue;
            const QStringList words = p.value("words").toString().split(' ', Qt::SkipEmptyParts);
            const bool output = p.value("in_output").toBool();
            QJsonArray matches, messages;
            const int total = int(c.messages.size()), count = p.value("count").toInt(100);
            for (int n = 0; n < total; ++n)
                for (const QString &w : words)
                    if (c.messages[n].second.contains(w, Qt::CaseInsensitive) && (output || c.messages[n].first != "output")) { matches << n; break; }
            int from = p.contains("from") ? p.value("from").toInt() : std::max(0, p.value("around").toInt() - count / 2);
            from = std::clamp(from, 0, std::max(0, total - 1));
            const int to = std::min(total, from + count);
            for (int n = from; n < to; ++n)
                messages << QJsonObject{{"n", n}, {"kind", c.messages[n].first}, {"text", spans(c.messages[n].second, words)}, {"cut", false}};
            QJsonObject view{{"key", c.key}, {"agent", c.agent}, {"title", c.title}, {"project", c.project}, {"folder", c.folder},
                             {"gone", c.gone}, {"folder_exists", c.folderExists}, {"matches", matches}, {"messages", messages},
                             {"earlier", from > 0}, {"later", to < total}};
            if (!c.sessionId.isEmpty()) view.insert("session_id", c.sessionId);
            return FakeReply::ok(view);
        }
        return FakeReply::error(error_code::NotFound, "unknown conversation");
    });
    s.setHandler("search.continue", [this](const QJsonObject &p) {
        continues << p;
        for (Conversation &c : conversations) {
            if (c.key != p.value("key").toString()) continue;
            if (continueRefused) {
                c.sessionId = "s3";
                return FakeReply::error(error_code::Conflict, "An agent has this conversation.");
            }
            Session n;
            n.id = QStringLiteral("s%1").arg(m_nextId++);
            n.name = c.title;
            n.state = SessionState::Preparing;
            n.workspaceKind = WorkspaceKind::Folder;
            n.path = p.value("folder").toString(c.folder);
            n.createdAt = QDateTime::currentDateTimeUtc();
            sessions.insert(n.id, n);
            return FakeReply::ok(n.toJson());
        }
        return FakeReply::error(error_code::NotFound, "unknown conversation");
    });
}

QJsonObject FakeDaemon::searchResults(const QJsonObject &p) const
{
    const QStringList words = p.value("words").toString().split(' ', Qt::SkipEmptyParts);
    QJsonArray hits;
    for (const Conversation &c : conversations) {
        if (p.contains("project") && c.project != p.value("project").toString()) continue;
        if (p.contains("agent") && c.agent != p.value("agent").toString()) continue;
        QJsonArray lines;
        int first = -1;
        bool all = true;
        for (const QString &w : words) {
            bool found = false;
            for (int n = 0; n < c.messages.size(); ++n)
                if (c.messages[n].second.contains(w, Qt::CaseInsensitive)) {
                    found = true;
                    if (first < 0 || n < first) first = n;
                    break;
                }
            all = all && found;
        }
        if (!all || first < 0) continue;
        for (int n = first; n < c.messages.size() && lines.size() < 2; ++n) lines << spans(c.messages[n].second, words);
        QJsonObject hit{{"key", c.key}, {"agent", c.agent}, {"host", "local"}, {"title", c.title}, {"project", c.project}, {"folder", c.folder},
                        {"at", c.at}, {"message", first}, {"lines", lines}, {"gone", c.gone}, {"folder_exists", c.folderExists}};
        if (!c.sessionId.isEmpty()) hit.insert("session_id", c.sessionId);
        hits << hit;
    }
    return {{"hits", hits}, {"more", moreHits}, {"not_searched", QJsonArray{"build-mini"}},
            {"status", QJsonObject{{"indexing", indexing}, {"conversations", int(conversations.size())}, {"index_bytes", 40960},
                                   {"files_done", 480}, {"files_total", 480}, {"bytes_done", 1}, {"bytes_total", 1}}}};
}

#include "wire.h"

#include <QSet>

namespace sy {

namespace {
/// A list of non-empty strings; a missing, null or malformed field and non-string entries are dropped.
QStringList stringList(const QJsonObject &o, const char *key)
{
    QStringList out;
    for (const auto &v : o.value(QLatin1String(key)).toArray())
        if (v.isString() && !v.toString().trimmed().isEmpty()) out << v.toString();
    return out;
}
QString str(const QJsonObject &o, const char *key) { return o.value(QLatin1String(key)).toString(); }
bool flag(const QJsonObject &o, const char *key, bool fallback = false)
{
    const auto v = o.value(QLatin1String(key));
    return v.isBool() ? v.toBool() : fallback;
}
QStringList strings(const QJsonObject &o, const char *key)
{
    QStringList out;
    const auto array = o.value(QLatin1String(key)).toArray();
    for (const auto &v : array) out << v.toString();
    return out;
}
QJsonArray toArray(const QStringList &list)
{
    QJsonArray a;
    for (const auto &s : list) a.append(s);
    return a;
}
/// u64 values arrive as JSON numbers; QJsonValue keeps doubles, exact up to 2^53, plenty for token counts.
quint64 u64(const QJsonObject &o, const char *key, quint64 fallback = 0)
{
    const auto v = o.value(QLatin1String(key));
    return v.isDouble() ? quint64(v.toDouble()) : fallback;
}
void putIf(QJsonObject &o, const char *key, const QString &value)
{
    if (!value.isEmpty()) o.insert(QLatin1String(key), value);
}
void putTime(QJsonObject &o, const char *key, const QDateTime &t)
{
    if (t.isValid()) o.insert(QLatin1String(key), formatTime(t));
}
} // namespace

QDateTime parseTime(const QJsonValue &v)
{
    auto t = QDateTime::fromString(v.toString(), Qt::ISODateWithMs);
    if (!t.isValid()) t = QDateTime::fromString(v.toString(), Qt::ISODate);
    return t.isValid() ? t.toUTC() : QDateTime();
}
QString formatTime(const QDateTime &t) { return t.toUTC().toString(Qt::ISODateWithMs); }

TokenUsage TokenUsage::fromJson(const QJsonObject &o)
{
    TokenUsage u;
    u.inputTokens = u64(o, "input_tokens");
    u.outputTokens = u64(o, "output_tokens");
    u.cacheReadTokens = u64(o, "cache_read_tokens");
    u.cacheWriteTokens = u64(o, "cache_write_tokens");
    u.estimatedCostUsd = o.value("estimated_cost_usd").toDouble();
    u.unpricedModels = strings(o, "unpriced_models");
    return u;
}
QJsonObject TokenUsage::toJson() const
{
    QJsonObject o{{"input_tokens", double(inputTokens)}, {"output_tokens", double(outputTokens)},
                  {"cache_read_tokens", double(cacheReadTokens)}, {"cache_write_tokens", double(cacheWriteTokens)},
                  {"estimated_cost_usd", estimatedCostUsd}};
    if (!unpricedModels.isEmpty()) o.insert("unpriced_models", toArray(unpricedModels));
    return o;
}

std::optional<SourceItem> SourceItem::fromJson(const QJsonObject &o)
{
    if (str(o, "id").isEmpty()) return std::nullopt;
    SourceItem s;
    s.id = str(o, "id");
    s.source = enumField(o, "source", SourceKind::Jira);
    s.externalId = str(o, "external_id");
    s.url = str(o, "url");
    s.title = str(o, "title");
    s.body = str(o, "body");
    s.status = str(o, "status");
    s.seen = flag(o, "seen");
    s.dismissed = flag(o, "dismissed");
    s.changes = strings(o, "changes");
    s.sessionId = str(o, "session_id");
    s.updatedAt = parseTime(o.value("updated_at"));
    s.detail = o.value("detail").toObject();
    return s;
}
QJsonObject SourceItem::toJson() const
{
    QJsonObject o{{"id", id}, {"source", toWire(source)}, {"external_id", externalId}, {"url", url},
                  {"title", title}, {"body", body}, {"status", status}, {"seen", seen}, {"dismissed", dismissed},
                  {"changes", toArray(changes)}};
    o.insert("session_id", sessionId.isEmpty() ? QJsonValue(QJsonValue::Null) : QJsonValue(sessionId));
    putTime(o, "updated_at", updatedAt);
    if (!detail.isEmpty()) o.insert("detail", detail);
    return o;
}

bool unusedForDays(const Session &session, const QDateTime &now)
{
    const QDateTime used = session.lastEventAt.isValid() ? qMax(session.lastEventAt, session.createdAt) : session.createdAt;
    return used.isValid() && used.msecsTo(now) > 3 * 24 * 3600 * 1000LL;
}

std::optional<Question> Question::fromJson(const QJsonObject &o)
{
    if (str(o, "id").isEmpty() || str(o, "kind").isEmpty()) return std::nullopt;
    Question q;
    q.id = str(o, "id");
    q.kind = str(o, "kind");
    q.title = str(o, "title");
    q.text = str(o, "text");
    q.detail = str(o, "detail");
    q.from = str(o, "from");
    q.dialog = str(o, "dialog");
    q.dialogCommand = str(o, "dialog_command");
    q.yesNo = flag(o, "yes_no");
    q.incomplete = flag(o, "incomplete");
    q.brief = flag(o, "brief");
    for (const auto &v : o.value("questions").toArray()) {
        const QJsonObject c = v.toObject();
        ChoiceQuestion choice{str(c, "question"), str(c, "header"), flag(c, "multi"), {}};
        for (const auto &option : c.value("options").toArray())
            choice.options << QuestionOption{str(option.toObject(), "label"), str(option.toObject(), "description")};
        q.questions << choice;
    }
    q.position = o.value("position").toInt(1);
    q.count = o.value("count").toInt(1);
    q.askedAt = parseTime(o.value("asked_at"));
    return q;
}
QJsonObject Question::toJson() const
{
    QJsonObject o{{"id", id}, {"kind", kind}, {"title", title}, {"text", text}, {"yes_no", yesNo}, {"position", position}, {"count", count}};
    putIf(o, "detail", detail);
    putIf(o, "from", from);
    putIf(o, "dialog", dialog);
    putIf(o, "dialog_command", dialogCommand);
    if (incomplete) o.insert("incomplete", true);
    if (brief) o.insert("brief", true);
    putTime(o, "asked_at", askedAt);
    QJsonArray all;
    for (const auto &c : questions) {
        QJsonArray options;
        for (const auto &option : c.options) options << QJsonObject{{"label", option.label}, {"description", option.description}};
        all << QJsonObject{{"question", c.question}, {"header", c.header}, {"multi", c.multi}, {"options", options}};
    }
    if (!all.isEmpty()) o.insert("questions", all);
    return o;
}

RunProgress RunProgress::fromJson(const QJsonObject &o)
{
    RunProgress p;
    p.workingSince = QDateTime::fromString(o.value("working_since").toString(), Qt::ISODateWithMs);
    p.activityAt = QDateTime::fromString(o.value("activity_at").toString(), Qt::ISODateWithMs);
    p.done = o.value("done").toInt();
    p.total = o.value("total").toInt();
    p.current = o.value("current").toString();
    p.activity = o.value("activity").toString();
    p.hasList = o.value("has_list").toBool();
    return p;
}

QJsonObject RunProgress::toJson() const
{
    QJsonObject o{{"done", done}, {"total", total}, {"has_list", hasList}};
    if (workingSince.isValid()) o.insert("working_since", workingSince.toString(Qt::ISODateWithMs));
    if (activityAt.isValid()) o.insert("activity_at", activityAt.toString(Qt::ISODateWithMs));
    if (!current.isEmpty()) o.insert("current", current);
    if (!activity.isEmpty()) o.insert("activity", activity);
    return o;
}

EngineTab EngineTab::fromJson(const QJsonObject &o)
{
    EngineTab tab;
    tab.agent = enumField(o, "agent", AgentKind::Claude);
    tab.conversationId = str(o, "conversation_id");
    tab.earlierConversations = stringList(o, "earlier_conversations");
    tab.agentStarted = flag(o, "agent_started", false);
    if (const QDateTime at = parseTime(o.value("paused_at")); at.isValid()) tab.pausedAt = at;
    if (const QDateTime at = parseTime(o.value("limit_resets_at")); at.isValid()) tab.limitResetsAt = at;
    tab.byItself = flag(o, "by_itself", false);
    return tab;
}

QJsonObject EngineTab::toJson() const
{
    QJsonObject o{{"agent", toWire(agent)}};
    putIf(o, "conversation_id", conversationId);
    if (!earlierConversations.isEmpty()) o.insert("earlier_conversations", QJsonArray::fromStringList(earlierConversations));
    if (agentStarted) o.insert("agent_started", true);
    if (pausedAt) o.insert("paused_at", formatTime(*pausedAt));
    if (limitResetsAt) o.insert("limit_resets_at", formatTime(*limitResetsAt));
    if (byItself) o.insert("by_itself", true);
    return o;
}

std::optional<Switching> Switching::fromJson(const QJsonObject &o)
{
    const auto to = fromWire<AgentKind>(str(o, "to"));
    const auto phase = fromWire<SwitchPhase>(str(o, "phase"));
    if (!to || !phase) return std::nullopt;
    Switching s;
    s.to = *to;
    s.phase = *phase;
    s.gaps = stringList(o, "gaps");
    s.byItself = flag(o, "by_itself", false);
    return s;
}

QJsonObject Switching::toJson() const
{
    QJsonObject o{{"to", toWire(to)}, {"phase", toWire(phase)}};
    if (!gaps.isEmpty()) o.insert("gaps", QJsonArray::fromStringList(gaps));
    if (byItself) o.insert("by_itself", true);
    return o;
}

EngineChoice EngineChoice::fromJson(const QJsonObject &o)
{
    EngineChoice choice;
    choice.agent = enumField(o, "agent", AgentKind::Claude);
    choice.used = flag(o, "use", false);
    return choice;
}

QJsonObject EngineChoice::toJson() const { return QJsonObject{{"agent", toWire(agent)}, {"use", used}}; }

OnLimit::OnLimit()
    : order{EngineChoice{AgentKind::Claude, true}, EngineChoice{AgentKind::Codex, true}, EngineChoice{AgentKind::Opencode, true}} {}

OnLimit OnLimit::fromJson(const QJsonObject &o)
{
    OnLimit limit;
    limit.on = flag(o, "on", false);
    if (o.value("order").isArray()) {
        limit.order.clear();
        // An engine this app does not know keeps its place: the order is stored whole.
        for (const auto &value : o.value("order").toArray()) limit.order << EngineChoice::fromJson(value.toObject());
    }
    return limit;
}

QJsonObject OnLimit::toJson() const
{
    QJsonArray choices;
    for (const EngineChoice &choice : order) choices.append(choice.toJson());
    return QJsonObject{{"on", on}, {"order", choices}};
}

SwitchOption SwitchOption::fromJson(const QJsonObject &o)
{
    SwitchOption option;
    option.agent = enumField(o, "agent", AgentKind::Claude);
    option.available = flag(o, "available", false);
    option.reason = str(o, "reason");
    option.warning = str(o, "warning");
    option.hasTab = flag(o, "has_tab", false);
    option.limitReached = flag(o, "limit_reached", false);
    if (const QDateTime at = parseTime(o.value("resets_at")); at.isValid()) option.resetsAt = at;
    return option;
}

Circles Circles::fromJson(const QJsonObject &o)
{
    Circles c;
    c.since = QDateTime::fromString(o.value("since").toString(), Qt::ISODateWithMs);
    c.kind = o.value("kind").toString();
    c.sample = o.value("sample").toString();
    c.command = o.value("command").toString();
    c.tries = o.value("tries").toInt();
    c.calls = o.value("calls").toInt();
    c.changedAfterTry = o.value("changed_after_try").toInt();
    return c;
}

QJsonObject Circles::toJson() const
{
    QJsonObject o{{"since", since.toString(Qt::ISODateWithMs)}, {"kind", kind}, {"tries", tries}};
    if (calls) o.insert("calls", calls);
    if (changedAfterTry) o.insert("changed_after_try", changedAfterTry);
    if (!sample.isEmpty()) o.insert("sample", sample);
    if (!command.isEmpty()) o.insert("command", command);
    return o;
}

LimitStop LimitStop::fromJson(const QJsonObject &o)
{
    return {o.value("agent").toString(), o.value("window").toString(),
            QDateTime::fromString(o.value("resets_at").toString(), Qt::ISODateWithMs), o.value("continued").toInt()};
}

QJsonObject LimitStop::toJson() const
{
    QJsonObject o{{"agent", agent}, {"continued", continued}};
    if (!window.isEmpty()) o.insert("window", window);
    if (resetsAt.isValid()) o.insert("resets_at", resetsAt.toString(Qt::ISODateWithMs));
    return o;
}

std::optional<Session> Session::fromJson(const QJsonObject &o)
{
    if (str(o, "id").isEmpty()) return std::nullopt;
    Session s;
    s.id = str(o, "id");
    s.name = str(o, "name");
    s.sourceItemId = str(o, "source_item_id");
    s.agent = enumField(o, "agent", AgentKind::Claude);
    s.host = str(o, "host");
    s.workspaceKind = enumField(o, "workspace_kind", WorkspaceKind::Scratch);
    s.path = str(o, "path");
    s.repoPath = str(o, "repo_path");
    s.branch = str(o, "branch");
    s.baseBranch = str(o, "base_branch");
    s.graduatedTo = str(o, "graduated_to");
    s.state = enumField(o, "state", SessionState::Running);
    s.waitingReason = fromWire<WaitingReason>(str(o, "waiting_reason"));
    s.prUrl = str(o, "pr_url");
    s.pullNeedsYou = flag(o, "pull_needs_you", false);
    if (const auto progress = o.value("progress"); progress.isObject()) s.progress = RunProgress::fromJson(progress.toObject());
    if (const auto circles = o.value("circles"); circles.isObject()) s.circles = Circles::fromJson(circles.toObject());
    s.circlesQuiet = o.value("circles_quiet").toBool();
    s.collisions = o.value("collisions").toInt();
    if (const auto stop = o.value("limit_stop"); stop.isObject()) s.limitStop = LimitStop::fromJson(stop.toObject());
    for (const auto &value : o.value("engines").toArray())
        if (value.isObject() && !str(value.toObject(), "agent").isEmpty()) s.engines << EngineTab::fromJson(value.toObject());
    if (const auto sw = o.value("switching"); sw.isObject()) s.switching = Switching::fromJson(sw.toObject());
    if (const auto limit = o.value("on_limit"); limit.isObject()) s.onLimit = OnLimit::fromJson(limit.toObject());
    s.createdAt = parseTime(o.value("created_at"));
    s.endedAt = parseTime(o.value("ended_at"));
    s.usage = TokenUsage::fromJson(o.value("usage").toObject());
    s.failureReason = str(o, "failure_reason");
    s.terminal = enumField(o, "terminal", TerminalStatus::None);
    const auto interruption = o.value("interruption").toObject();
    if (!str(interruption, "cause").isEmpty())
        s.interruption = Interruption{str(interruption, "cause"), flag(interruption, "was_working", false), parseTime(interruption.value("at"))};
    s.lastMessage = str(o, "last_message");
    s.lastEventAt = parseTime(o.value("last_event_at"));
    s.otherAgents = stringList(o, "other_agents");
    if (const auto by = o.value("opened_by"); by.isObject()) s.openedBy = OpenedBy{str(by.toObject(), "agent"), str(by.toObject(), "host")};
    if (const auto r = o.value("routine"); r.isObject())
        s.routine = SessionRoutine{str(r.toObject(), "id"), str(r.toObject(), "name"), str(r.toObject(), "run_id")};
    s.pinned = flag(o, "pinned", false);
    s.copyRemovedAt = parseTime(o.value("copy_removed_at"));
    if (const auto q = o.value("question"); q.isObject()) s.question = Question::fromJson(q.toObject());
    if (o.value("files").isObject()) s.files = o.value("files").toObject();
    if (o.value("account").isObject()) s.account = o.value("account").toObject();
    s.running = o.value("running").toInt();
    return s;
}
QJsonObject Session::toJson() const
{
    QJsonObject o{{"id", id}, {"name", name}, {"agent", toWire(agent)}, {"host", host},
                  {"workspace_kind", toWire(workspaceKind)}, {"path", path},
                  {"state", toWire(state)},
                  {"usage", usage.toJson()}};
    putIf(o, "source_item_id", sourceItemId);
    putIf(o, "repo_path", repoPath);
    putIf(o, "branch", branch);
    putIf(o, "base_branch", baseBranch);
    putIf(o, "graduated_to", graduatedTo);
    putIf(o, "pr_url", prUrl);
    if (pullNeedsYou) o.insert("pull_needs_you", true);
    if (progress) o.insert("progress", progress->toJson());
    if (circles) o.insert("circles", circles->toJson());
    if (circlesQuiet) o.insert("circles_quiet", true);
    if (collisions) o.insert("collisions", collisions);
    if (limitStop) o.insert("limit_stop", limitStop->toJson());
    if (!engines.isEmpty()) {
        QJsonArray tabs;
        for (const EngineTab &tab : engines) tabs.append(tab.toJson());
        o.insert("engines", tabs);
    }
    if (switching) o.insert("switching", switching->toJson());
    if (onLimit) o.insert("on_limit", onLimit->toJson());
    if (waitingReason) o.insert("waiting_reason", toWire(*waitingReason));
    putTime(o, "created_at", createdAt);
    putTime(o, "ended_at", endedAt);
    putIf(o, "failure_reason", failureReason);
    if (terminal != TerminalStatus::None) o.insert("terminal", toWire(terminal));
    if (interruption) o.insert("interruption", QJsonObject{{"cause", interruption->cause}, {"was_working", interruption->wasWorking}, {"at", formatTime(interruption->at)}});
    putIf(o, "last_message", lastMessage);
    putTime(o, "last_event_at", lastEventAt);
    if (!otherAgents.isEmpty()) o.insert("other_agents", QJsonArray::fromStringList(otherAgents));
    if (openedBy) {
        QJsonObject by{{"host", openedBy->host}};
        if (!openedBy->agent.isEmpty()) by.insert("agent", openedBy->agent);
        o.insert("opened_by", by);
    }
    if (routine) o.insert("routine", QJsonObject{{"id", routine->id}, {"name", routine->name}, {"run_id", routine->runId}});
    if (question) o.insert("question", question->toJson());
    if (pinned) o.insert("pinned", true);
    if (files) o.insert("files", *files);
    if (running) o.insert("running", running);
    if (account) o.insert("account", *account);
    if (copyRemovedAt.isValid()) o.insert("copy_removed_at", formatTime(copyRemovedAt));
    return o;
}

std::optional<CredentialBinding> CredentialBinding::fromJson(const QJsonObject &o)
{
    if (str(o, "name").isEmpty()) return std::nullopt;
    CredentialBinding c;
    c.name = str(o, "name");
    c.kind = str(o, "kind");
    c.reference = str(o, "reference");
    c.ttlSeconds = quint32(u64(o, "ttl_seconds", 900));
    c.envVar = str(o, "env_var");
    c.awsSourceProfile = str(o, "aws_source_profile");
    c.awsRegion = str(o, "aws_region");
    return c;
}
QJsonObject CredentialBinding::toJson() const
{
    QJsonObject o{{"name", name}, {"kind", kind}, {"reference", reference}, {"ttl_seconds", double(ttlSeconds)}};
    putIf(o, "env_var", envVar);
    putIf(o, "aws_source_profile", awsSourceProfile);
    putIf(o, "aws_region", awsRegion);
    return o;
}

std::optional<Host> Host::fromJson(const QJsonObject &o)
{
    if (str(o, "name").isEmpty()) return std::nullopt;
    Host h;
    h.name = str(o, "name");
    h.sshTarget = str(o, "ssh_target");
    h.daemonVersion = str(o, "daemon_version");
    h.updateCommand = str(o, "update_command");
    if (o.value("claude_path").isString()) h.claudePath = str(o, "claude_path");
    if (o.value("codex_path").isString()) h.codexPath = str(o, "codex_path");
    if (o.value("opencode_path").isString()) h.opencodePath = str(o, "opencode_path");
    h.status = enumField(o, "status", HostStatus::Disconnected);
    return h;
}
QJsonObject Host::toJson() const
{
    QJsonObject o{{"name", name}, {"ssh_target", sshTarget}, {"status", toWire(status)}};
    putIf(o, "daemon_version", daemonVersion);
    putIf(o, "update_command", updateCommand);
    if (claudePath) o.insert("claude_path", *claudePath);
    if (codexPath) o.insert("codex_path", *codexPath);
    if (opencodePath) o.insert("opencode_path", *opencodePath);
    return o;
}

std::optional<RepoConfig> RepoConfig::fromJson(const QJsonObject &o)
{
    if (str(o, "path").isEmpty()) return std::nullopt;
    RepoConfig r;
    r.path = str(o, "path");
    r.defaultBaseBranch = str(o, "default_base_branch");
    r.defaultAgent = enumField(o, "default_agent", AgentKind::Claude);
    r.worktreeRoot = str(o, "worktree_root");
    return r;
}
QJsonObject RepoConfig::toJson() const
{
    return {{"path", path}, {"default_base_branch", defaultBaseBranch}, {"default_agent", toWire(defaultAgent)},
            {"worktree_root", worktreeRoot}};
}

std::optional<Note> Note::fromJson(const QJsonObject &o)
{
    if (str(o, "id").isEmpty()) return std::nullopt;
    Note n;
    n.id = str(o, "id");
    n.sessionId = str(o, "session_id");
    n.kind = enumField(o, "kind", NoteKind::Summary);
    n.body = str(o, "body");
    n.exported = flag(o, "exported");
    n.createdAt = parseTime(o.value("created_at"));
    return n;
}
QJsonObject Note::toJson() const
{
    QJsonObject o{{"id", id}, {"session_id", sessionId}, {"kind", toWire(kind)}, {"body", body}, {"exported", exported}};
    putTime(o, "created_at", createdAt);
    return o;
}

std::optional<RuleFile> RuleFile::fromJson(const QJsonObject &o)
{
    if (str(o, "path").isEmpty()) return std::nullopt;
    RuleFile r;
    r.scope = enumField(o, "scope", RuleScope::Global);
    r.path = str(o, "path");
    r.agent = enumField(o, "agent", AgentKind::Claude);
    r.content = str(o, "content");
    return r;
}
QJsonObject RuleFile::toJson() const
{
    return {{"scope", toWire(scope)}, {"path", path}, {"agent", toWire(agent)}, {"content", content}};
}

FinishSteps FinishSteps::fromJson(const QJsonObject &o)
{
    FinishSteps f;
    f.openDraftPr = flag(o, "open_draft_pr", true);
    f.commentBack = flag(o, "comment_back", true);
    f.removeWorktree = flag(o, "remove_worktree", true);
    f.exportToObsidian = flag(o, "export_to_obsidian", false);
    return f;
}
QJsonObject FinishSteps::toJson() const
{
    return {{"open_draft_pr", openDraftPr}, {"comment_back", commentBack}, {"remove_worktree", removeWorktree},
            {"export_to_obsidian", exportToObsidian}};
}

QString shortId(SourceKind source, const QString &externalId)
{
    if (source == SourceKind::Aws) return {};
    if (source != SourceKind::Yumdrake) return externalId;
    return '#' + externalId.section('/', -1);
}

Settings Settings::fromJson(const QJsonObject &o)
{
    Settings s; // every field has a serde default on the Rust side
    s.pollIntervalSeconds = u64(o, "poll_interval_seconds", s.pollIntervalSeconds);
    auto text = [&](const char *key, QString &field) { if (o.contains(QLatin1String(key))) field = str(o, key); };
    text("jira_base_url", s.jiraBaseUrl);
    text("jira_email", s.jiraEmail);
    text("jira_jql", s.jiraJql);
    text("slack_trigger_emoji", s.slackTriggerEmoji);
    for (const auto &v : o.value("enabled_sources").toArray())
        if (const auto k = fromWire<SourceKind>(v.toString())) s.enabledSources << *k;
    s.defaultAgent = enumField(o, "default_agent", s.defaultAgent);
    text("scratch_root", s.scratchRoot);
    text("graduate_root", s.graduateRoot);
    s.finishDefaults = FinishSteps::fromJson(o.value("finish_defaults").toObject());
    text("obsidian_export_dir", s.obsidianExportDir);
    s.checkForUpdates = flag(o, "check_for_updates", s.checkForUpdates);
    s.suggestWorkspace = flag(o, "suggest_workspace", s.suggestWorkspace);
    if (o.value("remote_control").isBool()) s.remoteControl = o.value("remote_control").toBool();
    text("yumdrake_url", s.yumdrakeUrl);
    if (o.value("yumdrake_everyone").isBool()) s.yumdrakeEveryone = o.value("yumdrake_everyone").toBool();
    if (o.value("teach_open_agents").isBool()) s.teachOpenAgents = o.value("teach_open_agents").toBool();
    if (o.value("on_limit").isObject()) s.onLimit = OnLimit::fromJson(o.value("on_limit").toObject());
    if (o.value("launcher").isObject()) {
        const auto l = o.value("launcher").toObject();
        s.launcher = LauncherSettings{flag(l, "agents", true), flag(l, "inbox", false)};
    }
    s.received = o;
    return s;
}
QJsonObject Settings::toJson() const
{
    QJsonArray sources;
    for (auto k : enabledSources) sources.append(toWire(k));
    QJsonObject out = received;
    const QJsonObject known{{"poll_interval_seconds", double(pollIntervalSeconds)}, {"jira_base_url", jiraBaseUrl},
            {"jira_email", jiraEmail}, {"jira_jql", jiraJql}, {"slack_trigger_emoji", slackTriggerEmoji},
            {"enabled_sources", sources}, {"default_agent", toWire(defaultAgent)},
            {"scratch_root", scratchRoot}, {"graduate_root", graduateRoot}, {"finish_defaults", finishDefaults.toJson()},
            {"obsidian_export_dir", obsidianExportDir}, {"check_for_updates", checkForUpdates},
            {"suggest_workspace", suggestWorkspace}};
    for (auto it = known.begin(); it != known.end(); ++it) out.insert(it.key(), it.value());
    if (onLimit) out.insert("on_limit", onLimit->toJson());
    if (remoteControl) out.insert("remote_control", *remoteControl);
    if (!yumdrakeUrl.isEmpty() || received.contains("yumdrake_url")) out.insert("yumdrake_url", yumdrakeUrl);
    if (yumdrakeEveryone) out.insert("yumdrake_everyone", *yumdrakeEveryone);
    if (teachOpenAgents) out.insert("teach_open_agents", *teachOpenAgents);
    if (launcher) {
        QJsonObject l = received.value("launcher").toObject();
        l.insert("agents", launcher->agents);
        l.insert("inbox", launcher->inbox);
        out.insert("launcher", l);
    }
    return out;
}

UpdateStatus UpdateStatus::fromJson(const QJsonObject &o)
{
    UpdateStatus u;
    u.currentVersion = str(o, "current_version");
    u.phase = enumField(o, "phase", UpdatePhase::Idle); // an unknown phase from a newer Core counts as idle
    const auto available = o.value("available").toObject();
    if (!str(available, "version").isEmpty()) {
        AvailableUpdate a;
        a.version = str(available, "version");
        a.notes = str(available, "notes");
        a.url = str(available, "url");
        a.publishedAt = parseTime(available.value("published_at"));
        a.size = u64(available, "size");
        u.available = a;
    }
    const auto progress = o.value("progress");
    if (progress.isDouble()) u.progress = qBound(0, int(progress.toDouble()), 100);
    u.error = str(o, "error");
    u.blocker = str(o, "blocker");
    u.lastChecked = parseTime(o.value("last_checked"));
    return u;
}

QJsonObject UpdateStatus::toJson() const
{
    QJsonObject o{{"current_version", currentVersion}, {"phase", toWire(phase)}};
    o.insert("progress", progress >= 0 ? QJsonValue(progress) : QJsonValue());
    o.insert("error", error.isEmpty() ? QJsonValue() : QJsonValue(error));
    o.insert("blocker", blocker.isEmpty() ? QJsonValue() : QJsonValue(blocker));
    o.insert("last_checked", lastChecked.isValid() ? QJsonValue(formatTime(lastChecked)) : QJsonValue());
    if (available) {
        QJsonObject a{{"version", available->version}, {"notes", available->notes}, {"url", available->url}, {"size", double(available->size)}};
        a.insert("published_at", available->publishedAt.isValid() ? QJsonValue(formatTime(available->publishedAt)) : QJsonValue());
        o.insert("available", a);
    } else {
        o.insert("available", QJsonValue());
    }
    return o;
}

std::optional<Event> Event::fromJson(const QJsonObject &o)
{
    const QString type = str(o, "type");
    const QJsonObject data = o.value("data").toObject();
    Event e;
    if (type == QLatin1String("session_changed")) {
        const auto s = Session::fromJson(data);
        if (!s) return std::nullopt;
        e.type = Type::SessionChanged;
        e.session = *s;
    } else if (type == QLatin1String("session_removed")) {
        e.type = Type::SessionRemoved;
        e.id = str(data, "id");
    } else if (type == QLatin1String("inbox_changed")) {
        e.type = Type::InboxChanged;
        e.unseen = quint32(u64(data, "unseen"));
    } else if (type == QLatin1String("host_changed")) {
        const auto h = Host::fromJson(data);
        if (!h) return std::nullopt;
        e.type = Type::HostChanged;
        e.host = *h;
    } else if (type == QLatin1String("terminal_wanted")) {
        e.type = Type::TerminalWanted;
        e.id = str(data, "session_id");
        if (e.id.isEmpty()) return std::nullopt; // nothing to start
    } else if (type == QLatin1String("extensions_changed")) {
        e.type = Type::ExtensionsChanged;
    } else if (type == QLatin1String("update_changed")) {
        e.type = Type::UpdateChanged;
        e.update = UpdateStatus::fromJson(data);
    } else if (type == QLatin1String("notice")) {
        // A kind this client does not know must not show up as some other kind of notification.
        const auto kind = fromWire<NoticeKind>(str(data, "kind"));
        if (!kind) return std::nullopt;
        e.type = Type::Notice;
        e.noticeKind = *kind;
        e.title = str(data, "title");
        e.body = str(data, "body");
        e.sessionId = str(data, "session_id");
        e.connector = str(data, "connector");
        e.questionId = str(data, "question_id");
    } else if (type == QLatin1String("connectors_changed")) {
        e.type = Type::ConnectorsChanged;
    } else if (type == QLatin1String("pull_request_changed")) {
        e.type = Type::PullRequestChanged;
        e.data = data;
    } else if (type == QLatin1String("search_index_changed")) {
        e.type = Type::SearchIndexChanged;
        e.data = data;
    } else if (type == QLatin1String("ticket_check_changed")) {
        e.type = Type::TicketCheckChanged;
        e.data = data;
    } else if (type == QLatin1String("collisions_changed")) {
        e.type = Type::CollisionsChanged;
    } else if (type == QLatin1String("limits_changed")) {
        e.type = Type::LimitsChanged;
        e.data = data;
    } else if (type == QLatin1String("terminal_type")) {
        e.type = Type::TerminalType;
        e.data = data;
    } else if (type == QLatin1String("tunnels_changed")) {
        e.type = Type::TunnelsChanged;
    } else if (type == QLatin1String("log_changed")) {
        e.type = Type::LogChanged;
        e.data = data;
    } else if (type == QLatin1String("log_filter_changed")) {
        e.type = Type::LogFilterChanged;
        e.data = data;
    } else if (type == QLatin1String("boards_changed")) {
        e.type = Type::BoardsChanged;
    } else if (type == QLatin1String("plan_changed")) {
        e.type = Type::PlanChanged;
    } else if (type == QLatin1String("teach_changed")) {
        e.type = Type::TeachChanged;
        e.data = data;
    } else if (type == QLatin1String("copies_changed")) {
        e.type = Type::CopiesChanged;
        e.data = data;
    } else if (type == QLatin1String("branches_changed")) {
        e.type = Type::BranchesChanged;
    } else if (type == QLatin1String("running_changed")) {
        e.type = Type::RunningChanged;
    } else if (type == QLatin1String("toolbox_changed")) {
        e.type = Type::ToolboxChanged;
        e.data = data;
    } else if (type == QLatin1String("calendar_changed")) {
        e.type = Type::CalendarChanged;
    } else if (type == QLatin1String("hold_changed")) {
        e.type = Type::HoldChanged;
    } else if (type == QLatin1String("saved_servers_changed")) {
        e.type = Type::SavedServersChanged;
    } else if (type == QLatin1String("routines_changed")) {
        e.type = Type::RoutinesChanged;
    } else if (type == QLatin1String("servers_changed")) {
        e.type = Type::ServersChanged;
        e.data = data;
    } else if (type == QLatin1String("bundle_changed")) {
        e.type = Type::BundleChanged;
        e.data = data;
    } else if (type == QLatin1String("templates_changed")) {
        e.type = Type::TemplatesChanged;
    } else if (type == QLatin1String("projects_changed")) {
        e.type = Type::ProjectsChanged;
    } else {
        return std::nullopt; // unknown event from a newer daemon: ignore
    }
    return e;
}

WorkspaceSuggestion WorkspaceSuggestion::fromJson(const QJsonObject &o)
{
    auto candidate = [](const QJsonObject &c) -> std::optional<RepoCandidate> {
        if (str(c, "path").isEmpty()) return std::nullopt; // without a path there is nothing to fill in
        return RepoCandidate{str(c, "path"), str(c, "name")};
    };
    WorkspaceSuggestion s;
    s.primary = candidate(o.value("primary").toObject());
    for (const auto &v : o.value("also").toArray()) if (const auto c = candidate(v.toObject())) s.also.append(*c);
    s.confidence = enumField(o, "confidence", SuggestConfidence::None);
    s.reason = str(o, "reason");
    s.method = str(o, "method");
    s.problem = str(o, "problem");
    return s;
}

QJsonObject CreateSessionRequest::toJson() const
{
    QJsonObject ws{{"kind", toWire(workspace)}};
    if (workspace == WorkspaceKind::Worktree) {
        ws.insert("repo_path", repoPath);
        putIf(ws, "branch", branch);
        putIf(ws, "base_branch", baseBranch);
    } else if (workspace == WorkspaceKind::Folder) {
        ws.insert("path", folderPath);
    }
    QJsonObject o{{"workspace", ws}};
    putIf(o, "name", name);
    putIf(o, "source_item_id", sourceItemId);
    putIf(o, "agent", agent);
    putIf(o, "host", host);
    putIf(o, "first_prompt", firstPrompt);
    if (!attachments.isEmpty()) o.insert("attachments", QJsonArray::fromStringList(attachments));
    if (!bundles.isEmpty()) o.insert("bundles", QJsonArray::fromStringList(bundles));
    if (remoteControl) o.insert("remote_control", *remoteControl);
    return o;
}

// ---- usage history, machine load, tool files ---------------------------------------------------------------

namespace {
std::optional<double> optDouble(const QJsonObject &o, const char *key)
{
    const auto v = o.value(QLatin1String(key));
    return v.isDouble() ? std::optional<double>(v.toDouble()) : std::nullopt;
}
std::optional<quint64> optU64(const QJsonObject &o, const char *key)
{
    const auto v = o.value(QLatin1String(key));
    return v.isDouble() ? std::optional<quint64>(quint64(v.toDouble())) : std::nullopt;
}
QJsonValue jsonOf(const std::optional<double> &v) { return v ? QJsonValue(*v) : QJsonValue(QJsonValue::Null); }
QJsonValue jsonOf(const std::optional<quint64> &v) { return v ? QJsonValue(double(*v)) : QJsonValue(QJsonValue::Null); }
QJsonValue jsonOfTime(const QDateTime &t) { return t.isValid() ? QJsonValue(formatTime(t)) : QJsonValue(QJsonValue::Null); }
QJsonValue jsonOfText(const QString &s) { return s.isEmpty() ? QJsonValue(QJsonValue::Null) : QJsonValue(s); }
} // namespace

UsageEntry UsageEntry::fromJson(const QJsonObject &o)
{
    UsageEntry e;
    e.day = QDate::fromString(o.value("day").toString(), Qt::ISODate);
    e.sessionId = o.value("session_id").toString();
    e.model = o.value("model").toString();
    if (const QString agent = o.value("agent").toString(); !agent.isEmpty()) e.agent = AgentKind(agent);
    e.usage = TokenUsage::fromJson(o.value("usage").toObject());
    return e;
}
QJsonObject UsageEntry::toJson() const
{
    QJsonObject o{{"day", day.toString(Qt::ISODate)}, {"session_id", sessionId}, {"model", jsonOfText(model)}, {"usage", usage.toJson()}};
    if (agent) o.insert("agent", agent->word());
    return o;
}

UsageSession UsageSession::fromJson(const QJsonObject &o)
{
    UsageSession s;
    s.id = o.value("id").toString();
    s.name = o.value("name").toString();
    s.agent = fromWire<AgentKind>(o.value("agent").toString());
    s.repo = o.value("repo").toString();
    s.state = fromWire<SessionState>(o.value("state").toString());
    s.createdAt = parseTime(o.value("created_at"));
    s.endedAt = parseTime(o.value("ended_at"));
    s.workedSeconds = optU64(o, "worked_seconds");
    s.waitedSeconds = optU64(o, "waited_seconds");
    s.pullRequest = flag(o, "pull_request");
    return s;
}
QJsonObject UsageSession::toJson() const
{
    return {{"id", id}, {"name", name}, {"agent", agent ? QJsonValue(toWire(*agent)) : QJsonValue(QJsonValue::Null)}, {"repo", jsonOfText(repo)},
            {"state", state ? QJsonValue(toWire(*state)) : QJsonValue(QJsonValue::Null)},
            {"created_at", jsonOfTime(createdAt)}, {"ended_at", jsonOfTime(endedAt)},
            {"worked_seconds", jsonOf(workedSeconds)}, {"waited_seconds", jsonOf(waitedSeconds)},
            {"pull_request", pullRequest}};
}

UsageHistory UsageHistory::fromJson(const QJsonObject &o)
{
    UsageHistory h;
    h.from = QDate::fromString(o.value("from").toString(), Qt::ISODate);
    h.to = QDate::fromString(o.value("to").toString(), Qt::ISODate);
    h.timesSince = parseTime(o.value("times_since"));
    for (const auto &v : o.value("entries").toArray()) h.entries << UsageEntry::fromJson(v.toObject());
    for (const auto &v : o.value("sessions").toArray()) h.sessions << UsageSession::fromJson(v.toObject());
    return h;
}
QJsonObject UsageHistory::toJson() const
{
    QJsonArray e, s;
    for (const auto &x : entries) e.append(x.toJson());
    for (const auto &x : sessions) s.append(x.toJson());
    return {{"from", from.toString(Qt::ISODate)}, {"to", to.toString(Qt::ISODate)}, {"times_since", jsonOfTime(timesSince)},
            {"entries", e}, {"sessions", s}};
}

Load Load::fromJson(const QJsonObject &o)
{
    Load l;
    l.cpuPercent = optDouble(o, "cpu_percent");
    l.memoryBytes = optU64(o, "memory_bytes");
    l.diskBytesPerSecond = optDouble(o, "disk_bytes_per_second");
    l.networkBytesPerSecond = optDouble(o, "network_bytes_per_second");
    return l;
}
QJsonObject Load::toJson() const
{
    return {{"cpu_percent", jsonOf(cpuPercent)}, {"memory_bytes", jsonOf(memoryBytes)},
            {"disk_bytes_per_second", jsonOf(diskBytesPerSecond)}, {"network_bytes_per_second", jsonOf(networkBytesPerSecond)}};
}

MachinePoint MachinePoint::fromJson(const QJsonObject &o)
{
    MachinePoint p;
    p.at = parseTime(o.value("at"));
    p.total = Load::fromJson(o.value("total").toObject());
    const auto sessions = o.value("sessions").toObject();
    for (auto it = sessions.begin(); it != sessions.end(); ++it) p.sessions.insert(it.key(), Load::fromJson(it.value().toObject()));
    return p;
}
QJsonObject MachinePoint::toJson() const
{
    QJsonObject s;
    for (auto it = sessions.cbegin(); it != sessions.cend(); ++it) s.insert(it.key(), it.value().toJson());
    return {{"at", jsonOfTime(at)}, {"total", total.toJson()}, {"sessions", s}};
}

namespace {

MachineContainer containerFromJson(const QJsonObject &o)
{
    MachineContainer c;
    c.id = o.value("id").toString();
    c.name = o.value("name").toString();
    c.image = o.value("image").toString();
    c.project = o.value("project").toString();
    c.service = o.value("service").toString();
    c.sessionId = o.value("session_id").toString();
    c.relation = enumField(o, "relation", ContainerRelation::None);
    c.health = enumField(o, "health", ContainerHealth::None);
    c.load = Load::fromJson(o.value("load").toObject());
    c.memoryLimitBytes = optU64(o, "memory_limit_bytes");
    for (const auto &v : o.value("cpu_history").toArray()) c.cpuHistory << (v.isDouble() ? std::optional<double>(v.toDouble()) : std::nullopt);
    c.ports = strings(o, "ports");
    c.folder = o.value("folder").toString();
    c.mounts = strings(o, "mounts");
    c.volumes = strings(o, "volumes");
    c.startedAt = parseTime(o.value("started_at"));
    c.restarts = quint32(u64(o, "restarts"));
    return c;
}

DockerStatus dockerFromJson(const QJsonObject &o)
{
    DockerStatus d;
    d.state = enumField(o, "state", DockerState::NotRunning); // a state this version does not know counts as not running
    d.name = o.value("name").toString();
    d.version = o.value("version").toString();
    d.imagesBytes = optU64(o, "images_bytes");
    d.volumesBytes = optU64(o, "volumes_bytes");
    for (const auto &v : o.value("containers").toArray()) d.containers << containerFromJson(v.toObject());
    return d;
}

QJsonObject dockerToJson(const DockerStatus &d)
{
    QJsonArray list;
    for (const auto &c : d.containers) {
        QJsonArray history;
        for (const auto &v : c.cpuHistory) history.append(jsonOf(v));
        list.append(QJsonObject{{"id", c.id}, {"name", c.name}, {"image", c.image}, {"project", jsonOfText(c.project)}, {"service", jsonOfText(c.service)},
                                {"session_id", jsonOfText(c.sessionId)}, {"relation", toWire(c.relation)}, {"health", toWire(c.health)}, {"load", c.load.toJson()},
                                {"memory_limit_bytes", jsonOf(c.memoryLimitBytes)}, {"cpu_history", history}, {"ports", QJsonArray::fromStringList(c.ports)},
                                {"folder", jsonOfText(c.folder)}, {"mounts", QJsonArray::fromStringList(c.mounts)}, {"volumes", QJsonArray::fromStringList(c.volumes)},
                                {"started_at", jsonOfTime(c.startedAt)}, {"restarts", double(c.restarts)}});
    }
    return {{"state", toWire(d.state)}, {"name", jsonOfText(d.name)}, {"version", jsonOfText(d.version)}, {"images_bytes", jsonOf(d.imagesBytes)},
            {"volumes_bytes", jsonOf(d.volumesBytes)}, {"containers", list}};
}
} // namespace

MachineStatus MachineStatus::fromJson(const QJsonObject &o)
{
    MachineStatus m;
    m.cores = quint32(u64(o, "cores"));
    m.memoryTotalBytes = u64(o, "memory_total_bytes");
    m.diskFreeBytes = optU64(o, "disk_free_bytes");
    m.intervalSeconds = quint32(u64(o, "interval_seconds", 10));
    for (const auto &v : o.value("history").toArray()) m.history << MachinePoint::fromJson(v.toObject());
    for (const auto &v : o.value("sessions").toArray()) {
        const auto so = v.toObject();
        MachineSession s;
        s.sessionId = so.value("session_id").toString();
        for (const auto &pv : so.value("processes").toArray()) {
            const auto po = pv.toObject();
            s.processes << ProcessGroup{po.value("name").toString(), quint32(u64(po, "count")), po.value("cpu_percent").toDouble(), u64(po, "memory_bytes")};
        }
        s.processCount = quint32(u64(so, "process_count"));
        s.folderBytes = optU64(so, "folder_bytes");
        m.sessions << s;
    }
    if (o.value("docker").isObject()) m.docker = dockerFromJson(o.value("docker").toObject());
    if (o.value("today").isObject()) {
        const auto d = o.value("today").toObject();
        MachineDay day;
        day.since = parseTime(d.value("since"));
        day.busiestAt = parseTime(d.value("busiest_at"));
        day.busiestCpuPercent = d.value("busiest_cpu_percent").toDouble();
        day.peakMemoryBytes = u64(d, "peak_memory_bytes");
        day.agentsWrittenBytes = optU64(d, "agents_written_bytes");
        m.today = day;
    }
    return m;
}
QJsonObject MachineStatus::toJson() const
{
    QJsonArray h, s;
    for (const auto &p : history) h.append(p.toJson());
    for (const auto &x : sessions) {
        QJsonArray procs;
        for (const auto &p : x.processes)
            procs.append(QJsonObject{{"name", p.name}, {"count", double(p.count)}, {"cpu_percent", p.cpuPercent}, {"memory_bytes", double(p.memoryBytes)}});
        s.append(QJsonObject{{"session_id", x.sessionId}, {"processes", procs}, {"process_count", double(x.processCount)}, {"folder_bytes", jsonOf(x.folderBytes)}});
    }
    QJsonObject o{{"cores", double(cores)}, {"memory_total_bytes", double(memoryTotalBytes)}, {"disk_free_bytes", jsonOf(diskFreeBytes)},
                  {"interval_seconds", double(intervalSeconds)}, {"history", h}, {"sessions", s}, {"today", QJsonValue(QJsonValue::Null)}};
    if (docker) o.insert("docker", dockerToJson(*docker));
    if (today)
        o.insert("today", QJsonObject{{"since", jsonOfTime(today->since)}, {"busiest_at", jsonOfTime(today->busiestAt)},
                                      {"busiest_cpu_percent", today->busiestCpuPercent}, {"peak_memory_bytes", double(today->peakMemoryBytes)},
                                      {"agents_written_bytes", jsonOf(today->agentsWrittenBytes)}});
    return o;
}

ToolFile ToolFile::fromJson(const QJsonObject &o)
{
    ToolFile f;
    f.id = o.value("id").toString();
    f.agent = enumField(o, "agent", AgentKind::Claude);
    f.kind = enumField(o, "kind", ToolFileKind::Instructions);
    f.name = o.value("name").toString();
    f.path = o.value("path").toString();
    f.exists = flag(o, "exists");
    f.modifiedAt = parseTime(o.value("modified_at"));
    f.size = u64(o, "size");
    f.problem = o.value("problem").toString();
    return f;
}
QJsonObject ToolFile::toJson() const
{
    return {{"id", id}, {"agent", toWire(agent)}, {"kind", toWire(kind)}, {"name", name}, {"path", path}, {"exists", exists},
            {"modified_at", jsonOfTime(modifiedAt)}, {"size", double(size)}, {"problem", jsonOfText(problem)}};
}
ToolFileContent ToolFileContent::fromJson(const QJsonObject &o)
{
    ToolFileContent c;
    c.file = ToolFile::fromJson(o.value("file").toObject());
    c.content = o.value("content").toString();
    c.revision = o.value("revision").toString();
    return c;
}
QJsonObject ToolFileContent::toJson() const
{
    return {{"file", file.toJson()}, {"content", content}, {"revision", jsonOfText(revision)}};
}

} // namespace sy

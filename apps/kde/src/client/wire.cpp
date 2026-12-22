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

QJsonObject overridesToJson(const QMap<Capability, RuleMode> &overrides)
{
    QJsonObject o;
    for (auto it = overrides.cbegin(); it != overrides.cend(); ++it) o.insert(toWire(it.key()), toWire(it.value()));
    return o;
}
QMap<Capability, RuleMode> overridesFromJson(const QJsonObject &o)
{
    QMap<Capability, RuleMode> out;
    for (auto it = o.begin(); it != o.end(); ++it) {
        const auto cap = fromWire<Capability>(it.key());
        const auto mode = fromWire<RuleMode>(it.value().toString());
        if (cap && mode) out.insert(*cap, *mode);
    }
    return out;
}

bool isAdminMethod(const QString &m)
{
    static const QSet<QString> admin{method::PoliciesSave, method::PoliciesDelete, method::SettingsSave,
                                     method::CredentialsSave, method::CredentialsDelete, method::HostsAdd,
                                     method::HostsRemove, method::ConnectorsSetToken,
                                     method::ExtensionsSetEnabled, method::ExtensionsInstall, method::ExtensionsUpdate,
                                     method::ExtensionsRemove, method::MarketplacesAdd, method::MarketplacesRemove,
                                     method::ToolFilesSave};
    return admin.contains(m);
}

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
    return s;
}
QJsonObject SourceItem::toJson() const
{
    QJsonObject o{{"id", id}, {"source", toWire(source)}, {"external_id", externalId}, {"url", url},
                  {"title", title}, {"body", body}, {"status", status}, {"seen", seen}, {"dismissed", dismissed},
                  {"changes", toArray(changes)}};
    o.insert("session_id", sessionId.isEmpty() ? QJsonValue(QJsonValue::Null) : QJsonValue(sessionId));
    putTime(o, "updated_at", updatedAt);
    return o;
}

bool unusedForDays(const Session &session, const QDateTime &now)
{
    const QDateTime used = session.lastEventAt.isValid() ? qMax(session.lastEventAt, session.createdAt) : session.createdAt;
    return used.isValid() && used.msecsTo(now) > 3 * 24 * 3600 * 1000LL;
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
    s.policy = str(o, "policy");
    s.overrides = overridesFromJson(o.value("overrides").toObject());
    s.state = enumField(o, "state", SessionState::Running);
    s.waitingReason = fromWire<WaitingReason>(str(o, "waiting_reason"));
    s.prUrl = str(o, "pr_url");
    s.createdAt = parseTime(o.value("created_at"));
    s.endedAt = parseTime(o.value("ended_at"));
    s.usage = TokenUsage::fromJson(o.value("usage").toObject());
    s.knownGaps = stringList(o, "known_gaps");
    s.outsidePolicy = stringList(o, "outside_policy");
    s.usesLfs = flag(o, "uses_lfs", false);
    s.failureReason = str(o, "failure_reason");
    s.needsProjectConsent = flag(o, "needs_project_consent", false);
    s.unreviewableFiles = stringList(o, "unreviewable_files");
    s.planFirst = flag(o, "plan_first", false);
    s.planApproved = flag(o, "plan_approved", false);
    s.extraFolders = stringList(o, "extra_folders");
    s.terminal = enumField(o, "terminal", TerminalStatus::None);
    const auto interruption = o.value("interruption").toObject();
    if (!str(interruption, "cause").isEmpty())
        s.interruption = Interruption{str(interruption, "cause"), flag(interruption, "was_working", false), parseTime(interruption.value("at"))};
    s.lastMessage = str(o, "last_message");
    s.lastEventAt = parseTime(o.value("last_event_at"));
    s.otherAgents = stringList(o, "other_agents");
    return s;
}
QJsonObject Session::toJson() const
{
    QJsonObject o{{"id", id}, {"name", name}, {"agent", toWire(agent)}, {"host", host},
                  {"workspace_kind", toWire(workspaceKind)}, {"path", path},
                  {"policy", policy}, {"overrides", overridesToJson(overrides)}, {"state", toWire(state)},
                  {"usage", usage.toJson()}};
    putIf(o, "source_item_id", sourceItemId);
    putIf(o, "repo_path", repoPath);
    putIf(o, "branch", branch);
    putIf(o, "base_branch", baseBranch);
    putIf(o, "graduated_to", graduatedTo);
    putIf(o, "pr_url", prUrl);
    if (waitingReason) o.insert("waiting_reason", toWire(*waitingReason));
    putTime(o, "created_at", createdAt);
    putTime(o, "ended_at", endedAt);
    if (!knownGaps.isEmpty()) o.insert("known_gaps", QJsonArray::fromStringList(knownGaps));
    if (!outsidePolicy.isEmpty()) o.insert("outside_policy", QJsonArray::fromStringList(outsidePolicy));
    if (usesLfs) o.insert("uses_lfs", true);
    putIf(o, "failure_reason", failureReason);
    if (needsProjectConsent) o.insert("needs_project_consent", true);
    if (!unreviewableFiles.isEmpty()) o.insert("unreviewable_files", QJsonArray::fromStringList(unreviewableFiles));
    if (planFirst) o.insert("plan_first", true);
    if (planApproved) o.insert("plan_approved", true);
    if (!extraFolders.isEmpty()) o.insert("extra_folders", QJsonArray::fromStringList(extraFolders));
    if (terminal != TerminalStatus::None) o.insert("terminal", toWire(terminal));
    if (interruption) o.insert("interruption", QJsonObject{{"cause", interruption->cause}, {"was_working", interruption->wasWorking}, {"at", formatTime(interruption->at)}});
    putIf(o, "last_message", lastMessage);
    putTime(o, "last_event_at", lastEventAt);
    if (!otherAgents.isEmpty()) o.insert("other_agents", QJsonArray::fromStringList(otherAgents));
    return o;
}

CapabilityRule CapabilityRule::fromJson(const QJsonObject &o)
{
    return {enumField(o, "mode", RuleMode::Ask), flag(o, "approvable", true)};
}
QJsonObject CapabilityRule::toJson() const { return {{"mode", toWire(mode)}, {"approvable", approvable}}; }

std::optional<PolicyProfile> PolicyProfile::fromJson(const QJsonObject &o)
{
    if (str(o, "name").isEmpty()) return std::nullopt;
    PolicyProfile p;
    p.name = str(o, "name");
    const auto rules = o.value("rules").toObject();
    for (auto it = rules.begin(); it != rules.end(); ++it)
        if (const auto cap = fromWire<Capability>(it.key())) p.rules.insert(*cap, CapabilityRule::fromJson(it.value().toObject()));
        else p.unknownRules.insert(it.key(), it.value());
    p.networkAllowlist = strings(o, "network_allowlist");
    p.protectedBranches = strings(o, "protected_branches");
    p.prodAwsProfiles = strings(o, "prod_aws_profiles");
    p.credentialBindings = strings(o, "credential_bindings");
    p.mcpAllowlist = strings(o, "mcp_allowlist");
    return p;
}
QJsonObject PolicyProfile::toJson() const
{
    QJsonObject r = unknownRules;
    for (auto it = rules.cbegin(); it != rules.cend(); ++it) r.insert(toWire(it.key()), it.value().toJson());
    return {{"name", name}, {"rules", r}, {"network_allowlist", toArray(networkAllowlist)},
            {"protected_branches", toArray(protectedBranches)}, {"prod_aws_profiles", toArray(prodAwsProfiles)},
            {"credential_bindings", toArray(credentialBindings)}, {"mcp_allowlist", toArray(mcpAllowlist)}};
}

std::optional<Approval> Approval::fromJson(const QJsonObject &o)
{
    if (str(o, "id").isEmpty()) return std::nullopt;
    Approval a;
    a.id = str(o, "id");
    a.sessionId = str(o, "session_id");
    a.capabilityName = str(o, "capability");
    a.capability = enumField(o, "capability", Capability::WorkspaceFiles);
    a.detail = str(o, "detail");
    for (const auto &x : o.value("also").toArray()) { // absent or malformed means none
        const auto part = x.toObject();
        if (!part.value("capability").toString().isEmpty()) a.also.append({part.value("capability").toString(), part.value("detail").toString()});
    }
    a.requestedAt = parseTime(o.value("requested_at"));
    a.decision = fromWire<ApprovalDecision>(str(o, "decision"));
    a.answeredFrom = fromWire<AnsweredFrom>(str(o, "answered_from"));
    a.note = str(o, "note");
    a.warning = str(o, "warning");
    const auto folder = o.value("folder").toObject(); // absent, null or without a path: there is no folder to open
    if (!str(folder, "path").isEmpty()) {
        const QString shown = str(folder, "shown_path"); // an older Core has none: the path is shown
        a.folder = ApprovalFolder{str(folder, "path"), str(folder, "name"), flag(folder, "is_repo", false), flag(folder, "dirty", false),
                                  shown.isEmpty() ? str(folder, "path") : shown, str(folder, "access"), str(folder, "about"),
                                  stringList(folder, "other_agents"), flag(folder, "only_whole_folder", false)};
    }
    a.decidedAt = parseTime(o.value("decided_at"));
    return a;
}
QJsonObject Approval::toJson() const
{
    QJsonObject o{{"id", id}, {"session_id", sessionId}, {"capability", capabilityName.isEmpty() ? toWire(capability) : capabilityName}, {"detail", detail}};
    if (!also.isEmpty()) {
        QJsonArray parts;
        for (const auto &p : also) parts.append(QJsonObject{{"capability", p.capability}, {"detail", p.detail}});
        o.insert("also", parts);
    }
    putTime(o, "requested_at", requestedAt);
    if (decision) o.insert("decision", toWire(*decision));
    if (answeredFrom) o.insert("answered_from", toWire(*answeredFrom));
    putIf(o, "note", note);
    putTime(o, "decided_at", decidedAt);
    putIf(o, "warning", warning);
    if (folder) {
        QJsonObject f{{"path", folder->path}, {"shown_path", folder->shownPath.isEmpty() ? folder->path : folder->shownPath}, {"name", folder->name},
                      {"is_repo", folder->isRepo}, {"dirty", folder->dirty}};
        putIf(f, "access", folder->access);
        putIf(f, "about", folder->about);
        if (!folder->otherAgents.isEmpty()) f.insert("other_agents", QJsonArray::fromStringList(folder->otherAgents));
        if (folder->onlyWholeFolder) f.insert("only_whole_folder", true);
        o.insert("folder", f);
    }
    return o;
}

std::optional<CredentialBinding> CredentialBinding::fromJson(const QJsonObject &o)
{
    if (str(o, "name").isEmpty()) return std::nullopt;
    CredentialBinding c;
    c.name = str(o, "name");
    c.kind = enumField(o, "kind", CredentialKind::AwsRole);
    c.reference = str(o, "reference");
    c.ttlSeconds = quint32(u64(o, "ttl_seconds", 900));
    c.visibility = enumField(o, "visibility", CredentialVisibility::HelperOnly);
    c.envVar = str(o, "env_var");
    c.awsSourceProfile = str(o, "aws_source_profile");
    c.awsRegion = str(o, "aws_region");
    return c;
}
QJsonObject CredentialBinding::toJson() const
{
    QJsonObject o{{"name", name}, {"kind", toWire(kind)}, {"reference", reference}, {"ttl_seconds", double(ttlSeconds)},
                  {"visibility", toWire(visibility)}};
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
    return o;
}

std::optional<RepoConfig> RepoConfig::fromJson(const QJsonObject &o)
{
    if (str(o, "path").isEmpty()) return std::nullopt;
    RepoConfig r;
    r.path = str(o, "path");
    r.defaultBaseBranch = str(o, "default_base_branch");
    r.defaultAgent = enumField(o, "default_agent", AgentKind::Claude);
    r.defaultPolicy = str(o, "default_policy");
    r.worktreeRoot = str(o, "worktree_root");
    return r;
}
QJsonObject RepoConfig::toJson() const
{
    return {{"path", path}, {"default_base_branch", defaultBaseBranch}, {"default_agent", toWire(defaultAgent)},
            {"default_policy", defaultPolicy}, {"worktree_root", worktreeRoot}};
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
    text("default_policy", s.defaultPolicy);
    s.planFirstSourced = flag(o, "plan_first_sourced", s.planFirstSourced);
    s.planFirstBlank = flag(o, "plan_first_blank", s.planFirstBlank);
    text("scratch_root", s.scratchRoot);
    text("graduate_root", s.graduateRoot);
    s.finishDefaults = FinishSteps::fromJson(o.value("finish_defaults").toObject());
    text("obsidian_export_dir", s.obsidianExportDir);
    s.checkForUpdates = flag(o, "check_for_updates", s.checkForUpdates);
    s.suggestWorkspace = flag(o, "suggest_workspace", s.suggestWorkspace);
    if (o.value("remote_control").isBool()) s.remoteControl = o.value("remote_control").toBool();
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
            {"enabled_sources", sources}, {"default_agent", toWire(defaultAgent)}, {"default_policy", defaultPolicy},
            {"plan_first_sourced", planFirstSourced}, {"plan_first_blank", planFirstBlank},
            {"scratch_root", scratchRoot}, {"graduate_root", graduateRoot}, {"finish_defaults", finishDefaults.toJson()},
            {"obsidian_export_dir", obsidianExportDir}, {"check_for_updates", checkForUpdates},
            {"suggest_workspace", suggestWorkspace}};
    for (auto it = known.begin(); it != known.end(); ++it) out.insert(it.key(), it.value());
    if (remoteControl) out.insert("remote_control", *remoteControl);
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
    } else if (type == QLatin1String("approval_requested") || type == QLatin1String("approval_decided")) {
        const auto a = Approval::fromJson(data);
        if (!a) return std::nullopt;
        e.type = type == QLatin1String("approval_requested") ? Type::ApprovalRequested : Type::ApprovalDecided;
        e.approval = *a;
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

QJsonObject DecideApproval::toJson() const
{
    QJsonObject o{{"id", id}, {"decision", toWire(decision)}, {"answered_from", toWire(answeredFrom)}};
    putIf(o, "note", note);
    putIf(o, "admin_token", adminToken);
    if (openFolder) o.insert("open_folder", true);
    return o;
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
    putIf(o, "policy", policy);
    putIf(o, "host", host);
    putIf(o, "first_prompt", firstPrompt);
    if (!extraFolders.isEmpty()) o.insert("extra_folders", QJsonArray::fromStringList(extraFolders));
    if (planFirst) o.insert("plan_first", *planFirst);
    if (remoteControl) o.insert("remote_control", *remoteControl);
    if (!overrides.isEmpty()) o.insert("overrides", overridesToJson(overrides));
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
    e.usage = TokenUsage::fromJson(o.value("usage").toObject());
    return e;
}
QJsonObject UsageEntry::toJson() const
{
    return {{"day", day.toString(Qt::ISODate)}, {"session_id", sessionId}, {"model", jsonOfText(model)}, {"usage", usage.toJson()}};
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
    s.approvalsAllowed = quint32(u64(o, "approvals_allowed"));
    s.approvalsDenied = quint32(u64(o, "approvals_denied"));
    s.pullRequest = flag(o, "pull_request");
    return s;
}
QJsonObject UsageSession::toJson() const
{
    return {{"id", id}, {"name", name}, {"agent", agent ? QJsonValue(toWire(*agent)) : QJsonValue(QJsonValue::Null)}, {"repo", jsonOfText(repo)},
            {"state", state ? QJsonValue(toWire(*state)) : QJsonValue(QJsonValue::Null)},
            {"created_at", jsonOfTime(createdAt)}, {"ended_at", jsonOfTime(endedAt)},
            {"worked_seconds", jsonOf(workedSeconds)}, {"waited_seconds", jsonOf(waitedSeconds)},
            {"approvals_allowed", double(approvalsAllowed)}, {"approvals_denied", double(approvalsDenied)},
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

#include "listmodels.h"

namespace sy {

QString stateLabel(SessionState state)
{
    switch (state) {
    case SessionState::Preparing: return QStringLiteral("Preparing");
    case SessionState::Planning: return QStringLiteral("Planning");
    case SessionState::WaitingOnMe: return QStringLiteral("Waiting on me");
    case SessionState::Running: return QStringLiteral("Running");
    case SessionState::Review: return QStringLiteral("Review");
    case SessionState::Done: return QStringLiteral("Done");
    case SessionState::Failed: return QStringLiteral("Failed");
    }
    return {};
}

// Sidebar groups. Failed agents get their own group (shown only when non-empty), like the Mac app.
QString stateGroup(SessionState state)
{
    switch (state) {
    case SessionState::WaitingOnMe: return QStringLiteral("Waiting on me");
    case SessionState::Review: return QStringLiteral("Review");
    case SessionState::Done: return QStringLiteral("Done");
    case SessionState::Failed: return QStringLiteral("Failed");
    default: return QStringLiteral("Running");
    }
}
int groupOrder(const QString &group)
{
    static const QStringList order{"Waiting on me", "Running", "Review", "Done", "Failed"};
    return order.indexOf(group);
}

QString capabilityLabel(Capability c)
{
    switch (c) {
    case Capability::WorkspaceFiles: return QStringLiteral("Read and edit files in the workspace");
    case Capability::LocalCommands: return QStringLiteral("Run local commands in the workspace");
    case Capability::FilesOutsideWorkspace: return QStringLiteral("Edit files outside the workspace");
    case Capability::GitPushOwnBranch: return QStringLiteral("Commit and push to the agent's own branch");
    case Capability::OpenDraftPr: return QStringLiteral("Open draft pull requests");
    case Capability::MarkPrReady: return QStringLiteral("Mark PR ready, request reviewers");
    case Capability::PushProtectedOrMerge: return QStringLiteral("Push to protected branches, merge PRs");
    case Capability::AwsRead: return QStringLiteral("AWS read-only");
    case Capability::AwsWriteNonprod: return QStringLiteral("AWS writes, non-prod");
    case Capability::AwsWriteProd: return QStringLiteral("AWS writes, prod");
    case Capability::TerraformPlan: return QStringLiteral("Terraform / Packer plan and validate");
    case Capability::TerraformApply: return QStringLiteral("Terraform apply");
    case Capability::UseCredentialHelpers: return QStringLiteral("Use credentials via helpers");
    case Capability::ReadRawSecrets: return QStringLiteral("Read raw secret values");
    case Capability::WriteBackComments: return QStringLiteral("Write back comments to Jira / GitHub / Slack");
    case Capability::NetworkOutsideAllowlist: return QStringLiteral("Network to hosts outside the allowlist");
    case Capability::InstallSystemPackages: return QStringLiteral("Install system packages");
    case Capability::TamperWithGuardrails: return QStringLiteral("Tamper with guardrails");
    }
    return {};
}
// A capability this client has no label for: "future_capability" -> "Future capability".
QString humanizedCapability(const QString &wire)
{
    QString text = wire;
    text.replace(QLatin1Char('_'), QLatin1Char(' '));
    return text.isEmpty() ? text : text.at(0).toUpper() + text.mid(1);
}
QString approvalCapabilityLabel(const Approval &a)
{
    const QString wire = a.capabilityName.isEmpty() ? toWire(a.capability) : a.capabilityName;
    return fromWire<Capability>(wire) ? capabilityLabel(a.capability) : humanizedCapability(wire);
}
QString ruleModeLabel(RuleMode m)
{
    return m == RuleMode::Allow ? QStringLiteral("Allow") : m == RuleMode::Ask ? QStringLiteral("Ask") : QStringLiteral("Block");
}

// ---- agents ------------------------------------------------------------------------------------------

namespace AgentRole {
enum { Id = Qt::UserRole + 1, Name, Agent, Host, WorkspaceKind, Branch, State, StateLabel, Group, WaitingReason, Policy,
       SourceItemId, PrUrl, IsScratch, Path };
}

bool AgentTraits::before(const Session &a, const Session &b)
{
    const int ga = groupOrder(stateGroup(a.state)), gb = groupOrder(stateGroup(b.state));
    if (ga != gb) return ga < gb;
    return a.createdAt > b.createdAt;
}
QHash<int, QByteArray> AgentTraits::roles()
{
    return {{AgentRole::Id, "agentId"}, {AgentRole::Name, "name"}, {AgentRole::Agent, "agent"}, {AgentRole::Host, "host"},
            {AgentRole::WorkspaceKind, "workspaceKind"}, {AgentRole::Branch, "branch"}, {AgentRole::State, "state"},
            {AgentRole::StateLabel, "stateLabel"}, {AgentRole::Group, "group"}, {AgentRole::WaitingReason, "waitingReason"},
            {AgentRole::Policy, "policy"}, {AgentRole::SourceItemId, "sourceItemId"}, {AgentRole::PrUrl, "prUrl"},
            {AgentRole::IsScratch, "isScratch"}, {AgentRole::Path, "path"}};
}
QVariant AgentTraits::data(const Session &s, int role)
{
    switch (role) {
    case AgentRole::Id: return s.id;
    case AgentRole::Name: return s.name;
    case AgentRole::Agent: return toWire(s.agent);
    case AgentRole::Host: return s.host;
    case AgentRole::WorkspaceKind: return toWire(s.workspaceKind);
    case AgentRole::Branch: return s.branch;
    case AgentRole::State: return toWire(s.state);
    case AgentRole::StateLabel: return stateLabel(s.state);
    case AgentRole::Group: return stateGroup(s.state);
    case AgentRole::WaitingReason: return s.waitingReason ? toWire(*s.waitingReason) : QString();
    case AgentRole::Policy: return s.policy;
    case AgentRole::SourceItemId: return s.sourceItemId;
    case AgentRole::PrUrl: return s.prUrl;
    case AgentRole::IsScratch: return s.workspaceKind == WorkspaceKind::Scratch;
    case AgentRole::Path: return s.path;
    case Qt::DisplayRole: return s.name;
    }
    return {};
}
int AgentModel::waitingCount() const
{
    return int(std::count_if(m_rows.begin(), m_rows.end(), [](const Session &s) { return s.state == SessionState::WaitingOnMe; }));
}

// ---- inbox -------------------------------------------------------------------------------------------

namespace InboxRole {
enum { Id = Qt::UserRole + 1, Source, ExternalId, Url, Title, Body, Status, Seen, Dismissed, Changes, SessionId, UpdatedAt };
}
QHash<int, QByteArray> InboxTraits::roles()
{
    return {{InboxRole::Id, "itemId"}, {InboxRole::Source, "source"}, {InboxRole::ExternalId, "externalId"},
            {InboxRole::Url, "url"}, {InboxRole::Title, "title"}, {InboxRole::Body, "body"}, {InboxRole::Status, "status"},
            {InboxRole::Seen, "seen"}, {InboxRole::Dismissed, "dismissed"}, {InboxRole::Changes, "changes"},
            {InboxRole::SessionId, "sessionId"}, {InboxRole::UpdatedAt, "updatedAt"}};
}
QVariant InboxTraits::data(const SourceItem &s, int role)
{
    switch (role) {
    case InboxRole::Id: return s.id;
    case InboxRole::Source: return toWire(s.source);
    case InboxRole::ExternalId: return s.externalId;
    case InboxRole::Url: return s.url;
    case InboxRole::Title: return s.title;
    case InboxRole::Body: return s.body;
    case InboxRole::Status: return s.status;
    case InboxRole::Seen: return s.seen;
    case InboxRole::Dismissed: return s.dismissed;
    case InboxRole::Changes: return s.changes;
    case InboxRole::SessionId: return s.sessionId;
    case InboxRole::UpdatedAt: return s.updatedAt;
    case Qt::DisplayRole: return s.title;
    }
    return {};
}
int InboxModel::unseenCount() const
{
    return int(std::count_if(m_rows.begin(), m_rows.end(), [](const SourceItem &s) { return !s.seen && !s.dismissed; }));
}

// ---- approvals ---------------------------------------------------------------------------------------

QVariantList alsoList(const Approval &a)
{
    QVariantList out;
    for (const auto &p : a.also) {
        const auto cap = fromWire<Capability>(p.capability);
        out << QVariantMap{{"capability", p.capability}, {"capabilityLabel", cap ? capabilityLabel(*cap) : humanizedCapability(p.capability)}, {"detail", p.detail}};
    }
    return out;
}

QString otherAgentsLine(const QStringList &names, bool onSession)
{
    QStringList clean;
    for (const auto &n : names) {
        const QString one = n.simplified();
        if (!one.isEmpty()) clean << one;
    }
    if (clean.isEmpty()) return {};
    QString list = clean.mid(0, 3).join(QStringLiteral(", "));
    if (clean.size() > 3) list += QStringLiteral(" and %1 more").arg(clean.size() - 3);
    const bool one = clean.size() == 1;
    const QString lead = onSession ? (one ? QStringLiteral("Another agent works in this folder too") : QStringLiteral("Other agents work in this folder too"))
                                   : (one ? QStringLiteral("Another agent has it open") : QStringLiteral("Other agents have it open"));
    return lead + QStringLiteral(": ") + list;
}

QVariantMap approvalFolderMap(const Approval &a)
{
    if (!a.folder) return {};
    const auto &f = *a.folder;
    // The name is shown on a button, so a long one is cut there; the full path is always in `lines`.
    const QString shortName = f.name.size() > 14 ? f.name.left(13) + QChar(0x2026) : f.name;
    QStringList lines{(f.shownPath.isEmpty() ? f.path : f.shownPath).simplified()};
    for (const auto &text : {f.access, f.about})
        if (!text.simplified().isEmpty()) lines << text.simplified();
    if (f.dirty) lines << QStringLiteral("It has uncommitted changes");
    if (const auto others = otherAgentsLine(f.otherAgents, false); !others.isEmpty()) lines << others;
    return {{"shownPath", lines.first()}, {"name", f.name}, {"buttonName", shortName}, {"isRepo", f.isRepo}, {"dirty", f.dirty},
            {"onlyWholeFolder", f.onlyWholeFolder}, {"allowsOnce", !f.onlyWholeFolder}, {"lines", lines}, {"text", lines.join(QLatin1Char('\n'))}};
}

namespace ApprovalRole {
enum { Id = Qt::UserRole + 1, SessionId, Capability, CapabilityLabel, Detail, RequestedAt, Decision, AnsweredFrom, Note, Pending, Also, Warning, Folder };
}
bool ApprovalTraits::before(const Approval &a, const Approval &b)
{
    if (a.pending() != b.pending()) return a.pending();
    return a.pending() ? a.requestedAt > b.requestedAt : a.requestedAt > b.requestedAt;
}
QHash<int, QByteArray> ApprovalTraits::roles()
{
    return {{ApprovalRole::Id, "approvalId"}, {ApprovalRole::SessionId, "sessionId"}, {ApprovalRole::Capability, "capability"},
            {ApprovalRole::CapabilityLabel, "capabilityLabel"}, {ApprovalRole::Detail, "detail"},
            {ApprovalRole::RequestedAt, "requestedAt"}, {ApprovalRole::Decision, "decision"},
            {ApprovalRole::AnsweredFrom, "answeredFrom"}, {ApprovalRole::Note, "note"}, {ApprovalRole::Pending, "pending"}, {ApprovalRole::Also, "also"}, {ApprovalRole::Warning, "warning"}, {ApprovalRole::Folder, "folder"}};
}
QVariant ApprovalTraits::data(const Approval &a, int role)
{
    switch (role) {
    case ApprovalRole::Id: return a.id;
    case ApprovalRole::SessionId: return a.sessionId;
    case ApprovalRole::Capability: return a.capabilityName.isEmpty() ? toWire(a.capability) : a.capabilityName;
    case ApprovalRole::CapabilityLabel:
        return approvalCapabilityLabel(a);
    case ApprovalRole::Detail: return a.detail;
    case ApprovalRole::RequestedAt: return a.requestedAt;
    case ApprovalRole::Decision: return a.decision ? toWire(*a.decision) : QString();
    case ApprovalRole::AnsweredFrom: return a.answeredFrom ? toWire(*a.answeredFrom) : QString();
    case ApprovalRole::Note: return a.note;
    case ApprovalRole::Pending: return a.pending();
    case ApprovalRole::Also: return alsoList(a);
    case ApprovalRole::Warning: return a.warning;
    case ApprovalRole::Folder: return approvalFolderMap(a);
    }
    return {};
}
int ApprovalModel::pendingCount() const
{
    return int(std::count_if(m_rows.begin(), m_rows.end(), [](const Approval &a) { return a.pending(); }));
}
QList<Approval> ApprovalModel::pending() const
{
    QList<Approval> out;
    for (const auto &a : m_rows) if (a.pending()) out << a;
    return out;
}
QList<Approval> ApprovalModel::pendingFor(const QString &sessionId) const
{
    QList<Approval> out;
    for (const auto &a : m_rows) if (a.pending() && a.sessionId == sessionId) out << a;
    return out;
}

// ---- hosts -------------------------------------------------------------------------------------------

namespace HostRole { enum { Name = Qt::UserRole + 1, SshTarget, DaemonVersion, Status, UpdateCommand, HasPrograms, ClaudePath, CodexPath }; }
QHash<int, QByteArray> HostTraits::roles()
{
    return {{HostRole::Name, "name"}, {HostRole::SshTarget, "sshTarget"}, {HostRole::DaemonVersion, "daemonVersion"}, {HostRole::Status, "status"}, {HostRole::UpdateCommand, "updateCommand"},
            {HostRole::HasPrograms, "hasPrograms"}, {HostRole::ClaudePath, "claudePath"}, {HostRole::CodexPath, "codexPath"}};
}
QVariant HostTraits::data(const Host &h, int role)
{
    switch (role) {
    case HostRole::Name: case Qt::DisplayRole: return h.name;
    case HostRole::SshTarget: return h.sshTarget;
    case HostRole::DaemonVersion: return h.daemonVersion;
    case HostRole::Status: return toWire(h.status);
    case HostRole::UpdateCommand: return h.updateCommand;
    case HostRole::HasPrograms: return h.claudePath.has_value();
    case HostRole::ClaudePath: return h.claudePath.value_or(QString());
    case HostRole::CodexPath: return h.codexPath.value_or(QString());
    }
    return {};
}

// ---- filter ------------------------------------------------------------------------------------------

ListFilterModel::ListFilterModel(QObject *parent) : QSortFilterProxyModel(parent)
{
    connect(this, &QAbstractItemModel::rowsInserted, this, &ListFilterModel::countChanged);
    connect(this, &QAbstractItemModel::rowsRemoved, this, &ListFilterModel::countChanged);
    connect(this, &QAbstractItemModel::modelReset, this, &ListFilterModel::countChanged);
    connect(this, &QAbstractItemModel::layoutChanged, this, &ListFilterModel::countChanged);
    setDynamicSortFilter(true);
}
void ListFilterModel::setSearchText(const QString &text)
{
    if (m_search == text) return;
    m_search = text;
    invalidateFilter();
    emit changed();
}
void ListFilterModel::setFilters(const QVariantMap &filters)
{
    m_filters = filters;
    invalidateFilter();
    emit changed();
}
void ListFilterModel::setSearchRoles(const QStringList &roleNames) { m_searchRoles = roleNames; invalidateFilter(); }

bool ListFilterModel::filterAcceptsRow(int row, const QModelIndex &parent) const
{
    const auto *source = sourceModel();
    if (!source) return false;
    const QModelIndex index = source->index(row, 0, parent);
    const auto roles = source->roleNames();
    for (auto it = m_filters.cbegin(); it != m_filters.cend(); ++it) {
        const int role = roles.key(it.key().toUtf8(), -1);
        if (role < 0 || index.data(role).toString() != it.value().toString()) return false;
    }
    if (m_search.isEmpty()) return true;
    for (const auto &name : m_searchRoles) {
        const int role = roles.key(name.toUtf8(), -1);
        if (role >= 0 && index.data(role).toString().contains(m_search, Qt::CaseInsensitive)) return true;
    }
    return false;
}

QVariantMap ListFilterModel::get(int row) const
{
    QVariantMap out;
    const auto roles = roleNames();
    const QModelIndex idx = index(row, 0);
    for (auto it = roles.cbegin(); it != roles.cend(); ++it) out.insert(QString::fromUtf8(it.value()), idx.data(it.key()));
    return out;
}

} // namespace sy

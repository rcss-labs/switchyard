#include "models/question.h"
#include "listmodels.h"

#include <QJsonArray>

#include "markdownblocks.h"

namespace sy {

QString stateLabel(SessionState state)
{
    switch (state) {
    case SessionState::Preparing: return QStringLiteral("Preparing");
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

// ---- agents ------------------------------------------------------------------------------------------

namespace AgentRole {
enum { Id = Qt::UserRole + 1, Name, Agent, Host, WorkspaceKind, Branch, State, StateLabel, Group, WaitingReason,
       SourceItemId, PrUrl, IsScratch, Path, WaitingWords, FinishedTurn };
}

bool AgentTraits::before(const Session &a, const Session &b)
{
    const int ga = groupOrder(stateGroup(a.state)), gb = groupOrder(stateGroup(b.state));
    if (ga != gb) return ga < gb;
    // Those that really ask come first.
    if (isFinishedTurn(a) != isFinishedTurn(b)) return isFinishedTurn(b);
    return a.createdAt > b.createdAt;
}
QHash<int, QByteArray> AgentTraits::roles()
{
    return {{AgentRole::Id, "agentId"}, {AgentRole::Name, "name"}, {AgentRole::Agent, "agent"}, {AgentRole::Host, "host"},
            {AgentRole::WorkspaceKind, "workspaceKind"}, {AgentRole::Branch, "branch"}, {AgentRole::State, "state"},
            {AgentRole::StateLabel, "stateLabel"}, {AgentRole::Group, "group"}, {AgentRole::WaitingReason, "waitingReason"}, {AgentRole::WaitingWords, "waitingWords"},
            {AgentRole::FinishedTurn, "finishedTurn"},
            {AgentRole::SourceItemId, "sourceItemId"}, {AgentRole::PrUrl, "prUrl"},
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
    case AgentRole::WaitingWords: return s.state == SessionState::WaitingOnMe ? waitingWords(s) : QString();
    case AgentRole::FinishedTurn: return isFinishedTurn(s);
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
    return int(std::count_if(m_rows.begin(), m_rows.end(), [](const Session &s) { return s.state == SessionState::WaitingOnMe && !isFinishedTurn(s); }));
}
int AgentModel::finishedTurnCount() const
{
    return int(std::count_if(m_rows.begin(), m_rows.end(), isFinishedTurn));
}

// ---- inbox -------------------------------------------------------------------------------------------

namespace InboxRole {
enum { Id = Qt::UserRole + 1, Source, ExternalId, Url, Title, Body, Status, Seen, Dismissed, Changes, SessionId, UpdatedAt,
       TypeLabel, ChipText, ChipTone, DigestState, Preview };
}
QHash<int, QByteArray> InboxTraits::roles()
{
    return {{InboxRole::Id, "itemId"}, {InboxRole::Source, "source"}, {InboxRole::ExternalId, "externalId"},
            {InboxRole::Url, "url"}, {InboxRole::Title, "title"}, {InboxRole::Body, "body"}, {InboxRole::Status, "status"},
            {InboxRole::Seen, "seen"}, {InboxRole::Dismissed, "dismissed"}, {InboxRole::Changes, "changes"},
            {InboxRole::SessionId, "sessionId"}, {InboxRole::UpdatedAt, "updatedAt"}, {InboxRole::TypeLabel, "typeLabel"},
            {InboxRole::ChipText, "chipText"}, {InboxRole::ChipTone, "chipTone"}, {InboxRole::DigestState, "digestState"},
            {InboxRole::Preview, "preview"}};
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
    case InboxRole::TypeLabel: return s.detail.value("type_label").toString();
    // The first chip says where the item stands; without one, the status.
    case InboxRole::ChipText: {
        const QString text = s.detail.value("chips").toArray().first().toObject().value("text").toString();
        return text.isEmpty() && s.source != SourceKind::Slack ? s.status : text;
    }
    case InboxRole::ChipTone: return s.detail.value("chips").toArray().first().toObject().value("tone").toString("neutral");
    case InboxRole::DigestState: return s.detail.value("digest").toObject().value("state").toString();
    case InboxRole::Preview: return markdownPreview(s.body);
    case Qt::DisplayRole: return s.title;
    }
    return {};
}
int InboxModel::unseenCount() const
{
    return int(std::count_if(m_rows.begin(), m_rows.end(), [](const SourceItem &s) { return !s.seen && !s.dismissed; }));
}

QString otherAgentsLine(const QStringList &names)
{
    QStringList clean;
    for (const auto &n : names) {
        const QString one = n.simplified();
        if (!one.isEmpty()) clean << one;
    }
    if (clean.isEmpty()) return {};
    QString list = clean.mid(0, 3).join(QStringLiteral(", "));
    if (clean.size() > 3) list += QStringLiteral(" and %1 more").arg(clean.size() - 3);
    return (clean.size() == 1 ? QStringLiteral("Another agent works in this folder too: ") : QStringLiteral("Other agents work in this folder too: ")) + list;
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

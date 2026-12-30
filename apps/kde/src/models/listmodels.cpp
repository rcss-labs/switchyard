#include "models/question.h"
#include "models/copies.h" // shownText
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
       SourceItemId, PrUrl, IsScratch, Path, WaitingWords, FinishedTurn, Pinned, RepoPath, ProjectColor, Account, Running, FilesSeen,
       ProgressLine, ProgressDone, ProgressTotal, WorkingSince, Circling, FailureReason, SinceAt, AllEngines, Routine };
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
            {AgentRole::IsScratch, "isScratch"}, {AgentRole::Path, "path"},
            {AgentRole::ProgressLine, "progressLine"}, {AgentRole::ProgressDone, "progressDone"}, {AgentRole::ProgressTotal, "progressTotal"},
            {AgentRole::WorkingSince, "workingSince"}, {AgentRole::Circling, "circling"},
            {AgentRole::FailureReason, "failureReason"}, {AgentRole::SinceAt, "sinceAt"},
            {AgentRole::AllEngines, "allEngines"}, {AgentRole::Routine, "routine"}};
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
    case AgentRole::Account: return s.account ? s.account->toVariantMap() : QVariantMap();
    case AgentRole::Running: return s.running;
    case AgentRole::FilesSeen: return s.files ? s.files->toVariantMap() : QVariantMap();
    case AgentRole::ProgressLine: return !s.progress ? QString() : s.progress->current.isEmpty() ? s.progress->activity : s.progress->current;
    case AgentRole::ProgressDone: return s.progress && s.progress->hasList ? s.progress->done : 0;
    case AgentRole::ProgressTotal: return s.progress && s.progress->hasList ? s.progress->total : 0;
    case AgentRole::AllEngines: {
        const auto has = [&s](const AgentKind &kind) {
            return std::any_of(s.engines.cbegin(), s.engines.cend(), [&kind](const EngineTab &tab) { return tab.agent == kind; });
        };
        return has(AgentKind::Claude) && has(AgentKind::Codex) && has(AgentKind::Opencode);
    }
    case AgentRole::Circling:
        return s.circles && !s.circlesQuiet && s.state != SessionState::Done && s.state != SessionState::Failed;
    case AgentRole::WorkingSince:
        return s.progress && s.progress->workingSince.isValid() ? double(s.progress->workingSince.toMSecsSinceEpoch()) : 0.0;
    case AgentRole::FailureReason: return s.failureReason;
    case AgentRole::SinceAt: { // since when it has waited, for its question or else for the owner
        const QDateTime at = s.question && s.question->askedAt.isValid() ? s.question->askedAt : s.lastEventAt;
        return at.isValid() ? double(at.toMSecsSinceEpoch()) : 0.0;
    }
    case AgentRole::Routine: return s.routine ? shownText(s.routine->name) : QString();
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
       TypeLabel, ChipText, ChipTone, DigestState, Preview, ReadableId };
}
QString readableId(const SourceItem &item)
{
    if (item.source != SourceKind::Slack) return shortId(item.source, item.externalId);
    for (const auto &fact : item.detail.value("facts").toArray())
        if (fact.toObject().value("label").toString() == QLatin1String("Channel")) return fact.toObject().value("text").toString();
    return QStringLiteral("Slack");
}

QHash<int, QByteArray> InboxTraits::roles()
{
    return {{InboxRole::Id, "itemId"}, {InboxRole::Source, "source"}, {InboxRole::ExternalId, "externalId"},
            {InboxRole::Url, "url"}, {InboxRole::Title, "title"}, {InboxRole::Body, "body"}, {InboxRole::Status, "status"},
            {InboxRole::Seen, "seen"}, {InboxRole::Dismissed, "dismissed"}, {InboxRole::Changes, "changes"},
            {InboxRole::SessionId, "sessionId"}, {InboxRole::UpdatedAt, "updatedAt"}, {InboxRole::TypeLabel, "typeLabel"},
            {InboxRole::ChipText, "chipText"}, {InboxRole::ChipTone, "chipTone"}, {InboxRole::DigestState, "digestState"},
            {InboxRole::Preview, "preview"}, {InboxRole::ReadableId, "readableId"}};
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
        return text.isEmpty() && s.source != SourceKind::Slack && s.source != SourceKind::Aws ? s.status : text;
    }
    case InboxRole::ChipTone: return s.detail.value("chips").toArray().first().toObject().value("tone").toString("neutral");
    case InboxRole::DigestState: return s.detail.value("digest").toObject().value("state").toString();
    case InboxRole::Preview:
        // A run has no text; one of somebody else says whose it is (its second chip).
        if (s.source == SourceKind::Yumdrake) return s.detail.value("chips").toArray().at(1).toObject().value("text").toString();
        return markdownPreview(s.body);
    case InboxRole::ReadableId: return readableId(s);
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

QString openedByLine(const Session &session)
{
    if (!session.openedBy) return {};
    const QString agent = session.openedBy->agent.simplified();
    if (!agent.isEmpty()) return QStringLiteral("Opened by the agent %1").arg(agent);
    // A name of blanks says nothing true of who opened it.
    return session.openedBy->agent.isEmpty() ? QStringLiteral("Not opened in the app") : QString();
}

// ---- hosts -------------------------------------------------------------------------------------------

namespace HostRole { enum { Name = Qt::UserRole + 1, SshTarget, DaemonVersion, Status, UpdateCommand, HasPrograms, ClaudePath, CodexPath, OpencodePath }; }
QHash<int, QByteArray> HostTraits::roles()
{
    return {{HostRole::Name, "name"}, {HostRole::SshTarget, "sshTarget"}, {HostRole::DaemonVersion, "daemonVersion"}, {HostRole::Status, "status"}, {HostRole::UpdateCommand, "updateCommand"},
            {HostRole::HasPrograms, "hasPrograms"}, {HostRole::ClaudePath, "claudePath"}, {HostRole::CodexPath, "codexPath"},
            {HostRole::OpencodePath, "opencodePath"}};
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
    case HostRole::OpencodePath: return h.opencodePath.value_or(QString());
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
        if (role >= 0 && index.data(role).toString() == it.value().toString()) continue;
        if (role < 0 || !m_exempt || !m_exempt(index.data(roles.key("itemId", -1)).toString(), it.key())) return false;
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

// ---- the sidebar's groups ----------------------------------------------------------------------------

namespace {
QStringList segments(const QString &repoPath) { return repoPath.split(QLatin1Char('/'), Qt::SkipEmptyParts); }
/// Inside a project or computer: those that ask, finished turns, running, the rest.
int urgency(const Session &s)
{
    if (s.state == SessionState::WaitingOnMe) return isFinishedTurn(s) ? 1 : 0;
    return s.state == SessionState::Running || s.state == SessionState::Preparing ? 2 : 3;
}
bool isThisComputer(const QString &host) { return host.isEmpty() || host == QLatin1String("local"); }
/// One folder, however it was written.
QString folderKey(const QString &repoPath)
{
    QString path = repoPath;
    while (path.size() > 1 && path.endsWith(QLatin1Char('/'))) path.chop(1);
    return path;
}
} // namespace

QString projectName(const QString &repoPath, const QStringList &paths)
{
    const QStringList own = segments(repoPath);
    if (own.isEmpty()) return QStringLiteral("Scratch");
    for (const QString &other : paths) {
        const QStringList theirs = segments(other);
        if (theirs != own && !theirs.isEmpty() && theirs.last() == own.last())
            return own.mid(qMax(qsizetype(0), own.size() - 2)).join(QLatin1Char('/'));
    }
    return own.last();
}

AgentListModel::AgentListModel(AgentModel *agents, QObject *parent) : ListFilterModel(parent), m_agents(agents)
{
    setSourceModel(agents);
    sort(0);
    // Names of projects and the counts change with the set of agents.
    const auto changed = [this] { ++m_revision; emit groupsChanged(); };
    connect(agents, &QAbstractItemModel::rowsInserted, this, changed);
    connect(agents, &QAbstractItemModel::rowsRemoved, this, changed);
    connect(agents, &QAbstractItemModel::dataChanged, this, changed);
    connect(agents, &QAbstractItemModel::modelReset, this, changed);
}

/// A reset, not a sort: a view does not redraw its section headers for rows that only moved between groups.
void AgentListModel::regroup(const std::function<void()> &change)
{
    beginResetModel();
    change();
    invalidate();
    endResetModel();
    ++m_revision;
    emit groupsChanged();
}

void AgentListModel::setGroupBy(const QString &groupBy)
{
    const QString known = groupBy == QLatin1String("project") || groupBy == QLatin1String("computer") ? groupBy : QStringLiteral("state");
    if (known != m_groupBy) regroup([&] { m_groupBy = known; });
}

void AgentListModel::setColors(const QMap<QString, QString> &colors)
{
    if (colors != m_colors) regroup([&] { m_colors = colors; });
}

QString AgentListModel::keyOf(const Session &s) const
{
    if (s.pinned) return QStringLiteral("Pinned");
    if (m_groupBy == QLatin1String("project")) return QStringLiteral("project:") + folderKey(s.repoPath);
    if (m_groupBy == QLatin1String("computer")) return QStringLiteral("computer:") + (isThisComputer(s.host) ? QStringLiteral("local") : s.host);
    return stateGroup(s.state);
}

QStringList AgentListModel::paths() const
{
    QStringList out;
    for (const Session &s : m_agents->all()) out << folderKey(s.repoPath);
    out.removeDuplicates();
    return out;
}

QString AgentListModel::projectOf(const Session &session) const { return projectName(folderKey(session.repoPath), paths()); }

QString AgentListModel::titleOf(const QString &key) const
{
    if (key.startsWith(QLatin1String("project:"))) return projectName(key.mid(8), paths());
    if (key == QLatin1String("computer:local")) return QStringLiteral("This computer");
    if (key.startsWith(QLatin1String("computer:"))) return key.mid(9);
    return key; // "Pinned" and the states
}

QVariantMap AgentListModel::group(const QString &key) const
{
    const QString kind = key == QLatin1String("Pinned") ? QStringLiteral("pinned")
                       : key.startsWith(QLatin1String("project:")) ? QStringLiteral("project")
                       : key.startsWith(QLatin1String("computer:")) ? QStringLiteral("computer") : QStringLiteral("state");
    const bool project = kind == QLatin1String("project");
    const QString path = project ? key.mid(8) : QString();
    const auto count = std::count_if(m_agents->all().begin(), m_agents->all().end(), [&](const Session &s) { return keyOf(s) == key; });
    return {{"title", titleOf(key)}, {"count", int(count)}, {"kind", kind}, {"path", path}, {"color", project ? m_colors.value(path) : QString()}};
}

QHash<int, QByteArray> AgentListModel::roleNames() const
{
    auto roles = ListFilterModel::roleNames();
    roles.insert(AgentRole::Pinned, "pinned");
    roles.insert(AgentRole::RepoPath, "repoPath");
    roles.insert(AgentRole::ProjectColor, "projectColor");
    roles.insert(AgentRole::Account, "account");
    roles.insert(AgentRole::Running, "running");
    roles.insert(AgentRole::FilesSeen, "filesSeen");
    return roles;
}

QVariant AgentListModel::data(const QModelIndex &index, int role) const
{
    if (role == AgentRole::Group || role == AgentRole::Pinned || role == AgentRole::RepoPath || role == AgentRole::ProjectColor) {
        const int row = mapToSource(index).row();
        if (row < 0) return {};
        const Session &s = m_agents->all().at(row);
        if (role == AgentRole::Group) return keyOf(s);
        if (role == AgentRole::Pinned) return s.pinned;
        if (role == AgentRole::RepoPath) return folderKey(s.repoPath);
        return m_colors.value(folderKey(s.repoPath));
    }
    return ListFilterModel::data(index, role);
}

bool AgentListModel::lessThan(const QModelIndex &left, const QModelIndex &right) const
{
    const Session &a = m_agents->all().at(left.row()), &b = m_agents->all().at(right.row());
    if (a.pinned != b.pinned) return a.pinned;
    if (!a.pinned) {
        const QString ka = keyOf(a), kb = keyOf(b);
        if (ka != kb) {
            if (m_groupBy == QLatin1String("state")) return groupOrder(ka) < groupOrder(kb);
            // Scratch and this computer have no name to sort by: last and first.
            if (m_groupBy == QLatin1String("project")) {
                const bool sa = a.repoPath.isEmpty(), sb = b.repoPath.isEmpty();
                if (sa != sb) return sb;
            } else if (isThisComputer(a.host) != isThisComputer(b.host)) {
                return isThisComputer(a.host);
            }
            const int byTitle = titleOf(ka).compare(titleOf(kb), Qt::CaseInsensitive);
            return byTitle != 0 ? byTitle < 0 : ka < kb;
        }
    }
    if (m_groupBy == QLatin1String("state") && !a.pinned) return AgentTraits::before(a, b);
    if (urgency(a) != urgency(b)) return urgency(a) < urgency(b);
    return a.createdAt > b.createdAt;
}

} // namespace sy

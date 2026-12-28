#include "models/startplan.h"

#include <QRegularExpression>
#include <algorithm>

#include "models/listmodels.h"
#include "models/templates.h"

namespace sy {

namespace {
constexpr int kAsking = 2; // as many suggestions at a time as Core allows
QString slug(const QString &text)
{
    static const QRegularExpression other(QStringLiteral("[^a-z0-9]+")), ends(QStringLiteral("^-+|-+$"));
    return text.toLower().replace(other, QStringLiteral("-")).remove(ends).left(40);
}
} // namespace

QString defaultBranch(const QString &source, const QString &externalId, const QString &title)
{
    // A Slack item's number is an internal id: its title alone names the branch.
    if (source == "slack") return slug(title).isEmpty() ? QStringLiteral("slack") : slug(title);
    static const QRegularExpression other(QStringLiteral("[^A-Za-z0-9._-]+"));
    // An alarm's id is an ARN and a cost's holds the account: neither is put into a branch.
    if (source == "aws") {
        const QString kind = externalId.startsWith(QLatin1String("cost/")) ? QStringLiteral("cost") : QStringLiteral("alarm");
        QString name = slug(title);
        while (name.endsWith('-')) name.chop(1);
        return name.isEmpty() ? kind : kind + '-' + name;
    }
    // A run's id names a server and a user: its number is what says which one it is.
    if (source == "yumdrake") return "run-" + externalId.section('/', -1) + '-' + slug(title);
    return QString(externalId).replace(other, QStringLiteral("-")) + '-' + slug(title);
}

StartPlan::StartPlan(RpcFunction rpc, World world, TemplatesController *templates, QObject *parent)
    : QObject(parent), m_rpc(std::move(rpc)), m_world(std::move(world)), m_templates(templates) {}

StartPlan::Line *StartPlan::line(const QString &id)
{
    for (Line &l : m_lines)
        if (l.item.id == id) return &l;
    return nullptr;
}

const StartPlan::Line *StartPlan::line(const QString &id) const { return const_cast<StartPlan *>(this)->line(id); }

QVariantMap StartPlan::theTemplate() const { return m_template.isEmpty() ? QVariantMap() : m_templates->stored(m_template); }

QString StartPlan::namedFolder() const
{
    const QVariantMap t = theTemplate();
    return t.value("workspace").toString() == "folder" ? t.value("repo_path").toString() : QString();
}

// A folder template's path is a folder, never the repository of a worktree.
QString StartPlan::namedRepo() const
{
    const QVariantMap t = theTemplate();
    return t.value("workspace", "worktree").toString() == "worktree" ? t.value("repo_path").toString() : QString();
}

bool StartPlan::needsRepo() const { return m_workspace == "worktree"; }

bool StartPlan::needsFolder() const { return m_workspace == "folder" && namedFolder().isEmpty(); }

void StartPlan::setWorkspace(const QString &workspace)
{
    if (m_workspace == workspace || !fromWire<WorkspaceKind>(workspace)) return;
    m_workspace = workspace;
    askAgain();
    touch();
}

// At a repository (again): the lines that were not looked at, because the place was another, are looked at now.
void StartPlan::askAgain()
{
    if (needsRepo())
        for (const Line &l : m_lines)
            if (l.included && !m_asked.contains(l.item.id) && !m_toAsk.contains(l.item.id)) m_toAsk << l.item.id;
    ask();
}

void StartPlan::setFolder(const QString &path)
{
    if (m_folder == path) return;
    m_folder = path;
    touch();
}

QString StartPlan::repoOf(const Line &l) const
{
    const QString id = l.item.id;
    if (m_repos.contains(id)) return m_repos.value(id);
    if (const QString path = namedRepo(); needsRepo() && !path.isEmpty()) return path;
    if (m_suggested.contains(id)) return m_suggested.value(id);
    const auto saved = m_world.repos();
    return saved.size() == 1 ? saved.first().path : QString();
}

QString StartPlan::agentOf(const Line &l) const
{
    if (m_agents.contains(l.item.id)) return m_agents.value(l.item.id);
    if (const QString agent = theTemplate().value("agent").toString(); !agent.isEmpty()) return agent;
    // The default of a repository that is not used does not count.
    const QString repo = needsRepo() ? repoOf(l) : QString();
    for (const RepoConfig &r : m_world.repos())
        if (!repo.isEmpty() && r.path == repo) return toWire(r.defaultAgent);
    return toWire(m_world.settings().defaultAgent);
}

QString StartPlan::hostOf(const Line &l) const
{
    if (m_hosts.contains(l.item.id)) return m_hosts.value(l.item.id);
    const QString host = theTemplate().value("host").toString();
    return host.isEmpty() ? QStringLiteral("local") : host;
}

QVariantMap StartPlan::useOf(const Line &l) const
{
    const QVariantMap item{{"source", toWire(l.item.source)}, {"externalId", l.item.externalId}, {"title", l.item.title},
                           {"url", l.item.url}, {"body", l.item.body}};
    return m_templates->use(theTemplate(), item, m_values, false);
}

QString StartPlan::branchOf(const Line &l, const QVariantMap *use) const
{
    if (m_branches.contains(l.item.id)) return m_branches.value(l.item.id);
    if (!m_template.isEmpty())
        if (const QString branch = (use ? *use : useOf(l)).value("branch").toString(); !branch.isEmpty()) return branch;
    return defaultBranch(toWire(l.item.source), l.item.externalId, l.item.title);
}

QString StartPlan::errorOf(const Line &l) const
{
    if (!l.error.isEmpty()) return l.error;
    if (l.sessionId.isEmpty()) return {};
    const auto s = m_world.session(l.sessionId);
    if (!s || s->state != SessionState::Failed) return {};
    return s->failureReason.isEmpty() ? QStringLiteral("The agent could not be set up.") : s->failureReason;
}

QString StartPlan::statusOf(const Line &l) const
{
    if (m_starting.contains(l.item.id)) return QStringLiteral("starting");
    if (!errorOf(l).isEmpty()) return QStringLiteral("failed");
    return l.sessionId.isEmpty() ? QStringLiteral("waiting") : QStringLiteral("started");
}

const StartPlan::View &StartPlan::view() const
{
    if (m_view) return *m_view;
    View view;
    bool any = false, allStarted = true, allReady = true;
    for (const Line &l : m_lines) {
        const QVariantMap use = m_template.isEmpty() ? QVariantMap() : useOf(l);
        const QString status = statusOf(l);
        const QString named = namedFolder();
        const QString folder = m_workspace == "scratch" ? QString() : m_workspace == "folder" ? (!m_folder.trimmed().isEmpty() ? m_folder.trimmed() : named) : repoOf(l).trimmed();
        view.lines << QVariantMap{{"folder", folder}, {"id", l.item.id}, {"ticket", readableId(l.item)}, {"title", l.item.title}, {"agentName", l.agentName},
                                  {"included", l.included}, {"looking", l.looking}, {"repo", repoOf(l)}, {"agent", agentOf(l)},
                                  {"host", hostOf(l)}, {"branch", branchOf(l, &use)}, {"status", status}, {"error", errorOf(l)}};
        if (!l.included) continue;
        for (const QString &name : use.value("blanks").toStringList())
            if (!view.blanks.contains(name)) view.blanks << name;
        any = true;
        if (status != "started") allStarted = false;
        if (status != "waiting" && status != "failed") continue;
        ++view.startCount;
        if (!ready(l, &use)) allReady = false;
    }
    view.canStart = view.startCount > 0 && m_starting.isEmpty() && allReady;
    view.done = any && allStarted;
    m_view = view;
    return *m_view;
}

QStringList StartPlan::open() const
{
    QStringList out;
    for (const Line &l : m_lines) {
        const QString status = statusOf(l);
        if (l.included && (status == "waiting" || status == "failed")) out << l.item.id;
    }
    return out;
}

bool StartPlan::ready(const Line &l, const QVariantMap *use) const
{
    // One that was set up and failed is retried as it was.
    if (!l.sessionId.isEmpty()) return true;
    if (needsRepo() && (repoOf(l).trimmed().isEmpty() || branchOf(l, use).trimmed().isEmpty())) return false;
    if (needsFolder() && m_folder.trimmed().isEmpty()) return false;
    return m_template.isEmpty() || (use ? *use : useOf(l)).value("complete").toBool();
}

void StartPlan::begin(const QStringList &items)
{
    m_attachments.clear();
    m_bundles.clear();
    ++m_plan;
    m_lines.clear();
    m_template.clear();
    m_workspace = QStringLiteral("worktree");
    m_folder.clear();
    m_values.clear();
    m_repos.clear(); m_suggested.clear(); m_agents.clear(); m_hosts.clear(); m_branches.clear();
    m_toAsk.clear();
    m_asked.clear();
    m_starting.clear();
    m_asking = 0;
    for (const QString &id : items) {
        const auto item = m_world.item(id);
        if (!item) continue;
        Line l;
        l.item = *item;
        if (const auto s = item->sessionId.isEmpty() ? std::nullopt : m_world.session(item->sessionId)) {
            l.agentName = s->name;
            l.included = false;
        }
        m_lines << l;
        if (l.included) m_toAsk << id;
    }
    ask();
    touch();
}

void StartPlan::end()
{
    m_toAsk.clear();
    m_lines.clear(); // nothing is worked out for a sheet that is closed
    touch();
}

void StartPlan::ask()
{
    while (m_asking < kAsking && !m_toAsk.isEmpty()) {
        const QString id = m_toAsk.takeFirst();
        Line *l = line(id);
        if (!l || m_repos.contains(id) || !needsRepo() || !namedRepo().isEmpty() || hostOf(*l) != "local") continue;
        l->looking = true;
        m_asked << id;
        ++m_asking;
        m_rpc(QStringLiteral("workspace.suggest"), {{"source_item_id", id}, {"agent", agentOf(*l)}}, [this, id, plan = m_plan](const RpcResult &r) {
            if (plan != m_plan) return;
            --m_asking;
            if (Line *l = line(id)) l->looking = false;
            if (r.ok && !m_repos.contains(id)) {
                const auto answer = WorkspaceSuggestion::fromJson(r.result.toObject());
                const bool sure = answer.confidence == SuggestConfidence::High || answer.confidence == SuggestConfidence::Medium;
                if (answer.primary && sure && answer.problem.isEmpty()) m_suggested.insert(id, answer.primary->path);
            }
            ask();
            touch();
        });
    }
}

void StartPlan::useTemplate(const QString &key)
{
    m_template = key;
    const QVariantMap t = theTemplate();
    m_workspace = t.value("workspace", "worktree").toString(); // the owner may change it after
    askAgain();
    // The template is for all lines: what it names replaces what was chosen line by line.
    if (!namedRepo().isEmpty()) m_repos.clear(); // a folder's path names no repository: what was chosen stays
    if (!t.value("agent").toString().isEmpty()) m_agents.clear();
    if (!t.value("host").toString().isEmpty()) m_hosts.clear();
    touch();
}

void StartPlan::setValue(const QString &blank, const QString &text)
{
    if (m_values.value(blank).toString() == text) return;
    m_values.insert(blank, text);
    touch();
}

void StartPlan::setRepo(const QString &item, const QString &path)
{
    Line *l = line(item);
    // The same path as shown is a choice too: a late suggestion must not replace it.
    if (!l || (m_repos.contains(item) && m_repos.value(item) == path)) return;
    m_repos.insert(item, path);
    l->error.clear();
    touch();
}

void StartPlan::setAgent(const QString &item, const QString &agent) { m_agents.insert(item, agent); touch(); }
void StartPlan::setHost(const QString &item, const QString &host) { m_hosts.insert(item, host); touch(); }

void StartPlan::setBranch(const QString &item, const QString &branch)
{
    Line *l = line(item);
    if (!l || branchOf(*l) == branch) return;
    m_branches.insert(item, branch);
    l->error.clear();
    touch();
}

void StartPlan::setIncluded(const QString &item, bool on)
{
    Line *l = line(item);
    if (!l || l->included == on) return;
    l->included = on;
    if (on && !m_asked.contains(item)) {
        m_toAsk << item;
        ask();
    }
    touch();
}

void StartPlan::start()
{
    // A second click finds them starting and sends nothing.
    if (canStart()) launch(open());
}

void StartPlan::retry(const QString &item)
{
    const Line *l = line(item);
    if (l && open().contains(item) && ready(*l)) launch({item});
}

bool StartPlan::takeAppeared(Line &l)
{
    if (!l.unsure) return false;
    for (const QString &session : m_world.sessionsOf(l.item.id)) {
        if (l.before.contains(session)) continue;
        l.sessionId = session;
        l.unsure = false;
        l.error.clear();
        emit started(l.item.id);
        return true;
    }
    return false;
}

void StartPlan::launch(const QStringList &ids)
{
    for (const QString &id : ids) {
        Line *l = line(id);
        if (takeAppeared(*l)) continue;
        // A late suggestion must not change a line that was sent.
        if (needsRepo() && !m_repos.contains(id)) m_repos.insert(id, repoOf(*l));
        const QString method = l->sessionId.isEmpty() ? QString::fromLatin1(method::SessionsCreate) : QString::fromLatin1(method::SessionsRetry);
        QJsonObject params{{"id", l->sessionId}};
        if (l->sessionId.isEmpty()) {
            const QVariantMap t = theTemplate();
            const QString repo = repoOf(*l), workspace = m_workspace;
            CreateSessionRequest request;
            request.name = l->item.title;
            request.workspace = fromWire<WorkspaceKind>(workspace).value_or(WorkspaceKind::Worktree);
            if (request.workspace == WorkspaceKind::Worktree) {
                request.repoPath = repo.trimmed();
                request.branch = branchOf(*l).trimmed();
                request.baseBranch = t.value("base_branch").toString();
                for (const RepoConfig &r : m_world.repos())
                    if (request.baseBranch.isEmpty() && r.path == repo) request.baseBranch = r.defaultBaseBranch;
            } else if (request.workspace == WorkspaceKind::Folder) {
                const QString named = namedFolder();
                request.folderPath = !m_folder.trimmed().isEmpty() ? m_folder.trimmed() : named; // the owner's own wins over the template's; never some repository's own folder
            }
            request.sourceItemId = id;
            request.agent = agentOf(*l);
            request.host = hostOf(*l);
            if (!m_template.isEmpty()) request.firstPrompt = useOf(*l).value("message").toString();
            const auto &remote = m_world.settings().remoteControl;
            if (request.agent == "claude" && remote) request.remoteControl = t.value("remote_control", *remote).toBool();
            request.attachments = m_attachments;
            request.bundles = m_bundles;
            params = request.toJson();
        }
        l->error.clear();
        l->unsure = false;
        l->before = m_world.sessionsOf(id);
        m_starting.insert(id);
        m_rpc(method, params, [this, id, plan = m_plan](const RpcResult &r) {
            if (plan != m_plan) return;
            m_starting.remove(id);
            if (r.ok) emit started(id); // also when the sheet was closed meanwhile
            if (Line *l = line(id)) {
                if (r.ok) {
                    l->sessionId = r.result.toObject().value("id").toString();
                } else l->unsure = r.sent && r.errorCode == error_code::Disconnected, l->error = r.sent ? QStringLiteral("Not sure whether it started. Look at the agents before you try again.") : r.errorMessage;
            }
            touch();
        });
    }
    touch();
}

} // namespace sy

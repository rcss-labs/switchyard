// Several tickets sent to agents together (docs/superpowers/specs/2026-12-23-tickets-and-templates-design.md,
// section 11): one line each, one template for all, each with its own result.
#pragma once

#include <QHash>
#include <QObject>
#include <QSet>
#include <QStringList>
#include <QVariantList>
#include <functional>
#include <optional>

#include "models/insightcontrollers.h" // RpcFunction
#include "client/wire.h"

namespace sy {

class TemplatesController;

/// The branch an agent of an item gets when nobody names one.
QString defaultBranch(const QString &source, const QString &externalId, const QString &title);

class StartPlan : public QObject {
    Q_OBJECT
    /// {id, ticket, title, agentName, included, looking, repo, folder, agent, host, branch, status, error}; `folder` is
    /// where the agent will work, for the account line. Status is
    /// "waiting", "starting", "started" or "failed".
    Q_PROPERTY(QVariantList lines READ lines NOTIFY changed)
    /// The blanks that no ticket fills, typed once for all lines.
    Q_PROPERTY(QStringList blanks READ blanks NOTIFY changed)
    Q_PROPERTY(QString templateKey READ templateKey NOTIFY changed)
    /// Where all the agents work: "worktree" (a repository each), "folder" (one for all) or "scratch".
    Q_PROPERTY(QString workspace READ workspace NOTIFY changed)
    Q_PROPERTY(bool needsFolder READ needsFolder NOTIFY changed)
    Q_PROPERTY(bool needsRepo READ needsRepo NOTIFY changed)
    Q_PROPERTY(int startCount READ startCount NOTIFY changed)
    Q_PROPERTY(bool canStart READ canStart NOTIFY changed)
    Q_PROPERTY(bool done READ done NOTIFY changed)
public:
    struct World {
        std::function<std::optional<SourceItem>(const QString &)> item;
        std::function<std::optional<Session>(const QString &)> session;
        std::function<QStringList(const QString &item)> sessionsOf;
        std::function<QList<RepoConfig>()> repos;
        std::function<Settings()> settings;
    };
    StartPlan(RpcFunction rpc, World world, TemplatesController *templates, QObject *parent = nullptr);

    QVariantList lines() const { return view().lines; }
    QStringList blanks() const { return view().blanks; }
    QString templateKey() const { return m_template; }
    /// The folder the chosen template names, "" when it names none.
    Q_PROPERTY(QString templateFolder READ templateFolder NOTIFY changed)
    QString templateFolder() const { return namedFolder(); }
    QString workspace() const { return m_workspace; }
    /// Starts at a repository with a worktree; a template sets it, and the owner changes it after that.
    Q_INVOKABLE void setWorkspace(const QString &workspace);
    bool needsRepo() const;
    /// A template for a folder that names none: the owner does, once for all lines.
    bool needsFolder() const;
    Q_INVOKABLE void setFolder(const QString &path);
    /// Files that go to every agent started here.
    Q_INVOKABLE void setAttachments(const QStringList &paths) { m_attachments = paths; }
    /// Archives Core unpacks for every agent started here.
    Q_INVOKABLE void setBundles(const QStringList &paths) { m_bundles = paths; }
    int startCount() const { return view().startCount; }
    bool canStart() const { return view().canStart; }
    bool done() const { return view().done; }
    Q_INVOKABLE QString value(const QString &blank) const { return m_values.value(blank).toString(); }

    /// A new plan for these items; what was asked for another one no longer counts.
    Q_INVOKABLE void begin(const QStringList &items);
    /// The sheet closed: nothing more is asked.
    Q_INVOKABLE void end();
    Q_INVOKABLE void useTemplate(const QString &key);
    Q_INVOKABLE void setValue(const QString &blank, const QString &text);
    Q_INVOKABLE void setRepo(const QString &item, const QString &path);
    Q_INVOKABLE void setAgent(const QString &item, const QString &agent);
    Q_INVOKABLE void setHost(const QString &item, const QString &host);
    Q_INVOKABLE void setBranch(const QString &item, const QString &branch);
    Q_INVOKABLE void setIncluded(const QString &item, bool on);
    /// Starts every line that is not started yet, all at once.
    Q_INVOKABLE void start();
    Q_INVOKABLE void retry(const QString &item);
    /// The sessions, the repositories, the settings or the templates changed; with the sheet closed there is nothing to do.
    void refresh() { if (!m_lines.isEmpty()) touch(); }

signals:
    void changed();
    /// An agent works on this item now.
    void started(const QString &item);

private:
    struct Line {
        SourceItem item;
        bool included = true, looking = false;
        /// The answer to the last start was lost: an agent may be there.
        bool unsure = false;
        QStringList before; ///< the item's agents when it was sent
        QString agentName, sessionId, error;
    };
    /// What the screen reads, worked out once per change: filling a template is work on every ticket's whole text.
    struct View {
        QVariantList lines;
        QStringList blanks;
        int startCount = 0;
        bool canStart = false, done = false;
    };
    const View &view() const;
    void touch() { m_view.reset(); emit changed(); }
    Line *line(const QString &id);
    const Line *line(const QString &id) const;
    QString namedRepo() const;   ///< the repository a template names, when it is for worktrees
    QString namedFolder() const; ///< the folder a template names, when it is for a folder
    void askAgain();
    QString repoOf(const Line &line) const;
    QString agentOf(const Line &line) const;
    QString hostOf(const Line &line) const;
    /// `use` is what `useOf` gives for this line, when the caller has it already.
    QString branchOf(const Line &line, const QVariantMap *use = nullptr) const;
    QVariantMap useOf(const Line &line) const;
    QString statusOf(const Line &line) const;
    QString errorOf(const Line &line) const;
    QStringList open() const;
    bool ready(const Line &line, const QVariantMap *use = nullptr) const;
    void ask();
    void launch(const QStringList &ids);
    bool takeAppeared(Line &line);
    QVariantMap theTemplate() const;

    mutable std::optional<View> m_view;
    RpcFunction m_rpc;
    World m_world;
    TemplatesController *m_templates;
    QList<Line> m_lines;
    QString m_template, m_folder, m_workspace = QStringLiteral("worktree");
    QStringList m_attachments, m_bundles;
    QVariantMap m_values;
    QHash<QString, QString> m_repos, m_suggested, m_agents, m_hosts, m_branches;
    QStringList m_toAsk;
    QSet<QString> m_starting;
    QStringList m_asked; ///< the lines Core was asked about: not again when the place changes back
    int m_asking = 0, m_plan = 0;
};

} // namespace sy

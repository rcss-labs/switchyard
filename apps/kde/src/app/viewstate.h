// What the user was looking at, so quitting and reopening the app puts everything back: the open agent or page,
// the tab of each agent, filters, sidebar width and window geometry. Stored in a small INI file in the user's
// config directory. It holds no secrets and nothing about agents beyond their ids.
#pragma once

#include <QByteArray>
#include <QHash>
#include <QSettings>
#include <QString>
#include <QStringList>
#include <QVariantList>
#include <QVariantMap>

class ViewState {
public:
    explicit ViewState(const QString &filePath);

    QString section() const;                 // "inbox", "settings" or "skills"
    void setSection(const QString &section);
    QString settingsSection() const;
    void setSettingsSection(const QString &section);
    /// The terminals without an AI: id, name and folder of each, nothing else.
    QVariantList terminals() const;
    void setTerminals(const QVariantList &rows);
    QString selectedAgent() const;           // empty when a page (inbox, settings, skills) was open
    void setSelectedAgent(const QString &id);


    QVariantMap inboxFilter() const;         // source, unseenOnly, showDismissed
    void setInboxFilter(const QString &source, bool unseenOnly, bool showDismissed);
    QString groupAgentsBy() const;           // "state", "project" or "computer"
    void setGroupAgentsBy(const QString &groupBy);
    QStringList recentAgents() const;        // the latest last
    void setRecentAgents(const QStringList &ids);
    QString planAgent() const;               // the Plan screen's last pick: "all", "none" or an agent
    void setPlanAgent(const QString &id);
    QString agentSearch() const;
    void setAgentSearch(const QString &text);
    QVariantMap skillFilters() const;        // cli, kind, scope, text
    void setSkillFilters(const QVariantMap &filters);

    /// The Core version the app last restarted itself for after an update; it never does so twice for one version.
    QString relaunchedFor() const;
    void setRelaunchedFor(const QString &version);

    /// The owner has read that OpenCode asks less than the others.
    bool openCodeNoticeSeen() const { return m_settings.value("notices/openCodeAsksLess", false).toBool(); }
    void setOpenCodeNoticeSeen() { m_settings.setValue("notices/openCodeAsksLess", true); }

    /// The owner has read, for this engine, that the conversation is given to its provider.
    bool engineNoticeSeen(const QString &engine) const { return m_settings.value("notices/engine_" + engine, false).toBool(); }
    void setEngineNoticeSeen(const QString &engine) { m_settings.setValue("notices/engine_" + engine, true); }

    QString theme() const;                   // "system", "light" or "dark"
    void setTheme(const QString &theme);

    /// The "Assignee" choice of each Jira board: {kind, id, name} by board id. An empty map forgets it.
    QHash<quint64, QVariantMap> boardAssignees() const;
    void setBoardAssignee(quint64 board, const QVariantMap &choice);

    bool toolsOpen() const;                  // the sidebar's "Tools", closed at first
    void setToolsOpen(bool open);

    int sidebarWidth() const;                // 0 when never set
    void setSidebarWidth(int width);
    QByteArray windowGeometry() const;
    void setWindowGeometry(const QByteArray &geometry);
    void sync() { m_settings.sync(); }

    static QString defaultPath();

private:
    mutable QSettings m_settings;
};

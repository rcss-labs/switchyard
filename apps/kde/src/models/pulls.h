// The pull request of each agent (docs/superpowers/specs/2026-12-23-follow-and-search-design.md, 17): what the panel
// shows, and what is asked of Core while it is shown. Everything from GitHub is outside text.
#pragma once

#include <QHash>
#include <QJsonObject>
#include <QObject>
#include <QSet>
#include <QStringList>
#include <QTimer>
#include <QVariantMap>
#include <functional>
#include <optional>

#include "client/wire.h"
#include "models/insightcontrollers.h" // RpcFunction

namespace sy {

class QuestionsController;

class PullsController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY changed)
    /// Counts changes; read it next to has().
    Q_PROPERTY(int revision READ revision NOTIFY changed)
    /// The agent whose panel is shown: {known, pull, title, ref, branch, chipText, chipTone, problem, notes, checks,
    /// threads, methods, method, state, canMerge, repo, number, base, head, url, sendLabel, busy, note}
    Q_PROPERTY(QVariantMap card READ card NOTIFY changed)
public:
    using SessionLookup = std::function<std::optional<Session>(const QString &)>;
    PullsController(RpcFunction rpc, SessionLookup session, QuestionsController *answers, QObject *parent = nullptr);

    bool supported() const { return m_supported; }
    void setSupported(bool on);
    int revision() const { return m_revision; }
    /// Whether the strip of this agent has "Pull request".
    Q_INVOKABLE bool has(const QString &id) const;
    QVariantMap card() const;
    /// `Session.pull_needs_you`: failed checks, a request for changes, or ready to merge.
    Q_INVOKABLE bool needsOwner(const QString &id) const;
    /// Whether what a `pull_request_*` notice said still holds.
    bool stillTrue(const QString &id, const QString &kind) const;
    /// What did not work for this agent, shown or not.
    Q_INVOKABLE QString noteOf(const QString &id) const { return m_notes.value(id).isEmpty() ? m_getNotes.value(id) : m_notes.value(id); }
    /// The panel of this agent is there; it is asked about only while it is, and the window is shown.
    Q_INVOKABLE void watch(const QString &id);
    Q_INVOKABLE void unwatch(const QString &id);
    void setShown(bool shown);
    void setPollInterval(int ms) { m_poll.setInterval(ms); }
    /// A `PullView`, asked for or from `pull_request_changed`.
    void take(const QJsonObject &view);
    void sessionsChanged();

    Q_INVOKABLE void refresh();
    Q_INVOKABLE void toggleLog(const QString &check);
    Q_INVOKABLE void mark(const QString &id, bool on);
    Q_INVOKABLE void setMethod(const QString &method);
    /// One check or one comment.
    Q_INVOKABLE void sendOne(const QString &id);
    /// What is marked, else everything.
    Q_INVOKABLE void sendMarked();
    /// `id`: the agent whose pull request the owner was shown; `head`: the commit.
    Q_INVOKABLE void ready(const QString &id, const QString &url);
    Q_INVOKABLE void merge(const QString &id, const QString &method, const QString &head);
    /// Follow this pull request for the agent; empty forgets it.
    Q_INVOKABLE void setUrl(const QString &id, const QString &url);

signals:
    void changed();
    /// The agent's pull request is the one that was given: open its panel.
    void urlSet(const QString &id);
    /// What is known of this agent's pull request changed.
    void viewChanged(const QString &id);
    /// Its panel was opened.
    void opened(const QString &id);

private:
    struct Log { QString state, text, step; bool truncated = false; };
    void bump();
    void load(bool refresh);
    void poll();
    void send(const QStringList &checks, const QStringList &threads, bool all);
    void request(const QString &method, const QJsonObject &params, const QString &id);
    QJsonObject pullOf(const QString &id) const;
    QString logKey(const QString &check) const;

    RpcFunction m_rpc;
    SessionLookup m_session;
    QuestionsController *m_answers;
    bool m_supported = false, m_shown = true;
    int m_revision = 0;
    QString m_id, m_method;
    QHash<QString, QJsonObject> m_views;
    QHash<QString, Log> m_logs;
    QSet<QString> m_open, m_marked, m_busy;
    QHash<QString, QString> m_notes;
    QHash<QString, int> m_changes;      // times the followed pull request was set: an older answer is for another
    QHash<QString, QString> m_getNotes; // why reading failed; gone with the next read that works
    QTimer m_poll;
};

} // namespace sy

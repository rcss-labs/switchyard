// The instruments on agents (docs/superpowers/specs/2026-12-24-agent-insight-design.md): branches of all agents, the
// files an agent saw, what it sees of tools and accounts, what agents left running, and log bundles. Each shows nothing
// without its capability, reads only while somebody looks, and says "not known" where Core left a figure out. Nothing
// here limits an agent. Every text from Core is from outside and is shown as plain text.
#pragma once

#include <QHash>
#include <QJsonArray>
#include <QJsonObject>
#include <QSet>
#include <QTimer>
#include <QVariantList>
#include <QVariantMap>

#include "models/copies.h" // CopyIds, RpcFunction, AgentLookup

namespace sy {

class AnswerTerminals;

class Instrument : public QObject {
    Q_OBJECT
    // Its own signal: the strip of panels is built from it and must not be rebuilt at every reading.
    Q_PROPERTY(bool supported READ supported NOTIFY supportedChanged)
    Q_PROPERTY(int revision READ revision NOTIFY changed) // for the invokables
public:
    Instrument(RpcFunction rpc, AgentLookup session, QObject *parent = nullptr)
        : QObject(parent), m_rpc(std::move(rpc)), m_session(std::move(session)) {}
    bool supported() const { return m_supported; }
    int revision() const { return m_revision; }
    /// At every connection: what is on screen is read again.
    void setSupported(bool on);

signals:
    void changed();
    void supportedChanged();

protected:
    /// Reads what is on screen; nothing when nobody looks.
    virtual void reload() {}
    void bump() { ++m_revision; emit changed(); }
    QString agentName(const QString &id) const;

    RpcFunction m_rpc;
    AgentLookup m_session;
    bool m_supported = false;

private:
    int m_revision = 0;
};

/// A screen that is a list of rows keyed by id.
class ListInstrument : public Instrument {
    Q_OBJECT
    Q_PROPERTY(QVariantMap view READ view NOTIFY changed)
    Q_PROPERTY(QAbstractItemModel *rowIds READ rowIds CONSTANT)
public:
    using Instrument::Instrument;
    QAbstractItemModel *rowIds() { return &m_ids; }
    virtual QVariantMap view() const { return m_view; }
    /// The row of this id; empty when it is gone.
    Q_INVOKABLE QVariantMap item(const QString &id) const { return m_items.value(id); }

protected:
    void show(const QList<QVariantMap> &rows);
    QVariantMap m_view;

private:
    CopyIds m_ids;
    QHash<QString, QVariantMap> m_items;
};

/// The Branches screen (`branches.list`).
/// The path to open a file of an agent's folder in the log reader; empty when it is not one that holds text.
QString readablePath(const QString &folder, const QString &path);

class BranchesController : public ListInstrument {
    Q_OBJECT
public:
    BranchesController(RpcFunction rpc, AgentLookup session, QObject *parent = nullptr);
    Q_INVOKABLE void setShown(bool shown);
    /// "" (what needs the owner first), "agent", "branch", "base", "changes" or "commit".
    Q_INVOKABLE void setSort(const QString &column);
    Q_INVOKABLE void fetch(const QString &id);
    Q_INVOKABLE void copyBranch(const QString &id) const;
    void reload() override;

private:
    void rebuild();
    void take(const QJsonObject &o);

    QTimer m_timer;
    bool m_shown = false, m_loaded = false;
    int m_asked = 0, m_taken = 0;
    QString m_sort, m_error;
    QSet<QString> m_fetching;                 // repo rows whose `branches.fetch` is out
    QHash<QString, QString> m_fetchProblems; // until Fetch is pressed again
    QJsonObject m_data;
};

/// "Left running" on the Machine screen (`running.list`).
class RunningController : public ListInstrument {
    Q_OBJECT
public:
    RunningController(RpcFunction rpc, AgentLookup session, QObject *parent = nullptr);
    Q_INVOKABLE void setShown(bool shown);
    /// Ends exactly this row; no question is asked.
    Q_INVOKABLE void stop(const QString &id, bool force = false);
    Q_INVOKABLE void copyAddress(const QString &id) const;
    void reload() override;
    /// While the pointer is over the rows: they keep their places, so that Stop is not under another row.
    Q_INVOKABLE void setHeld(bool held);

private:
    void rebuild();
    void take(const QJsonObject &o);

    QTimer m_timer;
    bool m_shown = false, m_loaded = false, m_held = false;
    int m_asked = 0, m_taken = 0;
    QString m_error;
    QJsonObject m_data;
    /// The rows as they were last shown, in that order.
    QList<QJsonObject> m_placed;
    QSet<QString> m_stopping;
    QHash<QString, QString> m_problems;
    /// Rows that had already ended when Stop was clicked: they stay, and say so, until the screen is left.
    QHash<QString, QJsonObject> m_ended;
};

/// The Files panel of the agent on screen (`sessions.files`).
class FilesController : public ListInstrument {
    Q_OBJECT
public:
    FilesController(RpcFunction rpc, AgentLookup session, QObject *parent = nullptr);
    Q_INVOKABLE void showFor(const QString &agent, bool shown);
    /// "near", "given" or "all".
    Q_INVOKABLE void setAgainst(const QString &against);
    Q_INVOKABLE void setQuery(const QString &query);
    Q_INVOKABLE void copyPath(const QString &id) const;
    void reload() override;
    void sessionChanged(const Session &session);

private:
    void rebuild();

    QTimer m_typing;
    bool m_shown = false, m_loaded = false;
    int m_asked = 0;
    QString m_agent, m_against = QStringLiteral("near"), m_query, m_error;
    QJsonObject m_data, m_counts;
};

/// The tools, `PATH` and variables of the agent on screen (`sessions.toolbox`). Only names of variables exist here.
class ToolboxController : public Instrument {
    Q_OBJECT
    Q_PROPERTY(QVariantMap view READ view NOTIFY changed)
public:
    using Instrument::Instrument;
    QVariantMap view() const;
    Q_INVOKABLE void showFor(const QString &agent, bool shown);
    Q_INVOKABLE void lookAgain() { ask(true); }
    Q_INVOKABLE void refreshPath();
    void reload() override { ask(false); }
    void toolboxChanged(const QString &agent);

private:
    void ask(bool refresh);

    bool m_shown = false, m_pathTaken = false;
    int m_asked = 0;
    QString m_agent, m_error;
    QJsonObject m_data;
};

/// Which account an agent works in (`sessions.account`, `accounts.preview`, `Session.account`).
class AccountController : public Instrument {
    Q_OBJECT
    Q_PROPERTY(QVariantMap view READ view NOTIFY changed)
public:
    AccountController(RpcFunction rpc, AgentLookup session, QObject *parent = nullptr);
    /// {loaded, error, lines: [{label, text}], account, notes}
    QVariantMap view() const;
    Q_INVOKABLE void showFor(const QString &agent, bool shown);
    Q_INVOKABLE void lookAgain() { ask(true, true); }
    /// Every minute while the account is on show.
    void tick();
    /// What a new agent would work as: {loaded, account, askable}. An empty computer or repository is fine.
    Q_INVOKABLE QVariantMap previewOf(const QString &repo, const QString &host) const;
    Q_INVOKABLE void previewFor(const QString &repo, const QString &host, bool askAws = false);
    /// The short marks of an account: [{key, text, name, colour}]; `marks` are the owner's names and colours.
    Q_INVOKABLE QVariantList marks(const QVariantMap &account, const QVariantList &marks) const;
    void reload() override { ask(false, false); }

private:
    void ask(bool refresh, bool askAws);

    QTimer m_timer;
    bool m_shown = false, m_askingAws = false;
    QSet<QString> m_previewAskingAws;
    int m_asked = 0;
    QString m_agent, m_error;
    QJsonObject m_data;
    /// By repository and computer: several lines of one sheet ask at once.
    QHash<QString, QJsonObject> m_previews;
    QHash<QString, int> m_previewAsked;
};

/// The log bundles of the agent on screen (`bundles.*`, the event `bundle_changed`).
class BundlesController : public ListInstrument {
    Q_OBJECT
public:
    BundlesController(RpcFunction rpc, AgentLookup session, std::function<bool(const QString &)> asking, QObject *parent = nullptr);
    void setTerminals(AnswerTerminals *terminals) { m_terminals = terminals; }
    /// A name Core unpacks, or gives as it is.
    static bool isBundle(const QString &path);
    Q_INVOKABLE void showFor(const QString &agent, bool shown);
    /// `onHost`: a path on the agent's own computer.
    Q_INVOKABLE void add(const QString &agent, const QString &path, bool onHost = false);
    Q_INVOKABLE void fromTicket(const QString &agent, const QString &item, const QString &attachment);
    Q_INVOKABLE void cancel(const QString &id) { change("bundles.cancel", id); }
    Q_INVOKABLE void remove(const QString &id) { change("bundles.remove", id); }
    /// Types what Core says of the bundle into the agent's terminal, without Return.
    Q_INVOKABLE void tell(const QString &id);
    Q_INVOKABLE void copyPath(const QString &id) const;
    void reload() override;
    void bundleChanged(const QJsonObject &data);

private:
    void rebuild();
    void read(const QString &agent);
    void change(const char *method, const QString &id);
    void took(const QString &agent, const QJsonObject &bundle);
    void given(const QString &agent, const QJsonObject &bundle);
    void fail(const QString &agent, const QString &problem);
    void succeeded(const QString &agent, int sent);
    void tellAgent(const QString &agent, const QString &id);

    std::function<bool(const QString &)> m_asking;
    AnswerTerminals *m_terminals = nullptr;
    bool m_shown = false;
    QString m_agent;
    QHash<QString, QList<QJsonObject>> m_bundles; // by agent
    QHash<QString, QString> m_problems;           // by agent
    QHash<QString, int> m_problemAt;              // when each was said, in the order of the requests
    int m_sequence = 0;
    QHash<QString, QString> m_toTell;             // bundle id to agent: given here, the agent not yet told
};

} // namespace sy

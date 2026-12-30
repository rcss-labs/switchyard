// Routines (docs/api.md, "Routines"): agents that start by themselves at set times. The list, the form's words and
// what it sends, and the yes or no to what an agent proposed. Names and prompts can come from an agent: plain text.
#pragma once

#include <QHash>
#include <QJsonObject>
#include <QSet>
#include <QVariantList>
#include <QVariantMap>

#include "models/plan.h" // PlanRows, RpcFunction

namespace sy {

class ServersController;

class RoutinesController : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool supported READ supported NOTIFY supportedChanged)
    Q_PROPERTY(sy::PlanRows *rows READ rows CONSTANT)
    Q_PROPERTY(QString error READ error NOTIFY changed)
    Q_PROPERTY(bool loaded READ loaded NOTIFY changed)
    /// Why the saved connections could not be read; empty when they could.
    Q_PROPERTY(QString connectionsError READ connectionsError NOTIFY changed)
    /// What Core could not read of its routines (`routines.problem`).
    Q_PROPERTY(QString coreProblem READ coreProblem NOTIFY changed)
    /// How many proposals wait for a yes or a no.
    Q_PROPERTY(int proposals READ proposals NOTIFY changed)
    /// The routine a notice led to; empty otherwise.
    Q_PROPERTY(QString focused READ focused NOTIFY focusedChanged)
public:
    struct Deps {
        ServersController *saved = nullptr;
        std::function<QString(const QString &)> kindName; // of an agent's wire word
        std::function<bool(const QString &)> hasSession;
        std::function<QString()> scratchRoot, defaultAgent;
    };
    RoutinesController(RpcFunction rpc, Deps deps, QObject *parent = nullptr);

    bool supported() const { return m_supported; }
    void setSupported(bool on);
    PlanRows *rows() { return &m_rows; }
    QString error() const { return m_error; }
    bool loaded() const { return m_loaded; }
    int proposals() const;
    QString connectionsError() const;
    QString coreProblem() const { return m_coreProblem; }
    /// Reads the routines and the saved connections again.
    Q_INVOKABLE void retry();
    QString focused() const { return m_focused; }

    void reload();
    /// What the rows say of connections and agents changed.
    void rebuild();
    /// A notice named a routine: its row is shown, the one with a proposal first.
    void focus(const QString &name);
    Q_INVOKABLE void unfocus();

    Q_INVOKABLE void enable(const QString &id, bool on);
    Q_INVOKABLE void runNow(const QString &id);
    Q_INVOKABLE void remove(const QString &id);
    /// `at` is that of the proposal on screen: Core takes only the one that was shown.
    Q_INVOKABLE void approve(const QString &id, const QString &at);
    Q_INVOKABLE void reject(const QString &id, const QString &at);
    Q_INVOKABLE void showRuns(const QString &id, bool on);
    /// The words of the question before a routine is deleted.
    Q_INVOKABLE QString deleteQuestion(const QString &id) const;
    /// The approved routines that use a saved connection, by name.
    Q_INVOKABLE QStringList usedBy(const QString &connection) const;

    // ---- the form. {id, name, prompt, repeats, weekdays, times, date, time, agent, host, place, repoPath, baseBranch,
    // folder, connections, remoteControl (only once chosen)}
    /// What the form holds for a routine; a new one for an empty id.
    Q_INVOKABLE QVariantMap draft(const QString &id) const;
    /// Why it cannot be saved; empty when it can. Core refuses the same, and more.
    Q_INVOKABLE QString problem(const QVariantMap &form) const;
    /// What `routines.save` sends.
    Q_INVOKABLE QVariantMap input(const QVariantMap &form) const;
    /// The saved connections as the form offers them: [{id, label, checked, blocked, note}], a chosen one that is gone too.
    Q_INVOKABLE QVariantList choices(const QStringList &chosen, bool remote) const;
    /// A database is chosen with the server it goes through, which stays while the database is chosen.
    Q_INVOKABLE QStringList toggled(const QStringList &chosen, const QString &id) const;
    Q_INVOKABLE int newSave() { return ++m_saves; }
    Q_INVOKABLE void save(int number, const QVariantMap &form);

signals:
    void supportedChanged();
    void changed();
    void focusedChanged();
    void saved(int number);
    void refused(int number, const QString &message);

private:
    QJsonObject byId(const QString &id) const;
    QJsonObject savedById(const QString &id) const;
    QStringList neededBy(const QStringList &chosen, const QString &id) const;
    bool connectionsKnown() const;
    QString connectionWords(const QString &id) const;
    QString place(const QJsonObject &input) const;
    QVariantList approval(const QJsonObject &proposed, const QJsonObject &approved) const;
    QVariantMap runOf(const QJsonObject &run, const QString &heading) const;
    void change(const QString &id, const char *method, const QJsonObject &params);
    void loadRuns(const QString &id);

    RpcFunction m_rpc;
    Deps m_deps;
    bool m_supported = false, m_loaded = false;
    int m_asked = 0, m_taken = 0, m_saves = 0;
    QString m_error, m_wanted, m_focused, m_coreProblem;
    QJsonArray m_list;
    QHash<QString, QJsonArray> m_runs; // by routine
    QSet<QString> m_open, m_busy;
    QHash<QString, QString> m_problems;
    PlanRows m_rows;
};

} // namespace sy

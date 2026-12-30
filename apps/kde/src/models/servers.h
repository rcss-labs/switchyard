// The servers of an agent (docs/api.md, "Servers"): the list Core keeps, and what the owner asks of it. Read only while
// the panel is on screen. A password goes from the form into one call and is kept nowhere; none ever comes back.
#pragma once

#include <QJsonObject>
#include <QProcess>
#include <QSet>
#include <QVariantMap>

#include "models/instruments.h"
#include "models/plan.h" // PlanRows

namespace sy {

class ServersController : public Instrument {
    Q_OBJECT
    Q_PROPERTY(sy::PlanRows *rows READ rows CONSTANT)
    /// `loaded`, `error`, `computer`, `secretStore`, `usable`, `note`, `protocols`, `hasRdpProgram`, `updateCommand`.
    Q_PROPERTY(QVariantMap view READ view NOTIFY changed)
public:
    /// `saved`: the connections of Settings, which are no agent's (`saved_servers.*`, docs/api.md "Routines"). Once
    /// Core has them they are read and kept current: routines choose from them.
    ServersController(RpcFunction rpc, AgentLookup session, QObject *parent = nullptr, bool saved = false);
    ~ServersController() override;

    PlanRows *rows() { return &m_rows; }
    /// The list as Core sent it, and whether it was read.
    QJsonArray list() const { return m_answer.value("servers").toArray(); }
    bool loaded() const { return m_loaded; }
    QVariantMap view() const;
    Q_INVOKABLE void showFor(const QString &agent, bool shown);
    void serversChanged(const QString &agent);
    void reload() override;

    /// `form`: id (none for a new one), name, protocol, address, port and user as typed, auth, keyFile. `secret` is sent
    /// only when typed. Answers by `saved` or `refused`; `andTry` tries the saved server.
    /// A number for the next save, by which its answer is known.
    Q_INVOKABLE int newSave() { return ++m_saves; }
    Q_INVOKABLE void save(int number, const QVariantMap &form, const QString &secret, bool forgetSecret, bool andTry);
    /// A database: `form` also has database, through, mode, caName, caText, profile, region, seconds, rows and hide
    /// (words separated by commas). The same number and answers as `save`.
    Q_INVOKABLE void saveDatabase(int number, const QVariantMap &form, const QString &secret, bool forgetSecret, bool andTry);
    /// What the form of a database offers, as [{id, label}].
    Q_INVOKABLE QVariantList signInWays(const QString &kind) const;
    Q_INVOKABLE QVariantList certificateWays(const QString &through, const QString &auth) const;
    /// A CA file as chosen: {name, text}, or {error}. The text goes into the save and is never shown.
    Q_INVOKABLE QVariantMap readCa(const QString &path) const;
    /// Core has the capability `databases`; without it none is offered.
    void setDatabases(bool on);
    /// Core keeps the saved password of a database only while its kind and its way of signing in stay.
    Q_INVOKABLE bool keepsSecret(const QString &id, const QString &protocol, const QString &auth) const;
    Q_INVOKABLE void tryServer(const QString &id);
    /// The fingerprint that was on screen: Core accepts that one only.
    Q_INVOKABLE void acceptKey(const QString &id, const QString &fingerprint);
    Q_INVOKABLE void remove(const QString &id);
    /// RDP: asks Core what to run and runs it here.
    Q_INVOKABLE void open(const QString &id);

signals:
    void saved(int number);
    /// `field` is "name", "protocol", "address", "port", "user", "auth", "keyFile", "secret", "database",
    /// "tls", "through", "aws", "limits", "hide" or "" for none of them.
    void refused(int number, const QString &field, const QString &message);

private:
    QString keyOf(const QString &id) const { return m_agent + '/' + id; }
    QJsonObject byId(const QString &id) const;
    /// The database protocols that Core offers and this app can fill in.
    QStringList databaseProtocols() const;
    bool portOf(int number, const QString &typed, QJsonObject &server);
    void submit(int number, const QString &id, const QString &name, const QJsonObject &params, bool andTry);
    void send(const QString &method, const QString &id, QJsonObject params);
    /// The method and params of this owner: an agent's `servers.*`, or `saved_servers.*` without one.
    void call(const char *method, QJsonObject params, std::function<void(const RpcResult &)> done);
    void take(const QString &agent, int asked, const QJsonObject &answer);
    void rebuild();
    void run(const QString &key, const QStringList &argv);

    QString m_agent, m_error;
    const bool m_saved;
    bool m_shown = false, m_loaded = false, m_databases = false;
    int m_asked = 0, m_taken = 0, m_saves = 0;
    QJsonObject m_answer;
    /// By agent/server: a request is out (one at a time), a try is under way, a desktop was just started.
    QSet<QString> m_busy, m_trying;
    QHash<QString, int> m_opening; // the number of the open that holds the button
    int m_openings = 0;
    QHash<QString, QString> m_states; // by agent/server: as it was last seen
    QHash<QString, QString> m_problems; // by agent/server: what was refused, until the next thing asked of it
    QList<QProcess *> m_programs;
    PlanRows m_rows;
};

} // namespace sy

// The servers of an agent in the fake Core (docs/api.md, "Servers"): invented machines, and no connection to any.
#include "fakedaemon.h"

#include <QDateTime>
#include <QJsonArray>

namespace {
const char *const kOld = "SHA256:Bta5dGXHsid8pl8wqy/jg5nNDGLrGsAQqbt5u+yc1w0";

QJsonObject keyPrint(const QString &type, const QString &fingerprint)
{
    return {{"key_type", type}, {"fingerprint", fingerprint}, {"at", "2026-12-26T10:00:00Z"}};
}
QJsonObject answerOf(const QJsonArray &servers = {})
{
    return {{"servers", servers}, {"protocols", QJsonArray{"ssh", "rdp"}}, {"computer", "this computer"}, {"secret_store", "KWallet"},
            {"usable", true}, {"rdp_program", QJsonObject{{"name", "FreeRDP"}, {"takes_password", true}}}};
}
QJsonObject server(const QString &id, const QString &name, const QString &protocol, const QString &address, const QString &user,
                   const QString &auth, const QString &state)
{
    QJsonObject s{{"id", id}, {"name", name}, {"protocol", protocol}, {"address", address}, {"auth", auth}, {"has_secret", auth == "password"},
                  {"host_key", QJsonObject{{"state", "accepted"}, {"accepted", keyPrint("ssh-ed25519", kOld)}}}, {"state", state}, {"revision", 1}};
    if (!user.isEmpty()) s.insert("user", user);
    if (state == "ready") s.insert("worked_at", QDateTime::currentDateTimeUtc().toString(Qt::ISODate));
    return s;
}
}

void FakeDaemon::seedServers(const QString &session)
{
    QJsonObject build = server("v2", "build", "ssh", "192.0.2.17", "", "own", "needs_you");
    build.insert("port", 2222);
    build.insert("host_key", QJsonObject{{"state", "offered"}, {"offered", keyPrint("ssh-ed25519", kOld)}});
    build.insert("problem", QJsonObject{{"kind", "host_key_new"}, {"text", "Check the server's key."}});
    QJsonObject legacy = server("v4", "legacy", "ssh", "legacy.example", "root", "password", "needs_you");
    legacy.insert("problem", QJsonObject{{"kind", "refused"}, {"text", "The server refused the password."}});
    QJsonObject desk = server("v3", "win-desk", "rdp", "win1.example", "CORP\\sam", "password", "ready");
    desk.insert("host_key", QJsonObject{{"state", "accepted"}, {"accepted", keyPrint("x509", "3F:9A:11:C0:7B:52:0E:44:9D:21:6A:F8:13:BC:5E:70:8C:2A:DE:91:04:77:B3:6F:E2:58:CD:19:A6:30:FB:8D")}});
    serverLists.insert(session, answerOf({server("v1", "db1", "ssh", "db1.example", "deploy", "password", "ready"), build, desk, legacy}));
    if (!capabilities.contains("servers")) capabilities << "servers";
}

void FakeDaemon::serversChanged(const QString &session)
{
    m_server.pushEvent({{"type", "servers_changed"}, {"data", QJsonObject{{"session_id", session}}}});
}

void FakeDaemon::setServer(const QString &session, const QString &id, const QJsonObject &changes)
{
    QJsonObject list = serverLists.value(session);
    QJsonArray servers = list.value("servers").toArray();
    for (int i = 0; i < servers.size(); ++i) {
        QJsonObject s = servers.at(i).toObject();
        if (s.value("id").toString() != id) continue;
        for (auto it = changes.begin(); it != changes.end(); ++it)
            if (it.value().isNull()) s.remove(it.key());
            else s.insert(it.key(), it.value());
        servers.replace(i, s);
    }
    list.insert("servers", servers);
    serverLists.insert(session, list);
}

void FakeDaemon::installServers()
{
    const auto listOf = [this](const QJsonObject &p) {
        const QString session = p.value("session_id").toString();
        if (!serverLists.contains(session)) serverLists.insert(session, answerOf());
        return serverLists.value(session);
    };
    m_server.setHandler("servers.list", [listOf](const QJsonObject &p) { return FakeReply::ok(listOf(p)); });
    m_server.setHandler("servers.save", [this, listOf](const QJsonObject &p) {
        serverSaves << p;
        if (serverSaveDeferred) return FakeReply::defer();
        if (serverSaveFailure) {
            FakeReply refusal = FakeReply::error(serverSaveFailure->first, serverSaveFailure->second);
            if (!serverSaveField.isEmpty()) refusal.errorData = QJsonObject{{"field", serverSaveField}};
            return refusal;
        }
        QJsonObject list = listOf(p);
        QJsonArray servers = list.value("servers").toArray();
        QJsonObject saved = p.value("server").toObject();
        const QString id = saved.value("id").toString();
        int at = -1;
        for (int i = 0; i < servers.size(); ++i)
            if (servers.at(i).toObject().value("id").toString() == id) at = i;
        const QJsonObject before = at < 0 ? QJsonObject() : servers.at(at).toObject();
        if (at < 0) saved.insert("id", QStringLiteral("v%1").arg(++m_nextId));
        const bool kept = before.value("has_secret").toBool() && before.value("auth") == saved.value("auth") && !p.value("forget_secret").toBool();
        saved.insert("has_secret", p.contains("secret") || kept);
        saved.insert("host_key", at < 0 ? QJsonObject{{"state", "none"}} : before.value("host_key").toObject());
        saved.insert("state", "new");
        saved.insert("revision", before.value("revision").toInt() + 1);
        if (at < 0) servers << saved;
        else servers.replace(at, saved);
        list.insert("servers", servers);
        serverLists.insert(p.value("session_id").toString(), list);
        return FakeReply::ok(list);
    });
    m_server.setHandler("servers.remove", [this, listOf](const QJsonObject &p) {
        serverRemovals << p;
        QJsonObject list = listOf(p);
        QJsonArray kept;
        for (const auto &s : list.value("servers").toArray())
            if (s.toObject().value("id") != p.value("id")) kept << s;
        list.insert("servers", kept);
        serverLists.insert(p.value("session_id").toString(), list);
        return FakeReply::ok(list);
    });
    m_server.setHandler("servers.accept_key", [this, listOf](const QJsonObject &p) {
        serverAccepts << p;
        if (serverAcceptDeferred) return FakeReply::defer();
        const QString session = p.value("session_id").toString(), id = p.value("id").toString();
        for (const auto &value : listOf(p).value("servers").toArray()) {
            const QJsonObject s = value.toObject();
            if (s.value("id").toString() != id) continue;
            const QJsonObject offered = s.value("host_key").toObject().value("offered").toObject();
            if (offered.value("fingerprint") != p.value("fingerprint")) return FakeReply::error(-32005, "The server shows another key now.");
            setServer(session, id, {{"host_key", QJsonObject{{"state", "accepted"}, {"accepted", offered}}}, {"state", "new"}, {"problem", QJsonValue::Null}});
        }
        return FakeReply::ok(serverLists.value(session));
    });
    m_server.setHandler("servers.try", [this, listOf](const QJsonObject &p) {
        serverTries << p;
        if (serverTryFailure) return FakeReply::error(serverTryFailure->first, serverTryFailure->second);
        if (tryDeferred) return FakeReply::defer();
        listOf(p);
        const QString session = p.value("session_id").toString();
        setServer(session, p.value("id").toString(), {{"state", "ready"}, {"problem", QJsonValue::Null}, {"worked_at", QDateTime::currentDateTimeUtc().toString(Qt::ISODate)}});
        return FakeReply::ok(serverLists.value(session));
    });
    m_server.setHandler("servers.open", [this](const QJsonObject &p) {
        serverOpens << p;
        if (serverOpenFailure) return FakeReply::error(serverOpenFailure->first, serverOpenFailure->second);
        return FakeReply::ok(QJsonObject{{"argv", QJsonArray::fromStringList(serverOpenArgv)}});
    });
}

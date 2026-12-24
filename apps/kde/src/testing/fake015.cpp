// The instruments on agents of the fake Core (docs/api.md, "Instruments on agents"). The answers are the fixtures the
// real Core is tested against; only the agents' ids are those of the demo.
#include "fakedaemon.h"

#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>

#include "client/wire.h"

using namespace sy;

namespace {
QJsonDocument fixture(const char *name)
{
    QFile file(QStringLiteral(SY_FIXTURES "/%1.json").arg(QLatin1String(name)));
    if (!file.open(QIODevice::ReadOnly)) qFatal("no fixture %s", name);
    QByteArray text = file.readAll();
    text.replace("\"s-checkout\"", "\"s1\"").replace("\"s-search\"", "\"s3\"").replace("\"s-slow\"", "\"s2\"");
    return QJsonDocument::fromJson(text);
}
}

void FakeDaemon::seedInsight()
{
    capabilities << "branches" << "files_seen" << "toolbox" << "running" << "bundles" << "account";
    branches = fixture("branches").object();
    seenFiles = fixture("files_seen").object();
    // The fixture shows a list that cannot be told and was set aside; the demo has one that can.
    seenFiles.remove("never_known");
    seenFiles.remove("notes");
    toolbox = fixture("toolbox").object();
    running = fixture("running").object();
    account = fixture("account").object();
    bundles.clear();
    for (const auto &b : fixture("bundles").array()) bundles << b.toObject();
    if (auto s = sessions.find("s1"); s != sessions.end()) {
        s->files = QJsonObject{{"read", 2}, {"changed", 2}};
        s->running = 2;
        s->account = account;
    }
}

void FakeDaemon::pushBundle(const QString &session, const QJsonObject &bundle)
{
    bool known = false;
    for (QJsonObject &b : bundles)
        if (b.value("id") == bundle.value("id")) b = bundle, known = true;
    if (!known) bundles << bundle;
    m_server.pushEvent({{"type", "bundle_changed"}, {"data", QJsonObject{{"session_id", session}, {"bundle", bundle}}}});
}

void FakeDaemon::installInsight()
{
    auto list = [this] {
        QJsonArray out;
        for (const QJsonObject &b : std::as_const(bundles)) out << b;
        return out;
    };
    m_server.setHandler("branches.list", [this](const QJsonObject &) {
        return branchesDeferred ? FakeReply::defer() : FakeReply::ok(branches);
    });
    m_server.setHandler("branches.fetch", [this](const QJsonObject &p) {
        fetches << p;
        return FakeReply::ok(branches);
    });
    m_server.setHandler("sessions.files", [this](const QJsonObject &p) {
        fileAsks << p;
        return FakeReply::ok(seenFiles);
    });
    m_server.setHandler("sessions.toolbox", [this](const QJsonObject &p) {
        toolboxAsks << p;
        return FakeReply::ok(toolbox);
    });
    m_server.setHandler("agents.refresh_path", [this](const QJsonObject &p) {
        pathRefreshes << p;
        return FakeReply::ok(QJsonObject());
    });
    m_server.setHandler("running.list", [this](const QJsonObject &) { return FakeReply::ok(running); });
    m_server.setHandler("running.stop", [this](const QJsonObject &p) {
        stops << p;
        if (stopFailure) return FakeReply::error(stopFailure->first, stopFailure->second);
        if (stopDeferred) return FakeReply::defer();
        QJsonArray rows;
        for (const auto &row : running.value("rows").toArray())
            if (row.toObject().value("id") != p.value("id")) rows << row;
        running.insert("rows", rows);
        return FakeReply::ok(running);
    });
    m_server.setHandler("bundles.add", [this](const QJsonObject &p) {
        bundleAdds << p;
        if (bundleFailure) return FakeReply::error(bundleFailure->first, bundleFailure->second);
        if (bundleDeferred) return FakeReply::defer();
        QJsonObject b{{"id", "new"}, {"name", "new"}, {"path", ".switchyard/bundles/new"}, {"state", "unpacking"}, {"files", 0}, {"bytes", 0}};
        bundles << b;
        return FakeReply::ok(b);
    });
    m_server.setHandler("bundles.from_ticket", [this](const QJsonObject &p) {
        bundleAdds << p;
        if (bundleDeferred) return FakeReply::defer();
        QJsonObject b{{"id", "ticket"}, {"name", "ticket"}, {"path", ".switchyard/bundles/ticket"}, {"state", "unpacking"}, {"files", 0}, {"bytes", 0}};
        bundles << b;
        return FakeReply::ok(b);
    });
    m_server.setHandler("bundles.list", [list](const QJsonObject &) { return FakeReply::ok(list()); });
    auto without = [this, list](const QJsonObject &p) {
        bundles.removeIf([&](const QJsonObject &b) { return b.value("id") == p.value("id"); });
        return FakeReply::ok(list());
    };
    m_server.setHandler("bundles.cancel", without);
    m_server.setHandler("bundles.remove", without);
    m_server.setHandler("bundles.told", [](const QJsonObject &) {
        return FakeReply::ok(QJsonObject{{"type", QJsonArray{QJsonObject{{"paste", "The bundle is in .switchyard/bundles/new."}}}}});
    });
    m_server.setHandler("sessions.account", [this](const QJsonObject &p) {
        accountAsks << p;
        return FakeReply::ok(account);
    });
    m_server.setHandler("accounts.preview", [this](const QJsonObject &p) {
        previewAsks << p;
        return FakeReply::ok(account);
    });
}

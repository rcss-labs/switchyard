// 0.1.12 of the fake Core: progress, ticket check, say it once, attachments (docs/api.md).
#include "fakedaemon.h"

#include <QJsonArray>

#include "client/wire.h"

using namespace sy;

void FakeDaemon::report(const QString &session, const RunProgress &progress)
{
    Session s = sessions.value(session);
    s.progress = progress;
    pushSession(s);
}

void FakeDaemon::seedCare()
{
    capabilities << "progress" << "ticket_check" << "teach" << "attachments";
    RunProgress run;
    run.workingSince = QDateTime::currentDateTimeUtc().addSecs(-18 * 60 - 5);
    run.done = 2;
    run.total = 4;
    run.hasList = true;
    run.current = "Writing the tests for files over 2 GB";
    sessions["s3"].progress = run;
    progressLists["s3"] = QJsonObject{{"lists", QJsonArray{QJsonObject{{"worker", "main"}, {"updated_at", "2026-12-23T10:00:00Z"}, {"steps", QJsonArray{
        QJsonObject{{"text", "Find where the upload breaks"}, {"state", "done"}}, QJsonObject{{"text", "Send the file in parts"}, {"state", "done"}},
        QJsonObject{{"text", "Writing the tests for files over 2 GB"}, {"state", "in_progress"}}, QJsonObject{{"text", "Update the README"}, {"state", "pending"}}}}}}}};
}

QJsonObject FakeDaemon::attached(const QStringList &paths) const
{
    QJsonArray files;
    QStringList quoted;
    for (const QString &path : paths) {
        const QString copy = "/work/.switchyard/attachments/" + path.section('/', -1);
        files << QJsonObject{{"name", path.section('/', -1)}, {"path", copy}, {"bytes", 1}, {"kind", "other"}};
        quoted << "'" + copy + "'";
    }
    return {{"files", files}, {"type", QJsonArray{QJsonObject{{"paste", quoted.join(' ')}}}}};
}

void FakeDaemon::installCare()
{
    m_server.setHandler("sessions.attach", [this](const QJsonObject &p) {
        attachCalls << p;
        if (attachFailure) return FakeReply::error(attachFailure->first, attachFailure->second);
        if (attachDeferred) return FakeReply::defer();
        QStringList paths;
        for (const auto &path : p.value("paths").toArray()) paths << path.toString();
        return FakeReply::ok(attached(paths));
    });
    auto teach = [this](const QString &project) {
        return teachViews.value(project, QJsonObject{{"project", project}, {"state", "idle"}, {"days", 30}, {"entries", QJsonArray()}});
    };
    auto setEntry = [this, teach](const QString &project, const QString &id, const QJsonObject &fields) {
        QJsonObject view = teach(project);
        QJsonArray entries = view.value("entries").toArray();
        int open = 0;
        for (int i = 0; i < entries.size(); ++i) {
            QJsonObject entry = entries[i].toObject();
            if (entry.value("id").toString() == id)
                for (auto it = fields.begin(); it != fields.end(); ++it) entry.insert(it.key(), it.value());
            entries[i] = entry;
            open += entry.value("state").toString() == "open";
        }
        view.insert("entries", entries);
        teachViews[project] = view;
        m_server.pushEvent({{"type", "teach_changed"}, {"data", QJsonObject{{"project", project}, {"open", open}}}});
        return FakeReply::ok(view);
    };
    m_server.setHandler("teach.list", [this, teach](const QJsonObject &p) {
        return teachDeferred ? FakeReply::defer() : FakeReply::ok(teach(p.value("project").toString()));
    });
    m_server.setHandler("teach.look", [this, teach](const QJsonObject &p) {
        QJsonObject view = teach(p.value("project").toString());
        view.insert("state", "looking");
        teachViews[p.value("project").toString()] = view;
        return FakeReply::ok(view);
    });
    m_server.setHandler("teach.add", [this, setEntry](const QJsonObject &p) {
        teachCalls << p;
        if (teachFailure) return FakeReply::error(teachFailure->first, teachFailure->second);
        QJsonObject fields{{"state", "pull_request"}, {"pull_url", "https://github.com/acme/infra/pull/7"}};
        if (p.contains("line")) fields.insert("line", p.value("line"));
        return setEntry(p.value("project").toString(), p.value("id").toString(), fields);
    });
    m_server.setHandler("teach.refuse", [setEntry](const QJsonObject &p) {
        return setEntry(p.value("project").toString(), p.value("id").toString(), {{"state", p.value("undo").toBool() ? "open" : "refused"}});
    });
    m_server.setHandler("inbox.ready", [this](const QJsonObject &p) {
        const QString id = p.value("id").toString();
        if (readyDeferred) return FakeReply::defer();
        return FakeReply::ok(checks.value(id, QJsonObject{{"item_id", id}, {"state", "working"}, {"found", QJsonArray()}, {"missing", QJsonArray()}}));
    });
    m_server.setHandler("sessions.progress", [this](const QJsonObject &p) {
        if (progressDeferred) return FakeReply::defer();
        return FakeReply::ok(progressLists.value(p.value("id").toString(), QJsonObject{{"lists", QJsonArray()}}));
    });
}

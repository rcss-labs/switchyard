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
    capabilities << "progress" << "ticket_check";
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

void FakeDaemon::installCare()
{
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

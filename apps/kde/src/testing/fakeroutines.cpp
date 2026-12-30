// Routines and saved connections in the fake Core (docs/api.md "Routines"): invented routines; nothing runs.
#include "fakedaemon.h"

#include <QDateTime>
#include <QJsonArray>

namespace {
QJsonObject weekly()
{
    return {{"kind", "weekly"}, {"days", QJsonArray{"mon", "tue", "wed", "thu", "fri"}}, {"times", QJsonArray{"09:00"}}};
}
QJsonObject routineInput(const QString &name, const QString &prompt, const QJsonArray &connections)
{
    return {{"name", name}, {"prompt", prompt}, {"schedule", weekly()}, {"agent", "claude"},
            {"workspace", QJsonObject{{"kind", "own"}}}, {"connections", connections}};
}
QJsonObject routine(const QString &id, const QString &name, const QString &prompt, const QJsonArray &connections, bool approved)
{
    QJsonObject r = routineInput(name, prompt, connections);
    r.insert("id", id);
    r.insert("enabled", approved);
    r.insert("approved", approved);
    r.insert("waits_for_app", false);
    return r;
}
}

/// r1 runs, with a change proposed; r2 is only proposed. "orders" (v2) goes through "db1" (v1).
void FakeDaemon::seedRoutines()
{
    if (!capabilities.contains("databases")) capabilities << "databases"; // before the list: it has databases then
    seedServers(QStringLiteral("saved"));
    QJsonObject list = serverLists.value("saved");
    QJsonArray servers;
    for (const auto &value : list.value("servers").toArray()) {
        const QString id = value.toObject().value("id").toString();
        if (id == QLatin1String("v1") || id == QLatin1String("v2") || id == QLatin1String("d1")) servers << value;
    }
    list.insert("servers", servers);
    serverLists.insert("saved", list);

    QJsonObject first = routine("r1", "Morning report", "Count yesterday's orders.", {"d1", "v1"}, true);
    first.insert("next_run", QDateTime::currentDateTimeUtc().addDays(2).toString(Qt::ISODate));
    first.insert("last_run", QJsonObject{{"id", "n2"}, {"routine_id", "r1"}, {"at", "2026-12-29T09:00:00Z"}, {"by_hand", false},
                                         {"state", "finished"}, {"session_id", "s3"}, {"said", "41 orders."}});
    first.insert("proposal", QJsonObject{{"by", "tidy up"}, {"at", "2026-12-30T10:00:00.123456Z"},
                                         {"routine", routineInput("Morning report", "Count and delete old orders.", {"d1", "v1"})}});
    QJsonObject second = routine("r2", "Nightly <b>check</b>", "<b>Look</b> at the logs.", {}, false);
    second.insert("proposal", QJsonObject{{"by", "helper"}, {"at", "2026-12-30T11:00:00Z"},
                                          {"routine", routineInput("Nightly <b>check</b>", "<b>Look</b> at the logs.", {})}});
    routineList = {first, second};
    routineRuns.insert("r1", QJsonArray{first.value("last_run"),
                                        QJsonObject{{"id", "n1"}, {"routine_id", "r1"}, {"at", "2026-12-28T09:00:00Z"}, {"by_hand", true},
                                                    {"state", "needs_you"}, {"reason", "db1 has no accepted key."}, {"session_id", "gone"}}});
    for (const char *name : {"routines", "saved_servers"})
        if (!capabilities.contains(name)) capabilities << name;
}

void FakeDaemon::routinesChanged() { m_server.pushEvent({{"type", "routines_changed"}, {"data", QJsonObject{}}}); }

void FakeDaemon::installRoutines()
{
    m_server.setHandler("routines.problem", [this](const QJsonObject &) {
        return FakeReply::ok(routineProblem.isEmpty() ? QJsonObject() : QJsonObject{{"problem", routineProblem}});
    });
    m_server.setHandler("routines.list", [this](const QJsonObject &) { return FakeReply::ok(routineList); });
    m_server.setHandler("routines.runs", [this](const QJsonObject &p) { return FakeReply::ok(routineRuns.value(p.value("id").toString())); });
    m_server.setHandler("routines.save", [this](const QJsonObject &) {
        if (routineFailure) return FakeReply::error(routineFailure->first, routineFailure->second);
        return FakeReply::ok(QJsonObject{});
    });
    for (const char *method : {"routines.enable", "routines.run_now", "routines.delete", "routines.approve", "routines.reject"})
        m_server.setHandler(method, [this](const QJsonObject &) {
            if (routineFailure) return FakeReply::error(routineFailure->first, routineFailure->second);
            return FakeReply::ok(QJsonObject{});
        });
}

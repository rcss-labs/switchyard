// 0.1.19 of the fake Core: the timeline, tunnels and the log reader (docs/api.md), from the fixtures Core's tests use.
// The lines of a log are made when they are asked for, so a log can have ten million of them.
#include "fakedaemon.h"

#include <QDateTime>
#include <QFile>
#include <QJsonDocument>

using namespace sy;

namespace {
QJsonDocument fixture(const QString &name)
{
    QFile file(QStringLiteral(SY_PLAN_FIXTURES "/%1.json").arg(name));
    if (!file.open(QIODevice::ReadOnly)) qFatal("no fixture %s", qPrintable(file.fileName()));
    return QJsonDocument::fromJson(file.readAll());
}
}

void FakeDaemon::seedTimeline()
{
    timeline = fixture(QStringLiteral("timeline")).object();
    if (!capabilities.contains("timeline")) capabilities << "timeline";
}

void FakeDaemon::seedTunnels()
{
    tunnels = fixture(QStringLiteral("tunnels")).object();
    if (!capabilities.contains("tunnels")) capabilities << "tunnels";
}

void FakeDaemon::seedLogs()
{
    logFile = fixture(QStringLiteral("log_files")).array().at(1).toObject();
    logTotal = 10000000;
    logFile.insert("lines", logTotal);
    logFile.insert("generation", 1);
    logFile.insert("from", "2026-12-23T00:00:00Z");
    if (!capabilities.contains("logs")) capabilities << "logs";
}

QJsonObject FakeDaemon::logLine(qint64 n) const
{
    const QDateTime at = QDateTime::fromString("2026-12-23T00:00:00Z", Qt::ISODate).addSecs(n / 1000);
    QJsonObject line{{"n", n},
                     {"at", at.toString(Qt::ISODate)},
                     {"level", n % 7 == 0 ? "error" : n % 5 == 0 ? "warning" : "info"},
                     {"text", QStringLiteral("line %1 <b>not markup</b>").arg(n)}};
    if (n == 3) line.insert("more", true);
    if (n == 4) line.insert("cut", 1258291);
    if (n == 5) line.insert("fields", QJsonObject{{"request", "r-17"}});
    return line;
}

void FakeDaemon::logChanged(const QJsonObject &file) { m_server.pushEvent({{"type", "log_changed"}, {"data", QJsonObject{{"file", file}}}}); }

void FakeDaemon::logFilterChanged(const QString &id, const QJsonObject &filter)
{
    m_server.pushEvent({{"type", "log_filter_changed"}, {"data", QJsonObject{{"id", id}, {"filter", filter}}}});
}

void FakeDaemon::tunnelsChanged() { m_server.pushEvent({{"type", "tunnels_changed"}, {"data", QJsonObject{}}}); }

void FakeDaemon::install019()
{
    m_server.setHandler("timeline.get", [this](const QJsonObject &) {
        return timelineDeferred ? FakeReply::defer() : FakeReply::ok(timeline);
    });
    m_server.setHandler("tunnels.list", [this](const QJsonObject &) { return FakeReply::ok(tunnels); });
    m_server.setHandler("tunnels.open", [this](const QJsonObject &p) {
        if (tunnelFailure) return FakeReply::error(tunnelFailure->first, tunnelFailure->second);
        QJsonArray open = tunnels.value("open").toArray();
        for (const auto &t : std::as_const(open)) // a target that has a row already gets no new one
            if (t.toObject().value("host") == p.value("host") && t.toObject().value("target_port") == p.value("target_port")
                && t.toObject().value("target_host").toString() == p.value("target_host").toString("127.0.0.1"))
                return FakeReply::ok(tunnels);
        const int port = p.value("local_port").toInt(p.value("target_port").toInt());
        open << QJsonObject{{"id", "new"}, {"host", p.value("host")}, {"target_host", p.value("target_host").toString("127.0.0.1")},
                            {"target_port", p.value("target_port")}, {"local_port", port}, {"state", "connecting"}};
        tunnels.insert("open", open);
        return FakeReply::ok(tunnels);
    });
    const auto drop = [this](const QString &list, const QJsonObject &p) {
        QJsonArray kept;
        for (const auto &t : tunnels.value(list).toArray())
            if (t.toObject().value("id") != p.value("id")) kept << t;
        tunnels.insert(list, kept);
        return FakeReply::ok(tunnels);
    };
    m_server.setHandler("tunnels.close", [drop](const QJsonObject &p) { return drop(QStringLiteral("open"), p); });
    m_server.setHandler("tunnels.forget", [drop](const QJsonObject &p) { return drop(QStringLiteral("earlier"), p); });

    m_server.setHandler("logs.open", [this](const QJsonObject &p) {
        QJsonObject file = logFile;
        file.insert("id", QStringLiteral("L%1").arg(++logsOpened));
        file.insert("path", p.value("path"));
        if (p.contains("host")) file.insert("host", p.value("host"));
        logsOpen.insert(file.value("id").toString(), file);
        return FakeReply::ok(file);
    });
    m_server.setHandler("logs.lines", [this](const QJsonObject &p) {
        if (logLinesDeferred) return FakeReply::defer();
        const QJsonValue generation = logsOpen.value(p.value("id").toString()).value("generation");
        if (p.contains("generation") && p.value("generation") != generation) return FakeReply::error(-32013, "the file was read anew");
        QJsonObject out = logLines(p);
        if (!generation.isUndefined()) out.insert("generation", generation);
        return FakeReply::ok(out);
    });
    m_server.setHandler("logs.filter", [this](const QJsonObject &p) {
        if (p.value("pattern").toString() == "(") return FakeReply::error(-32602, "the pattern does not compile");
        logMatches = fixture(QStringLiteral("log_get")).object().value("filter").toObject();
        logMatches.insert("filter_id", QStringLiteral("f%1").arg(++filtersAsked));
        const QJsonValue generation = logsOpen.value(p.value("id").toString()).value("generation");
        if (!generation.isUndefined()) logMatches.insert("generation", generation);
        return FakeReply::ok(logMatches);
    });
    m_server.setHandler("logs.get", [this](const QJsonObject &p) {
        if (logGone) return FakeReply::error(-32001, "this log is closed");
        QJsonObject out{{"file", logsOpen.value(p.value("id").toString())}};
        if (p.contains("filter_id") && p.value("filter_id") == logMatches.value("filter_id")) {
            const QJsonValue generation = logsOpen.value(p.value("id").toString()).value("generation");
            if (!generation.isUndefined()) logMatches.insert("generation", generation);
            out.insert("filter", logMatches);
        }
        return FakeReply::ok(out);
    });
    m_server.setHandler("logs.at", [this](const QJsonObject &) { return FakeReply::ok(QJsonObject{{"line", 5000000}}); });
    m_server.setHandler("logs.give", [this](const QJsonObject &p) {
        if (p.contains("generation") && p.value("generation") != logsOpen.value(p.value("id").toString()).value("generation"))
            return FakeReply::error(-32013, "the file was read anew");
        // As Core counts: with a filter the numbers are those of matches.
        if (p.contains("filter_id") && p.value("filter_id") != logMatches.value("filter_id"))
            return FakeReply::error(-32001, "no such filter");
        const qint64 all = p.contains("filter_id") ? logMatches.value("matches").toInteger() : logTotal;
        if (p.value("to_line").toInteger() > all) return FakeReply::error(-32602, "there are not that many lines");
        QJsonObject out = attached({"/tmp/api-lines.log"});
        return FakeReply::ok(QJsonObject{{"file", out.value("files").toArray().at(0)}, {"type", out.value("type")}, {"cut", logGiveCut}});
    });
    m_server.setHandler("logs.close", [](const QJsonObject &) { return FakeReply::ok(); });
}

QJsonObject FakeDaemon::logLines(const QJsonObject &p) const
{
    const qint64 from = p.value("from_line").toInteger();
    const qint64 all = p.contains("filter_id") ? logMatches.value("matches").toInteger() : logTotal;
    const qint64 count = std::min<qint64>(p.value("count").toInteger(), 500);
    QJsonArray lines;
    // The matches of a filter are every seventh line.
    for (qint64 i = from; i < from + count && i <= all; ++i) lines << logLine(p.contains("filter_id") ? i * 7 : i);
    return {{"lines", lines}, {"first", from}, {"total", all}};
}

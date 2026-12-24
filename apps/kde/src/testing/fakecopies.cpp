// copies.* of the fake Core (docs/api.md, "Copies"). Everything in it is invented.
#include "fakedaemon.h"

#include <QJsonArray>

#include "client/wire.h"

using namespace sy;

namespace {
constexpr qint64 kGB = 1000LL * 1000 * 1000;

QJsonObject copy(const QString &id, const QString &repo, const QString &branch, qint64 bytes, const QJsonArray &onlyHere = {})
{
    const QDateTime now = QDateTime::currentDateTimeUtc();
    QJsonObject o{{"id", id}, {"host", "local"}, {"project", "/home/sam/IdeaProjects/" + repo},
                  {"path", "/home/sam/switchyard/worktrees/" + repo + "/" + branch}, {"branch", branch}, {"kind", "worktree"},
                  {"merged", onlyHere.isEmpty() ? "merged" : "not_merged"}, {"only_here", onlyHere},
                  {"removable", onlyHere.isEmpty()}, {"finishes_agent", false}};
    if (onlyHere.isEmpty()) o.insert("merged_at", now.addDays(-9).toString(Qt::ISODate));
    if (bytes >= 0) {
        o.insert("bytes", bytes);
        o.insert("measured_at", now.addSecs(-3 * 3600).toString(Qt::ISODate));
    }
    return o;
}
QJsonObject reason(const QString &kind, int count, const QStringList &names = {})
{
    return {{"kind", kind}, {"count", count}, {"names", QJsonArray::fromStringList(names)}};
}
}

void FakeDaemon::seedCopies()
{
    capabilities << "copies";
    QJsonObject api = copy("b", "shop-api", "fix-uploads", 12 * kGB);
    api.insert("finishes_agent", true);
    api.insert("session_id", "s1");
    QJsonObject lint = copy("d", "infra", "old-lint-rules", 7 * kGB);
    lint.insert("at_least", true);
    QJsonObject scratch = copy("e", "", "retry-sketch", -1);
    scratch.insert("project", "");
    scratch.insert("kind", "scratch");
    scratch.insert("path", "/home/sam/switchyard/scratch/retry-sketch");
    scratch.remove("branch");
    scratch.insert("session_name", "Scratch sketch of the retry loop");
    scratch.insert("merged", "empty");
    scratch.remove("merged_at");
    copies = {copy("a", "infra", "DO-4501-eks-addons", 14 * kGB), api,
              copy("c", "infra", "DO-4631-documentdb", 11 * kGB, {reason("commits", 2)}), lint, scratch,
              copy("f", "shop-api", "spike-cache", 5 * kGB),
              copy("g", "infra", "DO-4700-alarms", 4 * kGB, {reason("ignored", 1, {".idea/"}), reason("changed", 3)}),
              copy("h", "web", "new-header", 2 * kGB, {QJsonObject{{"kind", "agent"}, {"count", 1}}})};
    removedCopies = {QJsonObject{{"id", "z"}, {"host", "local"}, {"project", "/home/sam/IdeaProjects/infra"},
                                 {"path", "/home/sam/switchyard/worktrees/infra/DO-4420-rotate-keys"}, {"branch", "DO-4420-rotate-keys"},
                                 {"head", "0f1e2d3"}, {"bytes", 6 * kGB},
                                 {"removed_at", QDateTime::currentDateTimeUtc().addDays(-1).toString(Qt::ISODate)}}};
}

QJsonObject FakeDaemon::copiesAnswer(bool withList) const
{
    qint64 bytes = 0, removableBytes = 0;
    int removable = 0;
    QJsonArray list, removed;
    for (const QJsonObject &c : copies) {
        list << c;
        bytes += c.value("bytes").toInteger();
        if (c.value("removable").toBool()) ++removable, removableBytes += c.value("bytes").toInteger();
    }
    for (const QJsonObject &c : removedCopies) removed << c;
    QJsonObject out{{"state", "ready"}, {"count", copies.size()}, {"bytes", bytes}, {"removable_count", removable},
                    {"removable_bytes", removableBytes}, {"removed", removed}};
    if (withList) {
        out.insert("copies", list);
        out.insert("build_names", buildNames);
    }
    if (job) out.insert("job", *job);
    return out;
}

void FakeDaemon::pushCopies(bool withList)
{
    m_server.pushEvent({{"type", "copies_changed"}, {"data", copiesAnswer(withList)}});
}

void FakeDaemon::moveJob(const QString &id, const QString &state, const QString &why)
{
    if (!job) return;
    QJsonArray results = job->value("results").toArray();
    QJsonObject result{{"id", id}, {"state", state}, {"removed", state == "removed"}};
    if (!why.isEmpty()) result.insert("reason", why);
    results << result;
    job->insert("results", results);
    job->insert("done", results.size());
    if (state == "removed") copies.removeIf([&](const QJsonObject &c) { return c.value("id").toString() == id; });
}

void FakeDaemon::endJob(qint64 freed)
{
    if (!job) return;
    job->remove("current");
    job->insert("freed_bytes", freed);
    job->insert("finished_at", QDateTime::currentDateTimeUtc().addSecs(1).toString(Qt::ISODate));
}

void FakeDaemon::installCopies()
{
    m_server.setHandler("copies.list", [this](const QJsonObject &p) {
        copyLists << p;
        return listDeferred ? FakeReply::defer() : FakeReply::ok(copiesAnswer());
    });
    m_server.setHandler("copies.free", [this](const QJsonObject &p) {
        copyFrees << p;
        if (freeFailure) return FakeReply::error(freeFailure->first, freeFailure->second);
        if (freeDeferred) return FakeReply::defer();
        const QJsonArray ids = p.value("ids").toArray();
        job = QJsonObject{{"total", ids.size()}, {"done", 0}, {"current", ids.first()}, {"freed_bytes", 0},
                          {"results", QJsonArray()}, {"stopping", false}};
        return FakeReply::ok(copiesAnswer());
    });
    m_server.setHandler("copies.stop", [this](const QJsonObject &) {
        ++copyStops;
        if (job) job->insert("stopping", true);
        return FakeReply::ok(copiesAnswer(false));
    });
    m_server.setHandler("copies.restore", [this](const QJsonObject &p) {
        copyRestores << p;
        if (restoreFailure) return FakeReply::error(restoreFailure->first, restoreFailure->second);
        if (restoreDeferred) return FakeReply::defer();
        removedCopies.removeIf([&](const QJsonObject &c) { return c.value("id") == p.value("id"); });
        return FakeReply::ok(copiesAnswer());
    });
    m_server.setHandler("copies.build_names", [this](const QJsonObject &p) {
        copyNames << p;
        buildNames.insert(p.value("project").toString(), p.value("names"));
        return FakeReply::ok(copiesAnswer());
    });
}

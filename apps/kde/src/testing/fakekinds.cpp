// The kinds of agent of the fake Core (docs/api.md "Agent kinds" and "OpenCode"), from the fixture Core's tests use.
#include "fakedaemon.h"

#include <QFile>
#include <QJsonDocument>

using namespace sy;

void FakeDaemon::installKinds()
{
    FakeServer &s = m_server;
    s.setHandler("agents.kinds", [this](const QJsonObject &) {
        ++kindsAsked;
        if (!capabilities.contains("agent_opencode")) return FakeReply::error(error_code::MethodNotFound, "unknown method");
        if (kindsFailures > 0) {
            --kindsFailures;
            return FakeReply::error(error_code::Internal, "the kinds are not ready");
        }
        return FakeReply::ok(QJsonObject{{"kinds", kinds}});
    });
    s.setHandler("hosts.check", [this](const QJsonObject &p) {
        const QString name = p.value("name").toString();
        hostChecks << name;
        return FakeReply::ok(QJsonObject{{"host", name}, {"connected", true}, {"clis", hostClis.value(name)}});
    });
}

void FakeDaemon::seedOpenCode()
{
    QFile file(QStringLiteral(SY_PROTO_FIXTURES "/agent_kinds.json"));
    if (!file.open(QIODevice::ReadOnly)) qFatal("no fixture %s", qPrintable(file.fileName()));
    kinds = QJsonDocument::fromJson(file.readAll()).object().value("kinds").toArray();
    if (!capabilities.contains("agent_opencode")) capabilities << "agent_opencode";
    const auto cli = [](const char *agent, const char *path, const char *version) {
        return QJsonObject{{"agent", agent}, {"found", true}, {"path", path}, {"version", version}, {"logged_in", true}};
    };
    QJsonObject open = cli("opencode", "/home/sam/.opencode/bin/opencode", "2.6.7");
    open.insert("providers", QJsonArray{"anthropic", "openrouter"});
    hostClis.insert("local", {cli("claude", "/home/sam/.local/bin/claude", "2.1.0"), cli("codex", "/usr/local/bin/codex", "0.163.0"), open});
}

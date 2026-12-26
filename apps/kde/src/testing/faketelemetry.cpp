// Telemetry in the fake Core (docs/api.md, "Telemetry"): the answers of a Core where nothing was sent yet. A test that
// wants another one sets its own handler, which comes first.
#include <QJsonArray>

#include "fakeserver.h"

FakeServer::Handler fakeTelemetry(const QString &method)
{
    const auto answer = [](const QJsonObject &result) {
        return FakeServer::Handler([result](const QJsonObject &) { return FakeReply::ok(result); });
    };
    if (method == QLatin1String("telemetry.status")) {
        const auto tool = [](const char *agent, bool sends, const char *why, const QJsonArray &leaves) {
            return QJsonObject{{"agent", agent}, {"sends_itself", sends}, {"why", why}, {"leaves", leaves}};
        };
        return answer({{"state", "off"}, {"figures", 0}, {"without_names", false},
                       {"tools", QJsonArray{tool("claude", true, "settings.json: CLAUDE_CODE_ENABLE_TELEMETRY", {"tokens", "cost"}),
                                            tool("codex", false, "", {})}}});
    }
    if (method == QLatin1String("telemetry.preview")) return answer({{"path", "/v1/metrics"}, {"body", "{\"resourceMetrics\":[]}"}});
    if (method == QLatin1String("telemetry.test")) return answer({{"ok", true}, {"answer", "200 {}"}});
    return {};
}

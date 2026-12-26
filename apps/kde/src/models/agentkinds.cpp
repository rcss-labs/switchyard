#include "models/agentkinds.h"

#include <QJsonArray>

namespace sy {

QVariantMap KindInfo::toMap() const
{
    return {{"wire", wire}, {"name", name}, {"program", program}, {"abilities", abilities.toVariantMap()}};
}

namespace agent_kinds {
namespace {
QList<KindInfo> &table()
{
    static QList<KindInfo> kinds = builtin();
    return kinds;
}
} // namespace

QList<KindInfo> builtin()
{
    const auto abilities = [](const char *answers, bool claude) {
        return QJsonObject{{"answers", answers}, {"steps", true}, {"limits", true}, {"search", true}, {"reads_known", claude},
                           {"remote_control", claude}, {"short_questions", true}, {"skills", true},
                           {"instructions", claude ? "system_prompt" : "config"}};
    };
    return {{"claude", "Claude Code", "claude", abilities("hook", true)}, {"codex", "Codex", "codex", abilities("keys", false)}};
}

QList<KindInfo> parse(const QJsonValue &kinds)
{
    QList<KindInfo> out;
    for (const auto &value : kinds.toArray()) {
        const QJsonObject o = value.toObject();
        const QString wire = o.value("wire").toString();
        if (wire.isEmpty()) continue;
        const QString name = o.value("name").toString();
        out << KindInfo{wire, name.isEmpty() ? wire : name, o.value("program").toString(), o.value("abilities").toObject()};
    }
    return out;
}

const QList<KindInfo> &all() { return table(); }

void set(const QList<KindInfo> &kinds) { table() = kinds.isEmpty() ? builtin() : kinds; }

std::optional<KindInfo> find(const AgentKind &kind)
{
    for (const KindInfo &info : std::as_const(table()))
        if (info.wire == kind.word()) return info;
    return std::nullopt;
}

QString name(const AgentKind &kind)
{
    const auto info = find(kind);
    return info ? info->name : kind.word();
}

QString shortName(const AgentKind &kind) { return kind == AgentKind::Claude ? QStringLiteral("Claude") : name(kind); }

QString answers(const AgentKind &kind)
{
    const auto info = find(kind);
    return info ? info->answers() : QString();
}

} // namespace agent_kinds
} // namespace sy

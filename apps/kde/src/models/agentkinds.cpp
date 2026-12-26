#include "models/agentkinds.h"

#include <QJsonArray>

namespace sy {

QVariantMap KindInfo::toMap() const
{
    return {{"wire", wire}, {"name", name}, {"program", program}, {"abilities", abilities.toVariantMap()}, {"rules_file", rulesFile}, {"asks_less", asksLess}};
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
    return {{"claude", "Claude Code", "claude", abilities("hook", true), "CLAUDE.md"},
            {"codex", "Codex", "codex", abilities("keys", false), "AGENTS.md"}};
}

QList<KindInfo> parse(const QJsonValue &kinds)
{
    QList<KindInfo> out;
    for (const auto &value : kinds.toArray()) {
        const QJsonObject o = value.toObject();
        const QString wire = o.value("wire").toString();
        if (wire.isEmpty()) continue;
        const QString name = o.value("name").toString();
        out << KindInfo{wire, name.isEmpty() ? wire : name, o.value("program").toString(), o.value("abilities").toObject(),
                        o.value("rules_file").toString(), o.value("asks_less").toString()};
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

bool answersKnown(const AgentKind &kind)
{
    const QString word = answers(kind);
    return word == QLatin1String("hook") || word == QLatin1String("api") || word == QLatin1String("keys");
}

} // namespace agent_kinds
} // namespace sy

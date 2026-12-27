// The kinds of agent Core knows (docs/api.md "Agent kinds"): their names and what each can do. A Core with the
// capability "agent_opencode" says them; with an older one they are the two built in here. One table for the whole
// app, set on each connection: names are wanted where only a session is at hand.
#pragma once

#include <QJsonObject>
#include <QJsonValue>
#include <QList>
#include <QVariantList>

#include "client/wire.h"

namespace sy {

struct KindInfo {
    QString wire, name, program;
    /// As Core sent them: an ability, or a word of one, that this app does not know is kept and not offered.
    QJsonObject abilities;
    /// The file of rules the tool reads ("CLAUDE.md", "AGENTS.md"); empty when Core does not say.
    QString rulesFile;
    /// The sentence the page of every agent of this kind shows, e.g. what it does without asking; empty when Core does not say.
    QString asksLess;
    bool can(const char *ability) const { return abilities.value(QLatin1String(ability)).toBool(false); }
    /// How an answer reaches the agent: "hook", "api", "keys" or a word this app does not know.
    QString answers() const { return abilities.value(QLatin1String("answers")).toString(); }
    QVariantMap toMap() const;
};

namespace agent_kinds {
QList<KindInfo> builtin();
/// The `kinds` of agents.kinds. An entry without a word is left out; one without a name is called by its word.
QList<KindInfo> parse(const QJsonValue &kinds);
const QList<KindInfo> &all();
/// An empty list leaves the two built in.
void set(const QList<KindInfo> &kinds);
std::optional<KindInfo> find(const AgentKind &kind);
/// The name the owner reads; the word itself for a kind nobody named.
QString name(const AgentKind &kind);
/// "Claude" where a line is narrow, else the name.
QString shortName(const AgentKind &kind);
QString answers(const AgentKind &kind);
/// Whether this app can answer the agent: its answers word is one it knows ("hook", "api" or "keys"). Otherwise only the terminal can.
bool answersKnown(const AgentKind &kind);
} // namespace agent_kinds

} // namespace sy

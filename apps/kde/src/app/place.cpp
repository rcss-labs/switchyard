#include "place.h"

#include <QList>
#include <algorithm>

namespace {
constexpr int kAgentIdMost = 64, kItemIdMost = 512, kTextMost = 2000;

bool agentId(const QString &id)
{
    return !id.isEmpty() && id.size() <= kAgentIdMost && std::all_of(id.begin(), id.end(), [](QChar c) {
        const char16_t u = c.unicode();
        return (u >= u'a' && u <= u'z') || (u >= u'A' && u <= u'Z') || (u >= u'0' && u <= u'9') || u == u'-' || u == u'_';
    });
}

bool itemId(const QString &id)
{
    const auto characters = id.toUcs4();
    return !characters.isEmpty() && characters.size() <= kItemIdMost
        && std::none_of(characters.begin(), characters.end(), [](uint c) { return QChar::category(c) == QChar::Other_Control; });
}
} // namespace

Place parsePlace(const QString &text)
{
    if (text == QLatin1String("new")) return {Place::New, {}};
    if (text == QLatin1String("questions")) return {Place::Questions, {}};
    const int colon = text.indexOf(QLatin1Char(':'));
    if (colon < 0) return {};
    const QString kind = text.left(colon), id = text.mid(colon + 1);
    if (kind == QLatin1String("agent") && agentId(id)) return {Place::Agent, id};
    if (kind == QLatin1String("ask") && agentId(id)) return {Place::Ask, id};
    if (kind == QLatin1String("item") && itemId(id)) return {Place::Item, id};
    return {};
}

QString cleanText(const QString &text)
{
    QString spaced;
    spaced.reserve(text.size());
    for (const QChar c : text) {
        const char16_t u = c.unicode();
        if (u == u'\n' || u == u'\r' || u == u'\t' || u == 0x2028 || u == 0x2029) spaced += QLatin1Char(' ');
        else if (c.category() != QChar::Other_Control) spaced += c;
    }
    auto characters = spaced.trimmed().toUcs4();
    if (characters.size() > kTextMost) characters.resize(kTextMost);
    QString cut = QString::fromUcs4(reinterpret_cast<const char32_t *>(characters.constData()), characters.size());
    while (!cut.isEmpty() && cut.back().isSpace()) cut.chop(1);
    return cut;
}

PlaceAsked takePlaceFromEnvironment()
{
    const PlaceAsked asked{qEnvironmentVariable("SWITCHYARD_OPEN"), qEnvironmentVariable("SWITCHYARD_OPEN_TEXT")};
    qunsetenv("SWITCHYARD_OPEN");
    qunsetenv("SWITCHYARD_OPEN_TEXT");
    return asked;
}

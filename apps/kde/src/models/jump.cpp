#include "models/jump.h"

#include <QHash>
#include <QStringList>
#include <algorithm>

namespace sy {

namespace {
constexpr int kPerGroup = 6;
/// Where `word` is: 0 at the start of a word, 1 in the middle of one, -1 nowhere.
int place(const QString &text, const QString &word)
{
    for (qsizetype at = text.indexOf(word, 0, Qt::CaseInsensitive); at >= 0; at = text.indexOf(word, at + 1, Qt::CaseInsensitive))
        if (at == 0 || !text[at - 1].isLetterOrNumber()) return 0;
    return text.contains(word, Qt::CaseInsensitive) ? 1 : -1;
}
struct Found {
    const JumpEntry *entry;
    int middle;
};
} // namespace

QList<JumpEntry> jumpMatches(const QList<JumpEntry> &entries, const QString &query)
{
    const QStringList words = query.simplified().split(QLatin1Char(' '), Qt::SkipEmptyParts);
    static const QStringList groups{"Agents", "Inbox", "Do", "Settings"};
    QList<QList<Found>> found(groups.size());
    for (const JumpEntry &e : entries) {
        const int group = int(groups.indexOf(e.group));
        if (group < 0) continue;
        int middle = 0;
        if (words.isEmpty()) {
            if (!e.withEmptyField && !(e.kind == QLatin1String("agent") && (e.waiting || e.used > 0))) continue;
        } else if (e.kind != QLatin1String("new")) {
            const QString text = e.title + QLatin1Char(' ') + e.words;
            for (const QString &word : words) {
                const int at = place(text, word);
                if (at < 0) { middle = -1; break; }
                middle = std::max(middle, at);
            }
            if (middle < 0) continue;
        }
        found[group] << Found{&e, middle};
    }
    QList<JumpEntry> out;
    for (auto &group : found) {
        std::stable_sort(group.begin(), group.end(), [&](const Found &a, const Found &b) {
            const bool newA = a.entry->kind == QLatin1String("new"), newB = b.entry->kind == QLatin1String("new");
            if (newA != newB) return newA;
            if (a.middle != b.middle) return a.middle < b.middle;
            if (a.entry->waiting != b.entry->waiting) return a.entry->waiting;
            if (words.isEmpty() && !a.entry->waiting && a.entry->used != b.entry->used) return a.entry->used > b.entry->used;
            return a.entry->latest > b.entry->latest;
        });
        for (qsizetype i = 0; i < std::min<qsizetype>(group.size(), kPerGroup); ++i) out << *group[i].entry;
    }
    return out;
}

} // namespace sy

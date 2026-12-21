#include "markdown.h"

#include <QRegularExpression>
#include <QUrl>

namespace sy {

bool isSafeLink(const QString &url)
{
    const QUrl parsed(url, QUrl::StrictMode);
    if (!parsed.isValid()) return false;
    const QString scheme = parsed.scheme().toLower();
    return scheme == QLatin1String("http") || scheme == QLatin1String("https") || scheme == QLatin1String("mailto");
}

namespace {

// Text outside code: drop images, neutralise HTML, strip unsafe link targets.
QString cleanProse(QString text)
{
    static const QRegularExpression inlineImage(R"(!\[([^\]]*)\]\((?:[^()\s]|\([^)]*\))*(?:\s+"[^"]*")?\))");
    static const QRegularExpression referenceImage(R"(!\[([^\]]*)\]\[[^\]]*\])");
    text.replace(inlineImage, QStringLiteral("\\1"));
    text.replace(referenceImage, QStringLiteral("\\1"));

    // Inline links: keep them only when the target is allowed.
    static const QRegularExpression link(R"(\[([^\]]*)\]\(([^)\s]*)(\s+"[^"]*")?\))");
    QString out;
    qsizetype last = 0;
    auto it = link.globalMatch(text);
    while (it.hasNext()) {
        const auto m = it.next();
        out += text.mid(last, m.capturedStart() - last);
        out += isSafeLink(m.captured(2)) ? m.captured(0) : m.captured(1);
        last = m.capturedEnd();
    }
    out += text.mid(last);
    text = out;

    // Raw HTML: escape every "<" that could open a tag or comment, except autolinks to allowed URLs.
    static const QRegularExpression angle(R"(<(?!(?:https?://|mailto:)[^>\s]+>)(?=[A-Za-z/!?]))", QRegularExpression::CaseInsensitiveOption);
    text.replace(angle, QStringLiteral("&lt;"));
    return text;
}

// One line: split at inline code spans and only clean what is outside them.
QString cleanLine(const QString &line)
{
    QString out;
    qsizetype i = 0;
    while (i < line.size()) {
        if (line.at(i) == QLatin1Char('`')) {
            qsizetype run = 0;
            while (i + run < line.size() && line.at(i + run) == QLatin1Char('`')) ++run;
            const QString fence(run, QLatin1Char('`'));
            const qsizetype close = line.indexOf(fence, i + run);
            if (close >= 0) {
                out += line.mid(i, close + run - i);
                i = close + run;
                continue;
            }
            out += fence;
            i += run;
            continue;
        }
        const qsizetype next = line.indexOf(QLatin1Char('`'), i);
        const qsizetype end = next < 0 ? line.size() : next;
        out += cleanProse(line.mid(i, end - i));
        i = end;
    }
    return out;
}

} // namespace

QString sanitizeMarkdown(const QString &markdown)
{
    QStringList result;
    QString fence; // the opening fence while inside a fenced code block
    // Reference definitions of images are harmless on their own: nothing refers to them once images are gone.
    for (const QString &line : markdown.split(QLatin1Char('\n'))) {
        const QString trimmed = line.trimmed();
        if (!fence.isEmpty()) {
            if (trimmed.startsWith(fence)) fence.clear();
            result << line;
            continue;
        }
        if (trimmed.startsWith(QLatin1String("```")) || trimmed.startsWith(QLatin1String("~~~"))) {
            fence = trimmed.left(3);
            result << line;
            continue;
        }
        if (line.startsWith(QLatin1String("    ")) || line.startsWith(QLatin1Char('\t'))) { // indented code
            result << line;
            continue;
        }
        result << cleanLine(line);
    }
    return result.join(QLatin1Char('\n'));
}

} // namespace sy

// A text from an agent or a log, shown as text: marks that are invisible or turn the direction are spelled out,
// because they can make a line read as something else. Everything else stays as it is.
#pragma once

#include <QString>

namespace sy {

inline bool isSpelledMark(char32_t u)
{
    return u == 0x00AD || u == 0x061C || u == 0x180E || (u >= 0x200B && u <= 0x200F) || (u >= 0x2028 && u <= 0x202E)
        || (u >= 0x2060 && u <= 0x206F) || u == 0xFEFF || (u >= 0xE0000 && u <= 0xE007F);
}

inline QString spelled(const QString &text)
{
    QString out;
    out.reserve(text.size());
    for (qsizetype i = 0; i < text.size(); ++i) {
        char32_t cp = text.at(i).unicode();
        qsizetype width = 1;
        if (QChar::isHighSurrogate(cp) && i + 1 < text.size() && QChar::isLowSurrogate(text.at(i + 1).unicode())) {
            cp = QChar::surrogateToUcs4(text.at(i).unicode(), text.at(i + 1).unicode());
            width = 2;
        }
        if (isSpelledMark(cp))
            out += QStringLiteral("\\u{%1}").arg(uint(cp), 4, 16, QLatin1Char('0'));
        else
            out += text.mid(i, width);
        i += width - 1;
    }
    return out;
}

} // namespace sy

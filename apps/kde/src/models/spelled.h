// A text from an agent or a log, shown as text: marks that turn the direction are spelled out, because they can make
// a line read as something else. Everything else stays as it is.
#pragma once

#include <QString>

namespace sy {

inline QString spelled(const QString &text)
{
    QString out;
    out.reserve(text.size());
    for (const QChar c : text) {
        const char16_t u = c.unicode();
        if (u == 0x061C || u == 0x200E || u == 0x200F || (u >= 0x202A && u <= 0x202E) || (u >= 0x2066 && u <= 0x2069))
            out += QStringLiteral("\\u{%1}").arg(uint(u), 4, 16, QLatin1Char('0'));
        else
            out += c;
    }
    return out;
}

} // namespace sy

// Making third-party Markdown safe to render. Qt's Markdown text would fetch remote images and understands some
// inline HTML, so both are removed before the text reaches a QML Text item.
#pragma once

#include <QString>

namespace sy {

/// Images become their alt text, raw HTML is escaped, links with schemes other than http, https and mailto lose
/// their target. Code (fenced blocks and inline spans) is left exactly as written.
QString sanitizeMarkdown(const QString &markdown);

/// True for http, https and mailto URLs. Everything else (javascript:, file:, relative paths) must not be opened.
bool isSafeLink(const QString &url);

} // namespace sy

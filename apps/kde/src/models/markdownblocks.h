// The Markdown of an inbox item read into blocks, so that QML can lay each one out: headings, paragraphs, lists,
// quotes, code, tables and rules. Qt's own parser reads it; the text of a block is written out again as a small,
// fully escaped rich text, so nothing from outside can become markup. docs/superpowers/specs/2026-12-23-readable-inbox-design.md.
#pragma once

#include <QString>
#include <QVariantList>

namespace sy {

/// One map per block. All have `kind` ("text", "code", "table", "rule"), `quote` (depth), `tone` (of a quote that
/// starts with a bold "Warning", "Error"...), `indent` (list depth) and `rtl`.
/// text: `html`, `plain`, `level` (heading 1..6, else 0), `marker` ("", "•", "3.", "todo", "done").
/// code: `text`, `lang`. table: `columns`, `cells` (rich text, row by row; the first row is the heading), `plain`.
QVariantList markdownBlocks(const QString &markdown);

/// The first words of a Markdown text without its signs and headings, on one line: the quiet line of a list row.
QString markdownPreview(const QString &markdown);

} // namespace sy

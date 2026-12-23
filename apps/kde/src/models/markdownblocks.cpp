#include "markdownblocks.h"

#include <QTextDocument>
#include <QTextList>
#include <QTextTable>

#include "client/markdown.h"

namespace sy {
namespace {

/// The text of one block as rich text made here: every character from outside is escaped.
QString html(const QTextBlock &block, bool heading = false)
{
    QString out;
    for (auto it = block.begin(); !it.atEnd(); ++it) {
        const QTextFragment fragment = it.fragment();
        const QTextCharFormat format = fragment.charFormat();
        QString text = fragment.text().toHtmlEscaped();
        if (format.isImageFormat()) text = QStringLiteral("picture");
        text.replace(QChar::LineSeparator, QStringLiteral("<br>"));
        if (format.fontFixedPitch()) text = QStringLiteral("<span class=\"c\">\u2009%1\u2009</span>").arg(text);
        if (format.fontWeight() > QFont::Medium && !heading && !block.blockFormat().headingLevel()) text = QStringLiteral("<b>%1</b>").arg(text);
        if (format.fontItalic()) text = QStringLiteral("<i>%1</i>").arg(text);
        if (format.fontStrikeOut()) text = QStringLiteral("<s>%1</s>").arg(text);
        if (format.isAnchor() && isSafeLink(format.anchorHref()))
            text = QStringLiteral("<a href=\"%1\">%2</a>").arg(format.anchorHref().toHtmlEscaped(), text);
        out += text;
    }
    return out;
}

QString plain(const QTextBlock &block)
{
    QString text = block.text();
    text.replace(QChar::LineSeparator, QLatin1Char(' '));
    text.replace(QChar::ObjectReplacementCharacter, QStringLiteral("picture"));
    return text.trimmed();
}

QString toneOf(const QString &word)
{
    static const QHash<QString, QString> tones{{"warning", "attention"}, {"caution", "attention"}, {"error", "bad"},
                                               {"info", "info"}, {"note", "info"}, {"success", "good"}, {"tip", "good"}};
    return tones.value(word.toLower());
}

class Reader {
public:
    QVariantList blocks;

    /// Gives the last code block its text.
    void endCode()
    {
        if (m_lines.isEmpty()) return;
        QVariantMap code = blocks.last().toMap();
        code.insert("text", m_lines.join(QLatin1Char('\n')));
        blocks.last() = code;
        m_lines.clear();
    }

    void frame(QTextFrame *frame)
    {
        for (auto it = frame->begin(); !it.atEnd(); ++it) {
            if (auto *child = it.currentFrame()) {
                if (auto *table = qobject_cast<QTextTable *>(child)) this->table(table);
                else this->frame(child);
            } else if (it.currentBlock().isValid()) {
                this->block(it.currentBlock());
            }
        }
    }

private:
    void add(const QString &kind, int quote, int indent, QVariantMap data)
    {
        endCode();
        const QVariantMap before = blocks.isEmpty() ? QVariantMap() : blocks.last().toMap();
        const bool joins = quote > 0 && before.value("quote").toInt() > 0;
        if (!joins) m_tone = kind == QLatin1String("text") && quote > 0 ? toneOf(data.value("plain").toString()) : QString();
        // How much room is above, in small steps: list items are close, a heading starts something new.
        const int level = data.value("level").toInt();
        const bool item = !data.value("marker").toString().isEmpty();
        const int gap = blocks.isEmpty() ? 0 : level > 0 ? (level < 3 ? 6 : 4) : item && !before.value("marker").toString().isEmpty() ? 1 : 3;
        data.insert("kind", kind);
        data.insert("quote", quote);
        data.insert("indent", indent);
        data.insert("gap", gap);
        data.insert("join", joins);
        data.insert("tone", m_tone);
        if (!data.contains("rtl")) data.insert("rtl", false);
        blocks << data;
    }

    void block(const QTextBlock &block)
    {
        const QTextBlockFormat format = block.blockFormat();
        const int quote = format.intProperty(QTextFormat::BlockQuoteLevel);
        QTextList *list = block.textList();
        const int indent = list ? list->format().indent() : format.indent();
        if (format.hasProperty(QTextFormat::BlockCodeFence)) {
            const QString lang = format.stringProperty(QTextFormat::BlockCodeLanguage);
            QString text = block.text();
            text.replace(QChar::LineSeparator, QLatin1Char('\n'));
            // The lines of one block of code come one by one; they are joined once, at its end.
            if (m_code == block.blockNumber() && !blocks.isEmpty()) {
                const QVariantMap code = blocks.last().toMap();
                if (code.value("kind") == QLatin1String("code") && code.value("lang") == lang && code.value("quote") == quote && code.value("indent") == indent) {
                    m_lines << text;
                    ++m_code;
                    return;
                }
            }
            add(QStringLiteral("code"), quote, indent, {{"lang", lang}});
            m_code = block.blockNumber() + 1;
            m_lines << text;
            return;
        }
        if (format.hasProperty(QTextFormat::BlockTrailingHorizontalRulerWidth)) {
            add(QStringLiteral("rule"), quote, indent, {});
            return;
        }
        const QString words = plain(block);
        if (words.isEmpty()) return;
        QString marker;
        // Qt leaves the box of a task on the blocks after it: only a list item has one.
        if (list && format.marker() == QTextBlockFormat::MarkerType::Checked) {
            marker = QStringLiteral("done");
        } else if (list && format.marker() == QTextBlockFormat::MarkerType::Unchecked) {
            marker = QStringLiteral("todo");
        } else if (list) {
            const QTextListFormat style = list->format();
            if (style.style() == QTextListFormat::ListDecimal) marker = QStringLiteral("%1.").arg(style.start() + list->itemNumber(block));
            else marker = indent > 1 ? QStringLiteral("\u25e6") : QStringLiteral("\u2022");
        }
        add(QStringLiteral("text"), quote, indent,
            {{"html", html(block)}, {"plain", words}, {"level", format.headingLevel()}, {"marker", marker}, {"rtl", words.isRightToLeft()}});
    }

    void table(QTextTable *table)
    {
        QStringList cells, words;
        QVariantList longest, longestWord; // characters, by column: what the widths are made from
        for (int column = 0; column < table->columns(); ++column) {
            longest << 0;
            longestWord << 0;
        }
        for (int row = 0; row < table->rows(); ++row) {
            for (int column = 0; column < table->columns(); ++column) {
                const QTextTableCell cell = table->cellAt(row, column);
                QStringList rich, text;
                for (auto it = cell.begin(); !it.atEnd(); ++it) {
                    const QTextBlock block = it.currentBlock();
                    if (!block.isValid() || plain(block).isEmpty()) continue;
                    rich << html(block, row == 0); // the heading row is heavy as a whole
                    text << plain(block);
                }
                const QString all = text.join(QLatin1Char(' '));
                longest[column] = qMax(longest[column].toInt(), int(all.size()));
                for (const QString &word : all.split(QLatin1Char(' ')))
                    longestWord[column] = qMax(longestWord[column].toInt(), int(word.size()));
                cells << rich.join(QStringLiteral("<br>"));
                words << all;
            }
        }
        // A very long table is several, each under the heading row: the Inbox draws only so many rows at a time.
        constexpr int kRows = 100;
        const int columns = table->columns(), body = table->rows() - 1;
        for (int from = 0; from == 0 || from < body; from += kRows) {
            const int count = qBound(0, body - from, kRows);
            const QStringList part = cells.mid(0, columns) + cells.mid(columns * (1 + from), columns * count);
            const QStringList text = words.mid(0, columns) + words.mid(columns * (1 + from), columns * count);
            add(QStringLiteral("table"), 0, 0,
                {{"columns", columns}, {"cells", part}, {"longest", longest}, {"longestWord", longestWord},
                 {"plain", text.join(QLatin1Char(' '))}, {"rtl", !words.isEmpty() && words.first().isRightToLeft()}});
        }
    }

    QString m_tone;
    QStringList m_lines; // of the code block being read
    int m_code = -1; // the number of the block that would continue the last code block
};

} // namespace

QVariantList markdownBlocks(const QString &markdown)
{
    QTextDocument document;
    document.setMarkdown(sanitizeMarkdown(markdown), QTextDocument::MarkdownFeatures(QTextDocument::MarkdownDialectGitHub | QTextDocument::MarkdownNoHTML));
    Reader reader;
    reader.frame(document.rootFrame());
    reader.endCode();
    return reader.blocks;
}

QString markdownPreview(const QString &markdown)
{
    constexpr int kLength = 200;
    QString out;
    const QVariantList blocks = markdownBlocks(markdown.left(1000));
    for (const auto &value : blocks) {
        const QVariantMap block = value.toMap();
        if (block.value("kind") != QLatin1String("text") || block.value("level").toInt() > 0) continue;
        if (!out.isEmpty()) out += QLatin1Char(' ');
        out += block.value("plain").toString();
        if (out.size() >= kLength) break;
    }
    return out.left(kLength);
}

} // namespace sy

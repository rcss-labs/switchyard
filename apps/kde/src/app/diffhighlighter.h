// Colours the lines of a patch shown in a text field, so that all of it can be selected as one text.
#pragma once

#include <QColor>
#include <QPointer>
#include <QQuickTextDocument>
#include <QSyntaxHighlighter>

class DiffHighlighter : public QSyntaxHighlighter {
    Q_OBJECT
    Q_PROPERTY(QQuickTextDocument *textDocument READ textDocument WRITE setTextDocument NOTIFY changed)
    Q_PROPERTY(QColor added MEMBER m_added NOTIFY changed)
    Q_PROPERTY(QColor removed MEMBER m_removed NOTIFY changed)
    Q_PROPERTY(QColor hunk MEMBER m_hunk NOTIFY changed)

public:
    explicit DiffHighlighter(QObject *parent = nullptr) : QSyntaxHighlighter(parent)
    {
        connect(this, &DiffHighlighter::changed, this, [this] { rehighlight(); });
    }
    QQuickTextDocument *textDocument() const { return m_document; }
    void setTextDocument(QQuickTextDocument *document)
    {
        if (document == m_document) return;
        m_document = document;
        setDocument(document ? document->textDocument() : nullptr);
        Q_EMIT changed();
    }

Q_SIGNALS:
    void changed();

protected:
    void highlightBlock(const QString &line) override
    {
        QTextCharFormat format;
        if (line.startsWith(u"+++") || line.startsWith(u"---") || line.startsWith(u"diff ")) format.setFontWeight(QFont::DemiBold);
        else if (line.startsWith(u'+')) format = colored(m_added);
        else if (line.startsWith(u'-')) format = colored(m_removed);
        else if (line.startsWith(u"@@")) format.setForeground(m_hunk);
        else return;
        setFormat(0, line.size(), format);
    }

private:
    static QTextCharFormat colored(const QColor &ink)
    {
        QTextCharFormat format;
        format.setForeground(ink);
        QColor wash = ink;
        wash.setAlphaF(0.10);
        format.setBackground(wash);
        return format;
    }
    QPointer<QQuickTextDocument> m_document;
    QColor m_added, m_removed, m_hunk;
};

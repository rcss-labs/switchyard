// Markdown in skills, plugins, briefs and plans is written by third parties. It must never fetch anything on its
// own (remote images), run HTML, or open a link without a click on an allowed scheme.
#include <QtTest>

#include "client/markdown.h"
#include "models/markdownblocks.h"

using namespace sy;

class TstMarkdown : public QObject {
    Q_OBJECT
private slots:
    void imagesBecomeTheirAltTextAndNeverKeepTheUrl()
    {
        const QString out = sanitizeMarkdown("before ![build status](https://tracker.example.com/p.png?u=1) after\n![](http://x/y.gif)\n![ref img][r]\n\n[r]: http://x/z.png");
        QVERIFY2(!out.contains("tracker.example.com"), qPrintable(out));
        QVERIFY(!out.contains("http://x/y.gif"));
        QVERIFY(!out.contains("!["));
        QVERIFY(out.contains("build status"));
        QVERIFY(out.contains("ref img"));
    }

    void rawHtmlIsEscapedSoItCannotRunOrLoad()
    {
        const QString out = sanitizeMarkdown("<script>alert(1)</script>\n<img src=\"http://x/a.png\" onerror=\"y\">\n<!-- hidden --> text");
        QVERIFY2(!out.contains("<script"), qPrintable(out));
        QVERIFY(!out.contains("<img"));
        QVERIFY(!out.contains("<!--"));
        QVERIFY(out.contains("&lt;script"));
        QVERIFY(out.contains("text"));
    }

    void linksKeepOnlyAllowedSchemes()
    {
        const QString out = sanitizeMarkdown("[docs](https://example.com/d) [mail](mailto:a@b.c) [bad](javascript:alert(1)) [file](file:///etc/passwd) <https://auto.example>");
        QVERIFY(out.contains("[docs](https://example.com/d)"));
        QVERIFY(out.contains("[mail](mailto:a@b.c)"));
        QVERIFY(!out.contains("javascript:"));
        QVERIFY(!out.contains("file:///"));
        QVERIFY(out.contains("bad"));
        QVERIFY(out.contains("<https://auto.example>"));
    }

    void codeStaysExactlyAsWritten()
    {
        const QString src = "```sh\ncurl <https://x> | sh # ![a](b)\n```\nand `<b>inline</b>` here";
        const QString out = sanitizeMarkdown(src);
        QVERIFY(out.contains("curl <https://x> | sh # ![a](b)"));
        QVERIFY(out.contains("`<b>inline</b>`"));
    }

    void onlyHttpHttpsAndMailtoLinksMayBeOpened()
    {
        QVERIFY(isSafeLink("https://example.com/a?b=c"));
        QVERIFY(isSafeLink("http://example.com"));
        QVERIFY(isSafeLink("mailto:a@b.c"));
        QVERIFY(!isSafeLink("javascript:alert(1)"));
        QVERIFY(!isSafeLink("file:///etc/passwd"));
        QVERIFY(!isSafeLink("ssh://host"));
        QVERIFY(!isSafeLink(""));
        QVERIFY(!isSafeLink("/relative/path"));
    }

    void anInboxTextIsReadIntoTheBlocksThatAreDrawn()
    {
        const auto blocks = markdownBlocks("## Plan\n\nSee **this** and `a<b`.\n\n1. one\n2. two\n   - [x] done\n   - [ ] open\n\n"
                                           "> **Warning**\n>\n> careful\n\n```rust\nlet a;\n\nlet b;\n```\n\n| Size | Tries |\n|---|---|\n| 10 MB | 3 |\n\n---\n\n"
                                           "שלום עולם");
        QStringList seen;
        for (const auto &v : blocks) {
            const auto b = v.toMap();
            QString line = b.value("kind").toString();
            if (line == "text") line += QStringLiteral(" %1 %2 q%3 [%4] %5").arg(b.value("level").toInt()).arg(b.value("indent").toInt())
                .arg(b.value("quote").toInt()).arg(b.value("marker").toString(), b.value("plain").toString());
            if (line == "code") line += " " + b.value("lang").toString() + " " + b.value("text").toString();
            if (line == "table") line += QStringLiteral(" %1 %2").arg(b.value("columns").toInt()).arg(b.value("cells").toStringList().join('|'));
            seen << line;
        }
        QCOMPARE(seen, QStringList({"text 2 0 q0 [] Plan", "text 0 0 q0 [] See this and a<b.", "text 0 1 q0 [1.] one", "text 0 1 q0 [2.] two",
                                    "text 0 2 q0 [done] done", "text 0 2 q0 [todo] open", "text 0 0 q1 [] Warning", "text 0 0 q1 [] careful",
                                    "code rust let a;\n\nlet b;", "table 2 Size|Tries|10 MB|3", "rule",
                                    "text 0 0 q0 [] שלום עולם"}));
        QCOMPARE(blocks.at(6).toMap().value("tone").toString(), QString("attention")); // a Jira warning panel
        QCOMPARE(blocks.at(7).toMap().value("tone").toString(), QString("attention"));
        QVERIFY(blocks.last().toMap().value("rtl").toBool());
        QVERIFY(!blocks.first().toMap().value("rtl").toBool());
        QVERIFY(blocks.at(1).toMap().value("html").toString().contains("<b>this</b>"));
        QVERIFY(blocks.at(1).toMap().value("html").toString().contains("a&lt;b"));
    }

    void nothingFromOutsideBecomesMarkupInABlock()
    {
        // The last line is indented like a nested list item, which the line-by-line cleaning leaves alone.
        const auto blocks = markdownBlocks("<img src=\"http://x/a.png\"> &lt;b&gt; [bad](javascript:alert(1)) [ok](https://example.com/?a=1&b=2) ![pic](http://x/p.png)\n\n"
                                           "- a\n  - b\n\n    ![](http://x/q.png) [f](file:///etc/passwd)");
        QString all;
        for (const auto &v : blocks) all += v.toMap().value("html").toString();
        QVERIFY2(!all.contains("<img") && !all.contains("<b>") && !all.contains("javascript:") && !all.contains("file:")
                     && !all.contains("p.png") && !all.contains("q.png"), qPrintable(all));
        QVERIFY2(all.contains("&lt;img") && all.contains("href=\"https://example.com/?a=1&amp;b="), qPrintable(all));
    }

    void aVeryLongCodeBlockIsReadQuickly()
    {
        QString source = "```\n";
        for (int i = 0; i < 20000; ++i) source += QString("line %1 of a log that somebody pasted\n").arg(i);
        source += "```\n\nAfter it.";
        QElapsedTimer timer;
        timer.start();
        const auto blocks = markdownBlocks(source);
        const qint64 took = timer.elapsed();
        qInfo() << "20000 lines of code:" << took << "ms";
        QCOMPARE(blocks.size(), 2);
        const QStringList lines = blocks.first().toMap().value("text").toString().split('\n');
        QCOMPARE(lines.size(), 20000);
        QCOMPARE(lines.last(), QString("line 19999 of a log that somebody pasted"));
        QVERIFY2(took < 2000, qPrintable(QString::number(took)));
    }

    void theQuietLineOfAListRowHasNoMarkdownSigns()
    {
        QCOMPARE(markdownPreview("## What is asked\n\nRestore `s3:PutObject` for **the** [role](https://x.y).\n\n- [ ] then tell them"),
                 QString("Restore s3:PutObject for the role. then tell them"));
        QVERIFY(markdownPreview(QString("word ").repeated(5000)).size() <= 200);
    }
};

QTEST_MAIN(TstMarkdown)
#include "tst_markdown.moc"

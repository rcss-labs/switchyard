// Markdown in skills, plugins, briefs and plans is written by third parties. It must never fetch anything on its
// own (remote images), run HTML, or open a link without a click on an allowed scheme.
#include <QtTest>

#include "client/markdown.h"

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
};

QTEST_APPLESS_MAIN(TstMarkdown)
#include "tst_markdown.moc"

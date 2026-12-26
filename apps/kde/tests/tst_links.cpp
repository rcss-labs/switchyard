#include <QFile>
#include <QTemporaryDir>
#include <QtTest>

#include "client/links.h"

using namespace sy;

class TstLinks : public QObject {
    Q_OBJECT
private slots:
    void onlyHttpsIsOpened()
    {
        QCOMPARE(linkToOpen("https://example.atlassian.net/browse/DO-1", ""), QString("https://example.atlassian.net/browse/DO-1"));
        QCOMPARE(linkToOpen("http://example.com/x", ""), QString());
        for (const char *bad : {"file:///etc/passwd", "javascript:alert(1)", "ssh://host/x", "slack://channel?team=T1&id=C1", "mailto:a@b.c",
                                "data:text/html,hi", "//example.com/x", "/etc/passwd", "example.com", "", "https://", "  https://example.com"})
            QVERIFY2(linkToOpen(bad, "").isEmpty(), bad);
    }

    void httpIsOpenedForAYumdrakeOnThisComputerOnly()
    {
        const QString local = "http://localhost:18280";
        QCOMPARE(linkToOpen(local + "/runs/4812", "", local), local + "/runs/4812");
        QVERIFY(linkToOpen("http://localhost:9/runs/1", "", local).isEmpty());
        QVERIFY(linkToOpen("http://yum.example.com/runs/1", "", "http://yum.example.com").isEmpty());
        QVERIFY(linkToOpen(local + "/runs/1", "", "https://localhost:18280").isEmpty());
        QCOMPARE(sourceLinkLabel(SourceKind::Yumdrake), QString("Open in Yumdrake"));
        QCOMPARE(sourceLinkLabel(SourceKind::Aws), QString("Open in AWS"));
    }

    void aYumdrakeItemOpensOnlyAtItsOwnServer()
    {
        const QString server = "https://yum.example.com";
        auto open = [&](const QString &url, const QString &at) { return sourceLinkToOpen(SourceKind::Yumdrake, url, "", at); };
        QCOMPARE(open(server + "/runs/4812", server), server + "/runs/4812");
        QCOMPARE(open("https://yum.example.com:443/runs/1", server), QString("https://yum.example.com:443/runs/1"));
        for (const char *other : {"https://evil.example/runs/1", "https://yum.example.com:8443/runs/1", "http://yum.example.com/runs/1"})
            QVERIFY2(open(other, server).isEmpty(), other);
        QVERIFY(open(server + "/runs/1", "").isEmpty());
        QCOMPARE(open("http://localhost:18280/runs/1", "http://localhost:18280"), QString("http://localhost:18280/runs/1"));
        // Other sources are not held to that server.
        QCOMPARE(sourceLinkToOpen(SourceKind::Github, "https://github.com/a/b", "", server), QString("https://github.com/a/b"));
    }

    void httpIsOpenedOnlyForTheConfiguredHttpJiraHost()
    {
        const QString jira = "http://jira.internal:8080";
        QCOMPARE(linkToOpen("http://jira.internal:8080/browse/DO-1", jira), QString("http://jira.internal:8080/browse/DO-1"));
        QVERIFY(linkToOpen("http://evil.example/browse/DO-1", jira).isEmpty());
        QVERIFY(linkToOpen("http://jira.internal:9999/x", jira).isEmpty()); // another port is another service
        QVERIFY(linkToOpen("http://jira.internal:8080/x", "https://jira.internal").isEmpty()); // a Jira configured as https never opens as http
        QVERIFY(linkToOpen("http://jira.internal:8080/x", "").isEmpty());
    }

    void aLinkWithCredentialsOrControlCharactersIsNotOpened()
    {
        QVERIFY(linkToOpen("https://user:pass@example.com/", "").isEmpty());
        QVERIFY(linkToOpen("https://example.com/a\nb", "").isEmpty());
        QVERIFY(linkToOpen("https://exa mple.com/", "").isEmpty());
    }

    void linksAreNamedBySource()
    {
        QCOMPARE(sourceLinkLabel(SourceKind::Jira), QString("Open in Jira"));
        QCOMPARE(sourceLinkLabel(SourceKind::Github), QString("Open in GitHub"));
        QCOMPARE(sourceLinkLabel(SourceKind::Slack), QString("Open in Slack"));
    }

    void theFolderButtonSaysWhichProgramItUses()
    {
        auto a = folderAction("local", "/work/a", true, true);
        QVERIFY(a.enabled);
        QCOMPARE(a.label, QString("Open in VS Code"));
        QVERIFY(a.reason.isEmpty());
        a = folderAction("", "/work/a", true, false);
        QVERIFY(a.enabled);
        QCOMPARE(a.label, QString("Open folder"));
    }

    void theFolderButtonSaysWhyItIsOff()
    {
        auto remote = folderAction("debian-box", "/work/a", true, true);
        QVERIFY(!remote.enabled);
        QVERIFY(remote.reason.contains("debian-box"));
        QCOMPARE(remote.label, QString("Open in VS Code"));
        auto gone = folderAction("local", "/work/a", false, false);
        QVERIFY(!gone.enabled);
        QVERIFY(!gone.reason.isEmpty());
        QCOMPARE(gone.label, QString("Open folder"));
        QVERIFY(!folderAction("local", "", true, true).enabled);
        QVERIFY(!folderAction("local", "relative/dir", true, true).enabled);
    }

    void vsCodeIsFoundByNameInOrder()
    {
        QTemporaryDir a, b;
        auto tool = [](const QTemporaryDir &d, const QString &name) {
            QFile f(d.filePath(name));
            QVERIFY(f.open(QIODevice::WriteOnly));
            f.write("#!/bin/sh\n");
            f.close();
            f.setPermissions(QFileDevice::ReadOwner | QFileDevice::WriteOwner | QFileDevice::ExeOwner);
        };
        QCOMPARE(findVsCode({a.path(), b.path()}), QString());
        tool(b, "code-insiders");
        QCOMPARE(findVsCode({a.path(), b.path()}), b.filePath("code-insiders"));
        tool(b, "code");
        QCOMPARE(findVsCode({a.path(), b.path()}), b.filePath("code")); // plain code beats insiders
        tool(a, "com.visualstudio.code");
        QCOMPARE(findVsCode({a.path(), b.path()}), b.filePath("code"));
    }

    void theSearchCoversSnapAndFlatpak()
    {
        const auto dirs = vsCodeSearchDirs();
        QVERIFY(dirs.contains("/snap/bin"));
        QVERIFY(dirs.contains("/var/lib/flatpak/exports/bin"));
    }
};

QTEST_MAIN(TstLinks)
#include "tst_links.moc"

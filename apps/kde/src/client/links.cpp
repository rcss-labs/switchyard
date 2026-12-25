#include "links.h"

#include <QDesktopServices>
#include <QDir>
#include <QFileInfo>
#include <QHostAddress>
#include <QProcess>
#include <QStandardPaths>
#include <tuple>

namespace sy {

QString linkToOpen(const QString &url, const QString &jiraBaseUrl, const QString &yumdrakeUrl)
{
    if (url.isEmpty() || url != url.trimmed()) return {};
    for (const QChar c : url) if (c.isSpace() || c.category() == QChar::Other_Control) return {};
    const QUrl parsed(url, QUrl::StrictMode);
    if (!parsed.isValid() || parsed.host().isEmpty() || !parsed.userInfo().isEmpty()) return {};
    const QString scheme = parsed.scheme().toLower();
    if (scheme == QLatin1String("https")) return url;
    if (scheme != QLatin1String("http")) return {};
    // Plain http is accepted for a service the owner set up that way, for that host and port only: a Jira, or a
    // Yumdrake on this computer.
    const auto sameService = [&](const QString &base) {
        const QUrl service(base, QUrl::StrictMode);
        return service.isValid() && service.scheme().toLower() == QLatin1String("http")
            && service.host().compare(parsed.host(), Qt::CaseInsensitive) == 0 && service.port(80) == parsed.port(80);
    };
    const QString host = parsed.host();
    const bool loopback = host == QLatin1String("localhost") || QHostAddress(host).isLoopback();
    return sameService(jiraBaseUrl) || (loopback && sameService(yumdrakeUrl)) ? url : QString();
}

QString sourceLinkToOpen(SourceKind kind, const QString &url, const QString &jiraBaseUrl, const QString &yumdrakeUrl)
{
    if (kind == SourceKind::Yumdrake) {
        const auto origin = [](const QString &address) {
            const QUrl u(address, QUrl::StrictMode);
            const QString scheme = u.scheme().toLower();
            return std::make_tuple(scheme, u.host().toLower(), u.port(scheme == QLatin1String("http") ? 80 : 443));
        };
        if (yumdrakeUrl.isEmpty() || origin(url) != origin(yumdrakeUrl)) return {};
    }
    return linkToOpen(url, jiraBaseUrl, yumdrakeUrl);
}

QString sourceLinkLabel(SourceKind kind)
{
    switch (kind) {
    case SourceKind::Jira: return QStringLiteral("Open in Jira");
    case SourceKind::Github: return QStringLiteral("Open in GitHub");
    case SourceKind::Slack: return QStringLiteral("Open in Slack");
    case SourceKind::Yumdrake: return QStringLiteral("Open in Yumdrake");
    case SourceKind::Aws: return QStringLiteral("Open in AWS");
    }
    return QStringLiteral("Open link");
}

FolderAction folderAction(const QString &host, const QString &path, bool folderExists, bool vsCodeInstalled)
{
    FolderAction a;
    a.label = vsCodeInstalled ? QStringLiteral("Open in VS Code") : QStringLiteral("Open folder");
    if (!host.isEmpty() && host != QLatin1String("local"))
        a.reason = QStringLiteral("This agent runs on %1. Its folder is not on this computer.").arg(host);
    else if (path.isEmpty() || !QDir::isAbsolutePath(path))
        a.reason = QStringLiteral("This agent has no folder yet.");
    else if (!folderExists)
        a.reason = QStringLiteral("The folder does not exist yet, or was removed.");
    a.enabled = a.reason.isEmpty();
    return a;
}

QStringList vsCodeSearchDirs()
{
    QStringList dirs = QString::fromLocal8Bit(qgetenv("PATH")).split(QDir::listSeparator(), Qt::SkipEmptyParts);
    const QString home = QDir::homePath();
    for (const QString &extra : {QStringLiteral("/snap/bin"), QStringLiteral("/var/lib/flatpak/exports/bin"), home + "/.local/share/flatpak/exports/bin"})
        if (!dirs.contains(extra)) dirs << extra;
    return dirs;
}

QString findVsCode(const QStringList &dirs)
{
    // "com.visualstudio.code" is the launcher flatpak exports; it takes a folder like `code` does.
    for (const char *name : {"code", "code-insiders", "com.visualstudio.code"}) {
        const QString found = QStandardPaths::findExecutable(QLatin1String(name), dirs);
        if (!found.isEmpty()) return found;
    }
    return {};
}

namespace {
class SystemOpener : public LinkOpener {
public:
    bool openUrl(const QUrl &url) override { return QDesktopServices::openUrl(url); }
    bool start(const QString &program, const QStringList &arguments) override { return QProcess::startDetached(program, arguments); }
    QString vsCode() const override { return findVsCode(vsCodeSearchDirs()); }
    bool folderExists(const QString &path) const override { return QFileInfo(path).isDir(); }
};
}

std::unique_ptr<LinkOpener> systemLinkOpener() { return std::make_unique<SystemOpener>(); }

} // namespace sy

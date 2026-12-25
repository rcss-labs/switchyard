// What may be opened from an inbox item or an agent, and how its folder is opened. Decisions live here (not in QML) so
// the screens can change without changing them.
#pragma once

#include <QString>
#include <QStringList>
#include <QUrl>
#include <memory>

#include "wire.h"

namespace sy {

/// The address to open for a link that came from outside (a ticket, a pull request, a message), or "" when it must not
/// be opened. Only https; http only when it is the host of the Jira base URL the owner configured as http, or a Yumdrake
/// server on this computer.
/// Never file:, a custom scheme or a script.
QString linkToOpen(const QString &url, const QString &jiraBaseUrl, const QString &yumdrakeUrl = {});

/// linkToOpen for the link of an inbox item: a Yumdrake item opens only at its own server, `yumdrakeUrl`.
QString sourceLinkToOpen(SourceKind kind, const QString &url, const QString &jiraBaseUrl, const QString &yumdrakeUrl);

/// "Open in Jira", "Open in GitHub", "Open in Slack", "Open in Yumdrake", "Open in AWS".
QString sourceLinkLabel(SourceKind kind);

/// The button that opens an agent's folder.
struct FolderAction {
    QString label;   // "Open in VS Code" or "Open folder"
    bool enabled = false;
    QString reason;  // why it is disabled, in short words; empty when enabled
};
/// `host` is the agent's host name ("local" or empty is this computer).
FolderAction folderAction(const QString &host, const QString &path, bool folderExists, bool vsCodeInstalled);

/// Directories searched for VS Code: PATH, then where snap and flatpak put their launchers.
QStringList vsCodeSearchDirs();
/// Full path of `code`, else `code-insiders`, else the flatpak launcher; empty when none is installed.
QString findVsCode(const QStringList &dirs);

/// The system calls, so tests can look at what would happen.
class LinkOpener {
public:
    virtual ~LinkOpener() = default;
    virtual bool openUrl(const QUrl &url) = 0;
    /// Starts a program with an argument list (never a shell string), not waiting for it.
    virtual bool start(const QString &program, const QStringList &arguments) = 0;
    virtual QString vsCode() const = 0;
    virtual bool folderExists(const QString &path) const = 0;
};
std::unique_ptr<LinkOpener> systemLinkOpener();

} // namespace sy

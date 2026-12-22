#include <KAboutData>
#include <QApplication>
#include <QCommandLineParser>
#include <QIcon>
#include <QQuickStyle>
#include <QQmlEngine>

#include "adminauth.h"
#include "appcontroller.h"
#include "themeapplier.h"
#include "mainwindow.h"
#include "viewstate.h"
#include "terminalslot.h"

int main(int argc, char **argv)
{
    QApplication app(argc, argv);
    QApplication::setOrganizationName(QStringLiteral("RCSS Labs"));
    QApplication::setApplicationName(QStringLiteral("switchyard"));
    QApplication::setApplicationDisplayName(QStringLiteral("Switchyard"));
    QApplication::setDesktopFileName(QStringLiteral("com.rcsslabs.switchyard"));
    QApplication::setApplicationVersion(QStringLiteral(SWITCHYARD_VERSION));
    if (qEnvironmentVariableIsEmpty("QT_QUICK_CONTROLS_STYLE")) QQuickStyle::setStyle(QStringLiteral("org.kde.desktop"));

    KAboutData about(QStringLiteral("switchyard"), QStringLiteral("Switchyard"), QStringLiteral(SWITCHYARD_VERSION),
                     QStringLiteral("Native desktop for working with AI coding agents"), KAboutLicense::MIT);
    about.setDesktopFileName(QStringLiteral("com.rcsslabs.switchyard"));
    KAboutData::setApplicationData(about);

    QCommandLineParser parser;
    parser.setApplicationDescription(about.shortDescription());
    parser.addHelpOption();
    parser.addVersionOption();
    QCommandLineOption socketOption({QStringLiteral("s"), QStringLiteral("socket")}, QStringLiteral("Core socket path (default: $SWITCHYARD_SOCKET or $XDG_RUNTIME_DIR/switchyard.sock)"), QStringLiteral("path"));
    parser.addOption(socketOption);
    parser.process(app);

    // Plasma sets the icon theme. Elsewhere (a plain GNOME or minimal session) fall back to Breeze, which ships
    // with this package's dependencies, so icons never silently disappear.
    QIcon::setFallbackThemeName(QStringLiteral("breeze"));
    registerSwitchyardQmlTypes();

    KWalletAuthenticator authenticator;
    AppController controller;
    // Fixed now, before any update replaces the files: afterwards Linux reports this path as "... (deleted)".
    controller.setExecutablePath(QCoreApplication::applicationFilePath());
    controller.setAppVersion(QStringLiteral(SWITCHYARD_VERSION));
    controller.setAuthenticator(&authenticator);
    ViewState viewState(ViewState::defaultPath());
    KColorSchemeApplier themeApplier;
    controller.setThemeApplier(&themeApplier); // before the saved view state, which carries the Theme setting
    controller.setViewState(&viewState);
    MainWindow window(&controller, &authenticator);
    window.show();
    controller.connectToCore(parser.value(socketOption));
    return app.exec();
}

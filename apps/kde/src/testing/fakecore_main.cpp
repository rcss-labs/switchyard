// `switchyard-fake-core <socket-path>`: a fake daemon with demo data, for trying the UI without the Rust Core.
#include <QCoreApplication>
#include <QTextStream>

#include "fakedaemon.h"

int main(int argc, char **argv)
{
    QCoreApplication app(argc, argv);
    if (app.arguments().size() != 2 || app.arguments().at(1) == QLatin1String("--help")) {
        QTextStream(stderr) << "usage: switchyard-fake-core <socket-path>\n";
        return app.arguments().size() == 2 ? 0 : 2;
    }
    FakeServer server(app.arguments().at(1));
    FakeDaemon daemon(server);
    daemon.seedDemo();
    daemon.seedTemplates();
    daemon.seedPulls();
    daemon.seedSearch();
    daemon.seedInboxSamples();
    daemon.seedYumdrake();
    daemon.seedAws();
    // SY_FAKE_UPDATE=0.2.0 puts that version on offer, so the update banner and "Update Now" can be tried by hand.
    if (const auto version = qEnvironmentVariable("SY_FAKE_UPDATE"); !version.isEmpty()) {
        daemon.updateStepMs = 700;
        daemon.restartGapMs = 3000;
        daemon.offerUpdate(version);
    }
    if (!server.listen()) {
        QTextStream(stderr) << "cannot listen on " << app.arguments().at(1) << "\n";
        return 1;
    }
    QTextStream(stdout) << "listening on " << app.arguments().at(1) << Qt::endl;
    return app.exec();
}

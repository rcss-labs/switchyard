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
    if (!server.listen()) {
        QTextStream(stderr) << "cannot listen on " << app.arguments().at(1) << "\n";
        return 1;
    }
    QTextStream(stdout) << "listening on " << app.arguments().at(1) << Qt::endl;
    return app.exec();
}

// Optional compiled runner: bench-qt <scenario> -- <mode> <frames> <vsync>
// Bench.qml reads the arguments after "--" from Qt.application.arguments.
#include <QGuiApplication>
#include <QQmlApplicationEngine>
#include <QUrl>

int main(int argc, char *argv[])
{
    QGuiApplication app(argc, argv);
    const QString scenario = argc > 1 ? QString::fromLocal8Bit(argv[1]) : QStringLiteral("hello");

    QQmlApplicationEngine engine;
    QObject::connect(&engine, &QQmlApplicationEngine::objectCreationFailed, &app,
                     [] { QCoreApplication::exit(1); }, Qt::QueuedConnection);
    // The scenario files start with a small letter, so they are not QML
    // types: load them by their resource path.
    engine.load(QUrl(QStringLiteral("qrc:/qt/qml/Bench/%1.qml").arg(scenario)));
    return app.exec();
}

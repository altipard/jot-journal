// Jot — quick Markdown notes that save themselves.

#include <QGuiApplication>
#include <QIcon>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QQuickStyle>
#include <QUrl>

#include "backend.h"
#include "cli.h"
#include "theme.h"
#include "translator.h"

int main(int argc, char *argv[]) {
    QStringList arguments;
    for (int i = 0; i < argc; ++i)
        arguments << QString::fromLocal8Bit(argv[i]);

    // Commands run without a display, from a terminal, script, or agent.
    const bool command = Cli::isCommand(arguments);
    if (command)
        qputenv("QT_QPA_PLATFORM", "offscreen");

    QGuiApplication app(argc, argv);
    app.setApplicationName("jot");
    app.setApplicationVersion("0.1.0");

    if (command)
        return Cli::run(arguments);

    // Matches the window to jot.desktop, so the compositor (Wayland app_id)
    // and the launcher pick up the installed icon.
    app.setDesktopFileName("jot");
    app.setWindowIcon(QIcon::fromTheme("jot"));

    QQuickStyle::setStyle("Material");

    // Installed before anything is translated, and every qsTr() binding is
    // re-evaluated when the Omarchy language changes.
    Translator translator;
    app.installTranslator(&translator);

    // `jot open ID` and `jot open --dir PATH` pick the folder and note.
    QString directory, openId;
    for (int i = 1; i < arguments.size(); ++i) {
        if (arguments[i] == "--dir" && i + 1 < arguments.size())
            directory = arguments[++i];
        else if (arguments[i].startsWith("--dir="))
            directory = arguments[i].mid(6);
        else if (arguments[i] != "open" && !arguments[i].startsWith("--"))
            openId = arguments[i];
    }

    Theme theme;
    Backend backend(directory);
    QObject::connect(&app, &QGuiApplication::aboutToQuit, &backend, &Backend::close);

    QQmlApplicationEngine engine;
    QObject::connect(&translator, &Translator::changed, &engine, &QQmlEngine::retranslate);
    engine.rootContext()->setContextProperty("translator", &translator);
    engine.rootContext()->setContextProperty("theme", &theme);
    engine.rootContext()->setContextProperty("backend", &backend);
    engine.load(QUrl("qrc:/Main.qml"));
    if (engine.rootObjects().isEmpty())
        return 1;

    const QString id = openId.isEmpty() ? QString() : backend.resolve(openId);
    if (!id.isEmpty())
        backend.open(id);
    else
        backend.start();

    return app.exec();
}

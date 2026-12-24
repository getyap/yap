#include "yap-linux/src/window/app.h"
#include "yap-linux/src/window/app.cxx.h"

#include <QApplication>
#include <QIcon>
#include <QMetaObject>
#include <QPointer>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QQuickStyle>
#include <QString>
#include <QUrl>
#include <QVariant>
#include <QWindow>

namespace {
QPointer<QObject> g_root_window;
}

std::int32_t run_window(rust::Str initial_tab)
{
    static int argc = 1;
    static char name[] = "yap";
    static char *argv[] = {name, nullptr};
    QApplication app(argc, argv);

    QApplication::setOrganizationName(QStringLiteral("yap"));
    QApplication::setApplicationName(QStringLiteral("yap"));
    QApplication::setApplicationDisplayName(QStringLiteral("Yap"));
    QApplication::setDesktopFileName(QStringLiteral("io.github.mohiwalla.yap"));
    QApplication::setWindowIcon(QIcon(QStringLiteral(":/yap/assets/icon.png")));
    if (qEnvironmentVariableIsEmpty("QT_QUICK_CONTROLS_STYLE")) {
        QQuickStyle::setStyle(QStringLiteral("org.kde.desktop"));
    }

    QQmlApplicationEngine engine;
    const QString tab = QString::fromUtf8(initial_tab.data(), static_cast<qsizetype>(initial_tab.size()));
    engine.rootContext()->setContextProperty(QStringLiteral("yapInitialTab"), tab);
    engine.load(QUrl(QStringLiteral("qrc:/yap/src/window/Main.qml")));
    if (engine.rootObjects().isEmpty()) {
        return 1;
    }
    g_root_window = engine.rootObjects().constFirst();
    log_opened(initial_tab);
    const int rc = app.exec();
    g_root_window.clear();
    return rc;
}

void activate_window(rust::Str tab)
{
    const QString qtab = QString::fromUtf8(tab.data(), static_cast<qsizetype>(tab.size()));
    QMetaObject::invokeMethod(
        qApp,
        [qtab] {
            if (g_root_window) {
                QMetaObject::invokeMethod(
                    g_root_window.data(),
                    "selectTab",
                    Q_ARG(QVariant, QVariant(qtab)));
            }
            // Hidden while it finishes a download after being closed.
            if (auto *root = qobject_cast<QWindow *>(g_root_window.data()); root && !root->isVisible()) {
                root->show();
            }
            for (QWindow *window : QGuiApplication::topLevelWindows()) {
                if (window->isVisible()) {
                    window->raise();
                    window->requestActivate();
                }
            }
        },
        Qt::QueuedConnection);
}

void close_window()
{
    QMetaObject::invokeMethod(
        qApp,
        [] {
            if (auto *root = qobject_cast<QWindow *>(g_root_window.data())) {
                root->close();
            }
        },
        Qt::QueuedConnection);
}

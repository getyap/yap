use cxx_qt_build::{CxxQtBuilder, QResource, QResources, QmlModule};

fn main() {
    let builder = CxxQtBuilder::new_qml_module(QmlModule::new("io.github.mohiwalla.yap"))
        .qt_module("Gui")
        .qt_module("Widgets")
        .qt_module("Quick")
        .qt_module("QuickControls2")
        .qrc_resources(
            QResources::new().resource(QResource::new().prefix("/yap").files([
                "assets/icon.png",
                "src/window/Main.qml",
                "src/window/HistoryPage.qml",
                "src/window/ModelsPage.qml",
                "src/window/OnboardingPage.qml",
                "src/window/SettingsPage.qml",
                "src/window/AboutPage.qml",
                "src/window/CopyableCommand.qml",
                "src/window/StatusBadge.qml",
            ])),
        )
        .files([
            "src/window/app.rs",
            "src/window/model.rs",
            "src/window/models.rs",
            "src/window/onboarding.rs",
        ])
        .cpp_file("src/window/app.cpp");

    // Qt6 headers trigger hundreds of -Wsfinae-incomplete warnings on GCC 15/16.
    let builder = unsafe {
        builder.cc_builder(|cc| {
            cc.flag_if_supported("-Wno-sfinae-incomplete");
        })
    };
    builder.build();
}

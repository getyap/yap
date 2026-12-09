import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

Kirigami.ApplicationWindow {
    id: root

    title: "Yap"
    width: Kirigami.Units.gridUnit * 48
    height: Kirigami.Units.gridUnit * 34
    minimumWidth: Kirigami.Units.gridUnit * 28
    minimumHeight: Kirigami.Units.gridUnit * 22

    property string currentTab: "history"

    function selectTab(tabName) {
        const normalized = (tabName || "history").toLowerCase();
        if (normalized === "settings") {
            currentTab = "settings";
            settingsNavAction.checked = true;
            pageStack.clear();
            pageStack.push(Qt.resolvedUrl("SettingsPage.qml"));
        } else if (normalized === "about") {
            currentTab = "about";
            aboutNavAction.checked = true;
            pageStack.clear();
            pageStack.push(Qt.resolvedUrl("AboutPage.qml"));
        } else {
            currentTab = "history";
            historyNavAction.checked = true;
            pageStack.clear();
            pageStack.push(Qt.resolvedUrl("HistoryPage.qml"));
        }
    }

    globalDrawer: Kirigami.GlobalDrawer {
        isMenu: false
        modal: !root.wideScreen
        handleVisible: modal
        width: Kirigami.Units.gridUnit * 12

        header: Kirigami.AbstractApplicationHeader {
            contentItem: Row {
                spacing: Kirigami.Units.smallSpacing
                leftPadding: Kirigami.Units.largeSpacing

                Image {
                    anchors.verticalCenter: parent.verticalCenter
                    source: "qrc:/yap/assets/icon.png"
                    width: Kirigami.Units.iconSizes.medium
                    height: width
                    sourceSize: Qt.size(width * 2, height * 2)
                    fillMode: Image.PreserveAspectFit
                    smooth: true
                }
                Kirigami.Heading {
                    anchors.verticalCenter: parent.verticalCenter
                    level: 2
                    text: "Yap"
                }
            }
        }

        QQC2.ActionGroup {
            id: pages
            exclusive: true
        }

        actions: [
            Kirigami.Action {
                id: historyNavAction
                text: "History"
                icon.name: "view-history"
                checkable: true
                checked: root.currentTab === "history"
                QQC2.ActionGroup.group: pages
                onTriggered: if (root.currentTab !== "history") root.selectTab("history")
            },
            Kirigami.Action {
                id: settingsNavAction
                text: "Settings"
                icon.name: "configure"
                checkable: true
                checked: root.currentTab === "settings"
                QQC2.ActionGroup.group: pages
                onTriggered: if (root.currentTab !== "settings") root.selectTab("settings")
            },
            Kirigami.Action {
                id: aboutNavAction
                text: "About"
                icon.name: "help-about"
                checkable: true
                checked: root.currentTab === "about"
                QQC2.ActionGroup.group: pages
                onTriggered: if (root.currentTab !== "about") root.selectTab("about")
            }
        ]
    }

    Shortcut {
        sequences: [StandardKey.Close]
        onActivated: root.close()
    }

    pageStack.globalToolBar.style: Kirigami.ApplicationHeaderStyle.ToolBar

    Component.onCompleted: {
        selectTab(typeof yapInitialTab !== "undefined" ? yapInitialTab : "history");
    }
}

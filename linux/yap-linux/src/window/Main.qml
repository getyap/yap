import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import io.github.mohiwalla.yap

Kirigami.ApplicationWindow {
    id: root

    title: "Yap"
    width: Kirigami.Units.gridUnit * (onboarding ? 32 : 48)
    height: Kirigami.Units.gridUnit * (onboarding ? 32 : 34)
    minimumWidth: Kirigami.Units.gridUnit * 28
    minimumHeight: Kirigami.Units.gridUnit * 22

    property string currentTab: "history"
    readonly property bool onboarding: currentTab === "onboarding"

    readonly property bool backgroundWorkActive: models.busy || about.updateStatus === "installing"

    // Here rather than on their pages, so that a download or an update goes on while others show.
    readonly property Models models: Models {
        // The window was closed in the meantime, see `onClosing`.
        onBusyChanged: if (!root.backgroundWorkActive && !root.visible) Qt.quit()
    }
    readonly property About about: About {
        // The new version opens its own window once this one is gone.
        onUpdateStatusChanged: if (updateStatus === "restarting"
            || (!root.backgroundWorkActive && !root.visible)) Qt.quit()
    }

    readonly property var pages: ({
        history: "HistoryPage.qml",
        models: "ModelsPage.qml",
        settings: "SettingsPage.qml",
        about: "AboutPage.qml",
        onboarding: "OnboardingPage.qml"
    })

    function selectTab(tabName) {
        const name = (tabName || "").toLowerCase();
        currentTab = name in pages ? name : "history";
        for (const action of globalDrawer.actions) {
            action.checked = action.tab === currentTab;
        }
        pageStack.clear();
        pageStack.push(Qt.resolvedUrl(pages[currentTab]));
    }

    onOnboardingChanged: globalDrawer.drawerOpen = !onboarding && !globalDrawer.modal

    onClosing: close => {
        if (onboarding) {
            pageStack.currentItem.leave();
        }
        if (root.backgroundWorkActive) {
            close.accepted = false;
            root.hide();
        }
    }

    component PageAction: Kirigami.Action {
        required property string tab

        checkable: true
        checked: root.currentTab === tab
        QQC2.ActionGroup.group: pageActions
        onTriggered: if (root.currentTab !== tab) root.selectTab(tab)
    }

    QQC2.ActionGroup {
        id: pageActions
        exclusive: true
    }

    globalDrawer: Kirigami.GlobalDrawer {
        isMenu: false
        modal: !root.wideScreen
        handleVisible: modal && !root.onboarding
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

        actions: [
            PageAction {
                tab: "history"
                text: "History"
                icon.name: "view-history"
            },
            PageAction {
                tab: "models"
                text: "Models"
                icon.name: "audio-input-microphone-symbolic"
            },
            PageAction {
                tab: "settings"
                text: "Settings"
                icon.name: "configure"
            },
            PageAction {
                tab: "about"
                text: "About"
                icon.name: "help-about"
            }
        ]
    }

    Shortcut {
        sequences: [StandardKey.Close]
        onActivated: root.close()
    }

    pageStack.globalToolBar.style: onboarding
        ? Kirigami.ApplicationHeaderStyle.None
        : Kirigami.ApplicationHeaderStyle.ToolBar

    Component.onCompleted: {
        selectTab(typeof yapInitialTab !== "undefined" ? yapInitialTab : "history");
    }
}

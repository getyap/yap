import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import io.github.mohiwalla.yap

Kirigami.Page {
    id: page

    title: "About"
    padding: 0

    readonly property About about: applicationWindow().about
    readonly property bool hasUpdate: ["available", "installing", "failed"].includes(page.about.updateStatus)

    QQC2.ScrollView {
        id: scroll

        anchors.fill: parent
        implicitHeight: 0
        contentWidth: availableWidth
        contentHeight: centered.height

        // Fills the page, so that the content is centered until it needs to scroll.
        Item {
            id: centered

            width: scroll.availableWidth
            height: Math.max(content.implicitHeight + Kirigami.Units.gridUnit * 2, page.availableHeight)

            ColumnLayout {
                id: content

                anchors.centerIn: parent
                width: Math.min(parent.width - Kirigami.Units.gridUnit * 2, Kirigami.Units.gridUnit * 28)
                spacing: Kirigami.Units.largeSpacing

                Image {
                    Layout.alignment: Qt.AlignHCenter
                    source: "qrc:/yap/assets/icon.png"
                    width: 80
                    height: 80
                    sourceSize: Qt.size(160, 160)
                    fillMode: Image.PreserveAspectFit
                    smooth: true
                }

                ColumnLayout {
                    Layout.alignment: Qt.AlignHCenter
                    spacing: Kirigami.Units.smallSpacing

                    Kirigami.Heading {
                        Layout.alignment: Qt.AlignHCenter
                        level: 1
                        text: "Yap"
                        font.bold: true
                    }

                    QQC2.Label {
                        Layout.alignment: Qt.AlignHCenter
                        text: "Version " + page.about.version
                        color: Kirigami.Theme.disabledTextColor
                    }

                    QQC2.Label {
                        Layout.alignment: Qt.AlignHCenter
                        Layout.topMargin: Kirigami.Units.smallSpacing
                        text: "Lightweight native voice dictation for Linux."
                        horizontalAlignment: Text.AlignHCenter
                        wrapMode: Text.Wrap
                    }
                }

                // Update status / action area
                RowLayout {
                    Layout.alignment: Qt.AlignHCenter
                    Layout.topMargin: Kirigami.Units.smallSpacing
                    spacing: Kirigami.Units.smallSpacing

                    QQC2.Button {
                        visible: page.about.updateStatus === "idle" || page.about.updateStatus === "error"
                        text: "Check for Updates"
                        highlighted: true
                        icon.name: "update-none"
                        onClicked: page.about.checkForUpdates()
                    }

                    QQC2.BusyIndicator {
                        visible: page.about.updateStatus === "checking" || page.about.updateStatus === "installing"
                        running: visible
                        implicitWidth: Kirigami.Units.iconSizes.smallMedium
                        implicitHeight: Kirigami.Units.iconSizes.smallMedium
                    }

                    Kirigami.Icon {
                        visible: page.about.updateStatus === "up_to_date"
                        source: "checkmark"
                        color: Kirigami.Theme.positiveTextColor
                        implicitWidth: Kirigami.Units.iconSizes.small
                        implicitHeight: Kirigami.Units.iconSizes.small
                    }

                    QQC2.Label {
                        visible: ["checking", "up_to_date", "available", "installing"].includes(page.about.updateStatus)
                        text: page.about.updateMessage
                        color: page.about.updateStatus === "up_to_date"
                            ? Kirigami.Theme.positiveTextColor
                            : Kirigami.Theme.textColor
                    }

                    QQC2.ToolButton {
                        visible: page.about.updateStatus === "up_to_date"
                        icon.name: "view-refresh"
                        text: "Recheck for updates"
                        display: QQC2.AbstractButton.IconOnly
                        QQC2.ToolTip.text: text
                        QQC2.ToolTip.visible: hovered
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                        onClicked: page.about.checkForUpdates()
                    }

                    QQC2.Button {
                        visible: page.about.canInstall && ["available", "failed"].includes(page.about.updateStatus)
                        // Restarting would cancel a model download.
                        enabled: !applicationWindow().models.busy
                        highlighted: true
                        text: "Update to v" + page.about.latestVersion
                        icon.name: "download"
                        onClicked: page.about.installUpdate()
                    }

                    QQC2.Button {
                        visible: page.hasUpdate && !page.about.canInstall || page.about.updateStatus === "failed"
                        text: "Release Page"
                        icon.name: "internet-services"
                        onClicked: page.about.openUrl(page.about.releaseUrl)
                    }
                }

                QQC2.Label {
                    visible: page.about.updateStatus === "error" || page.about.updateStatus === "failed"
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    color: Kirigami.Theme.negativeTextColor
                    text: page.about.updateMessage
                }

                QQC2.Label {
                    visible: page.hasUpdate && !page.about.canInstall
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    color: Kirigami.Theme.disabledTextColor
                    text: page.about.installMode === "package"
                        ? "Installed via system package manager, which also updates Yap."
                        : "Yap can't get permission to update itself here. Run the install command from the release page."
                }

                // Secondary links row
                RowLayout {
                    Layout.alignment: Qt.AlignHCenter
                    Layout.topMargin: Kirigami.Units.smallSpacing
                    spacing: Kirigami.Units.smallSpacing

                    QQC2.Button {
                        text: "Website"
                        onClicked: page.about.openUrl("https://yap.mohiwalla.com")
                    }

                    QQC2.Button {
                        text: "GitHub"
                        onClicked: page.about.openUrl("https://github.com/getyap/yap")
                    }

                    QQC2.Button {
                        text: "Releases"
                        onClicked: page.about.openUrl("https://github.com/getyap/yap/releases")
                    }
                }

                QQC2.Label {
                    id: licenseLink
                    Layout.alignment: Qt.AlignHCenter
                    Layout.topMargin: Kirigami.Units.largeSpacing
                    text: "MIT License"
                    font.pointSize: Kirigami.Theme.smallFont.pointSize
                    font.underline: licenseMouse.containsMouse
                    color: licenseMouse.containsMouse ? Kirigami.Theme.textColor : Kirigami.Theme.disabledTextColor
                    opacity: licenseMouse.pressed ? 0.55 : 1.0

                    MouseArea {
                        id: licenseMouse
                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: page.about.openUrl("https://github.com/getyap/yap/blob/main/LICENSE")
                    }
                }
            }
        }
    }
}

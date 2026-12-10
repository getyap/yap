import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import io.github.mohiwalla.yap

Kirigami.Page {
    id: page

    title: "About"

    About {
        id: about
    }

    Timer {
        interval: 150
        running: about.updateStatus === "checking"
        repeat: true
        onTriggered: about.pollUpdate()
    }

    ColumnLayout {
        anchors.centerIn: parent
        width: Math.min(parent.width - Kirigami.Units.gridUnit * 4, Kirigami.Units.gridUnit * 28)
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
                text: "Version " + about.version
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
                visible: about.updateStatus === "idle" || about.updateStatus === "error"
                text: "Check for Updates"
                highlighted: true
                icon.name: "update-none"
                onClicked: about.checkForUpdates()
            }

            QQC2.BusyIndicator {
                visible: about.updateStatus === "checking"
                running: visible
                implicitWidth: Kirigami.Units.iconSizes.smallMedium
                implicitHeight: Kirigami.Units.iconSizes.smallMedium
            }

            Kirigami.Icon {
                visible: about.updateStatus === "up_to_date"
                source: "checkmark"
                color: Kirigami.Theme.positiveTextColor
                implicitWidth: Kirigami.Units.iconSizes.small
                implicitHeight: Kirigami.Units.iconSizes.small
            }

            QQC2.Label {
                visible: about.updateStatus === "checking"
                    || about.updateStatus === "up_to_date"
                    || about.updateStatus === "available"
                text: about.updateMessage
                color: about.updateStatus === "up_to_date"
                    ? Kirigami.Theme.positiveTextColor
                    : Kirigami.Theme.textColor
            }

            QQC2.ToolButton {
                visible: about.updateStatus === "up_to_date"
                icon.name: "view-refresh"
                text: "Recheck for updates"
                display: QQC2.AbstractButton.IconOnly
                QQC2.ToolTip.text: text
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                onClicked: about.checkForUpdates()
            }

            QQC2.Button {
                visible: about.updateStatus === "available"
                highlighted: true
                text: "Download v" + about.latestVersion
                icon.name: "download"
                onClicked: about.openUrl(about.releaseUrl)
            }
        }

        QQC2.Label {
            visible: about.updateStatus === "error"
            Layout.alignment: Qt.AlignHCenter
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            color: Kirigami.Theme.negativeTextColor
            text: about.updateMessage
        }

        // Secondary links row
        RowLayout {
            Layout.alignment: Qt.AlignHCenter
            Layout.topMargin: Kirigami.Units.smallSpacing
            spacing: Kirigami.Units.smallSpacing

            QQC2.Button {
                text: "Website"
                onClicked: about.openUrl("https://yap.mohiwalla.com")
            }

            QQC2.Button {
                text: "GitHub"
                onClicked: about.openUrl("https://github.com/getyap/yap")
            }

            QQC2.Button {
                text: "Releases"
                onClicked: about.openUrl("https://github.com/getyap/yap/releases")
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
                onClicked: about.openUrl("https://github.com/getyap/yap/blob/main/LICENSE")
            }
        }
    }
}

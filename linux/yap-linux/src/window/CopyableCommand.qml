import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// A command to run elsewhere, with a button that copies it.
RowLayout {
    id: root

    required property string command
    // Copies its argument to the clipboard and returns whether that worked.
    required property var copy

    property string status: ""

    spacing: Kirigami.Units.smallSpacing

    Timer {
        id: reset
        interval: 1500
        onTriggered: root.status = ""
    }

    QQC2.TextField {
        text: root.command
        readOnly: true
        font: Kirigami.Theme.fixedWidthFont
    }
    QQC2.ToolButton {
        icon.name: ({yes: "checkmark", failed: "dialog-error"})[root.status] ?? "edit-copy"
        text: ({yes: "Copied", failed: "Couldn't copy"})[root.status] ?? "Copy"
        display: QQC2.AbstractButton.IconOnly
        QQC2.ToolTip.text: text
        QQC2.ToolTip.visible: hovered
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        onClicked: {
            root.status = root.copy(root.command) ? "yes" : "failed";
            reset.restart();
        }
    }
}

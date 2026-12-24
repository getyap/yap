import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

RowLayout {
    id: badge

    required property bool ok
    required property string text

    spacing: Kirigami.Units.smallSpacing

    Kirigami.Icon {
        source: badge.ok ? "checkmark" : "dialog-warning"
        color: label.color
        isMask: badge.ok
        implicitWidth: Kirigami.Units.iconSizes.small
        implicitHeight: implicitWidth
    }
    QQC2.Label {
        id: label

        text: badge.text
        color: badge.ok ? Kirigami.Theme.positiveTextColor : Kirigami.Theme.neutralTextColor
    }
}

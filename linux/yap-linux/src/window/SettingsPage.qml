import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import io.github.mohiwalla.yap

Kirigami.ScrollablePage {
    id: page

    title: "Settings"

    Settings {
        id: settings
        onMicrophonesChanged: page.syncMics()
        onSelectedMicIdChanged: page.syncSelectedMic()
    }

    property var micList: []
    property bool syncingMics: false

    function syncMics() {
        syncingMics = true;
        try {
            micList = JSON.parse(settings.microphones || "[]");
            micCombo.model = micList.map(m => m.name);
            syncSelectedMic();
        } finally {
            syncingMics = false;
        }
    }

    function syncSelectedMic() {
        const target = settings.selectedMicId || "";
        let idx = 0;
        for (let i = 0; i < micList.length; i++) {
            if (micList[i].id === target) {
                idx = i;
                break;
            }
        }
        if (micCombo.currentIndex !== idx) {
            micCombo.currentIndex = idx;
        }
    }

    Component.onCompleted: {
        settings.load();
        syncMics();
    }

    // The action whose next shortcut is being pressed, or empty.
    property string capturing: ""
    property string shortcutProblem: ""

    function startCapture(action) {
        shortcutProblem = settings.pauseShortcuts(true);
        if (shortcutProblem === "") {
            capturing = action;
        }
    }

    function stopCapture() {
        if (capturing !== "") {
            capturing = "";
            settings.pauseShortcuts(false);
        }
    }

    function captureKey(event) {
        event.accepted = true;
        if (event.isAutoRepeat || [Qt.Key_Control, Qt.Key_Shift, Qt.Key_Alt, Qt.Key_AltGr, Qt.Key_Meta,
                Qt.Key_Super_L, Qt.Key_Super_R].includes(event.key)) {
            return;
        }
        if (event.key === Qt.Key_Escape && event.modifiers === Qt.NoModifier) {
            shortcutProblem = "";
            stopCapture();
            return;
        }
        shortcutProblem = settings.bindShortcut(capturing, event.key, event.modifiers);
        if (shortcutProblem === "") {
            stopCapture();
        } else {
            settings.pauseShortcuts(true);
            captureTimeout.restart();
        }
    }

    Component.onDestruction: stopCapture()

    // Yap takes its shortcuts back after 20 seconds.
    Timer {
        id: captureTimeout
        interval: 15000
        running: page.capturing !== ""
        onTriggered: page.stopCapture()
    }

    Connections {
        target: Qt.application

        function onStateChanged() {
            if (Qt.application.state === Qt.ApplicationActive) {
                // They may have changed in System Settings.
                settings.refreshShortcuts();
            } else {
                page.stopCapture();
            }
        }
    }

    component ShortcutRow: RowLayout {
        id: row

        required property string action
        required property string label
        readonly property bool capturing: page.capturing === action

        visible: settings.isKde
        spacing: Kirigami.Units.smallSpacing

        QQC2.Button {
            id: captureButton

            Layout.minimumWidth: Kirigami.Units.gridUnit * 11
            text: row.capturing ? "Press keys… (Esc to cancel)" : row.label || "None"
            icon.name: "configure-shortcuts"
            highlighted: row.capturing
            onClicked: {
                if (row.capturing) {
                    page.stopCapture();
                } else {
                    page.startCapture(row.action);
                    forceActiveFocus();
                }
            }
            onActiveFocusChanged: if (!activeFocus && row.capturing) page.stopCapture()
            Keys.enabled: row.capturing
            Keys.onShortcutOverride: event => event.accepted = true
            Keys.onPressed: event => page.captureKey(event)
            // Letting go of Space would click the button.
            Keys.onReleased: event => event.accepted = true
        }
        QQC2.ToolButton {
            icon.name: "edit-undo"
            text: "Reset to default"
            display: QQC2.AbstractButton.IconOnly
            QQC2.ToolTip.text: text
            QQC2.ToolTip.visible: hovered
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            onClicked: {
                page.stopCapture();
                page.shortcutProblem = settings.resetShortcut(row.action);
            }
        }
    }

    Kirigami.FormLayout {
        width: parent.width

        // -------------------------------------------------------------------
        // Shortcuts
        // -------------------------------------------------------------------
        Kirigami.Separator {
            Kirigami.FormData.isSection: true
            Kirigami.FormData.label: "Shortcuts"
        }

        QQC2.ComboBox {
            id: modeCombo
            Kirigami.FormData.label: "Primary shortcut mode:"
            model: ["Hold to Talk", "Press to Toggle"]
            currentIndex: settings.shortcutMode === "toggle" ? 1 : 0
            onActivated: index => {
                settings.saveShortcutMode(index === 1 ? "toggle" : "hold");
            }
        }

        ShortcutRow {
            Kirigami.FormData.label: "Push to Talk:"
            action: "push-to-talk"
            label: settings.pushToTalkLabel
        }

        ShortcutRow {
            Kirigami.FormData.label: "Hands-Free:"
            action: "hands-free"
            label: settings.handsFreeLabel
        }

        ShortcutRow {
            Kirigami.FormData.label: "Paste Last:"
            action: "paste-last"
            label: settings.pasteLastLabel
        }

        QQC2.Label {
            visible: page.shortcutProblem !== ""
            Layout.maximumWidth: Kirigami.Units.gridUnit * 22
            text: page.shortcutProblem
            color: Kirigami.Theme.negativeTextColor
            wrapMode: Text.Wrap
        }

        QQC2.Label {
            Kirigami.FormData.label: "Cancel or dismiss:"
            visible: settings.isKde
            text: "Esc (while HUD is showing)"
        }

        QQC2.Button {
            visible: settings.isKde
            text: "Open KDE Shortcuts…"
            icon.name: "configure"
            onClicked: {
                if (!settings.openSystemShortcuts()) {
                    applicationWindow().showPassiveNotification("Couldn't open System Settings → Shortcuts");
                }
            }
        }

        ColumnLayout {
            Kirigami.FormData.label: "Shortcut:"
            Kirigami.FormData.labelAlignment: Qt.AlignTop
            visible: !settings.isKde
            spacing: Kirigami.Units.smallSpacing

            CopyableCommand {
                command: "yap --toggle"
                copy: text => settings.copyText(text)
            }
            QQC2.Label {
                Layout.fillWidth: true
                Layout.maximumWidth: Kirigami.Units.gridUnit * 22
                wrapMode: Text.Wrap
                font: Kirigami.Theme.smallFont
                color: Kirigami.Theme.disabledTextColor
                text: "Bind this command to a key in your " + settings.desktopEnv
                    + " keyboard settings. It starts and stops dictation."
            }
        }

        // -------------------------------------------------------------------
        // Audio
        // -------------------------------------------------------------------
        Kirigami.Separator {
            Kirigami.FormData.isSection: true
            Kirigami.FormData.label: "Audio"
        }

        RowLayout {
            Kirigami.FormData.label: "Microphone:"
            spacing: Kirigami.Units.smallSpacing

            QQC2.ComboBox {
                id: micCombo
                Layout.fillWidth: true
                Layout.minimumWidth: Kirigami.Units.gridUnit * 14
                onActivated: index => {
                    if (!page.syncingMics && index >= 0 && index < page.micList.length) {
                        settings.saveSelectedMic(page.micList[index].id);
                    }
                }
            }

            QQC2.ToolButton {
                icon.name: "view-refresh"
                text: "Refresh"
                display: QQC2.AbstractButton.IconOnly
                QQC2.ToolTip.text: "Refresh microphones"
                QQC2.ToolTip.visible: hovered
                onClicked: settings.refreshMicrophones()
            }
        }

        QQC2.CheckBox {
            Kirigami.FormData.label: "Output audio:"
            text: "Mute media while dictating"
            checked: settings.muteMedia
            onToggled: settings.saveMuteMedia(checked)
        }

        QQC2.CheckBox {
            Kirigami.FormData.label: "Feedback:"
            text: "Play subtle start and stop chimes"
            checked: settings.soundEffects
            onToggled: settings.saveSoundEffects(checked)
        }

        // -------------------------------------------------------------------
        // Pasting
        // -------------------------------------------------------------------
        Kirigami.Separator {
            Kirigami.FormData.isSection: true
            Kirigami.FormData.label: "Pasting"
        }

        QQC2.CheckBox {
            Kirigami.FormData.label: "Formatting:"
            text: "Smart spacing & capitalization"
            checked: settings.smartContext
            onToggled: settings.saveSmartContext(checked)
        }

        QQC2.Label {
            Layout.maximumWidth: Kirigami.Units.gridUnit * 22
            wrapMode: Text.Wrap
            font: Kirigami.Theme.smallFont
            color: Kirigami.Theme.disabledTextColor
            text: settings.contextAvailable
                ? "Fits dictation to the text around the cursor."
                : "Fits dictation to the text around the cursor. Needs your desktop's accessibility service, which is off."
        }

        // -------------------------------------------------------------------
        // General
        // -------------------------------------------------------------------
        Kirigami.Separator {
            Kirigami.FormData.isSection: true
            Kirigami.FormData.label: "General"
        }

        QQC2.CheckBox {
            Kirigami.FormData.label: "History:"
            text: "Confirm before deleting transcriptions"
            checked: settings.confirmDelete
            onToggled: settings.saveConfirmDelete(checked)
        }

        QQC2.CheckBox {
            Kirigami.FormData.label: "Startup:"
            text: "Launch Yap at login"
            checked: settings.launchAtLogin
            onToggled: settings.saveLaunchAtLogin(checked)
        }
    }
}

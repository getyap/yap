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

        QQC2.Label {
            Kirigami.FormData.label: "Push to Talk:"
            text: settings.pushToTalkLabel || "Ctrl+Space"
            font.bold: true
            visible: settings.isKde
        }

        QQC2.Label {
            Kirigami.FormData.label: "Hands-Free:"
            text: settings.handsFreeLabel || "Ctrl+Shift+Space"
            font.bold: true
            visible: settings.isKde
        }

        QQC2.Label {
            Kirigami.FormData.label: "Paste Last:"
            text: settings.pasteLastLabel || "Ctrl+Alt+V"
            font.bold: true
            visible: settings.isKde
        }

        QQC2.Button {
            visible: settings.isKde
            text: "Configure Shortcuts in System Settings…"
            icon.name: "configure-shortcuts"
            onClicked: {
                if (!settings.openSystemShortcuts()) {
                    applicationWindow().showPassiveNotification("Couldn't open System Settings → Shortcuts");
                }
            }
        }

        QQC2.Label {
            visible: !settings.isKde
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            color: Kirigami.Theme.disabledTextColor
            text: "Detected desktop: " + settings.desktopEnv
                + ". Bind the command \"yap --toggle\" to a shortcut in your desktop's keyboard settings."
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
        // Local cleanup runs after cloud speech recognition.
        ColumnLayout {
            Kirigami.FormData.label: "Transcript:"
            QQC2.CheckBox {
                id: cleanup
                text: "Clean up dictation"
                enabled: settings.cleanupStatus !== "downloading"
                checked: settings.cleanupEnabled
                onToggled: {
                    settings.saveCleanup(checked)
                    checked = Qt.binding(() => settings.cleanupEnabled)
                }
            }
            QQC2.Label {
                text: settings.cleanupStatus === "downloading" ? "Downloading cleanup model…"
                    : settings.cleanupStatus || "Removes English fillers and keeps spoken corrections.\nRuns locally after transcription. One-time 27 MB download."
                font: Kirigami.Theme.smallFont
                opacity: 0.8
            }
            Timer {
                running: settings.cleanupStatus === "downloading"
                repeat: true
                interval: 250
                onTriggered: settings.pollCleanup()
            }
        }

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

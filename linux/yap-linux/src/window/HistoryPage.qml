import QtCore
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import io.github.mohiwalla.yap

Kirigami.ScrollablePage {
    id: page

    title: "History"

    header: QQC2.ToolBar {
        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            Kirigami.SearchField {
                id: searchField
                Layout.fillWidth: true
                placeholderText: "Search transcriptions…"
                onTextChanged: page.applyFilter()
            }
        }
    }

    History {
        id: history
        onEntriesChanged: page.reloadParsed()
    }

    property var parsedEntries: []
    property string copiedEntryId: ""
    property string copiedStatus: ""

    Timer {
        id: copiedTimer
        interval: 1500
        onTriggered: {
            page.copiedEntryId = "";
            page.copiedStatus = "";
        }
    }

    function copyEntry(entryId) {
        copiedEntryId = entryId;
        copiedStatus = history.copy(entryId) ? "yes" : "failed";
        copiedTimer.restart();
    }

    // Refreshes at once whenever it starts again. It also runs in the background while a
    // recording plays, to notice when playback ends.
    Timer {
        interval: 1000
        running: page.visible
            && (Qt.application.state === Qt.ApplicationActive || history.playing !== "")
        repeat: true
        triggeredOnStart: true
        onTriggered: history.refresh()
    }

    // The window can open or be uncovered without getting focus.
    onVisibleChanged: if (visible) history.refresh()
    Component.onCompleted: history.refresh()

    ListModel {
        id: entries
    }

    function remove(entryId) {
        if (history.confirmDelete) {
            deleteDialog.entryId = entryId;
            dontAsk.checked = false;
            deleteDialog.open();
        } else {
            history.remove(entryId);
        }
    }

    Kirigami.Dialog {
        id: deleteDialog

        property string entryId

        function confirm() {
            if (dontAsk.checked) {
                history.setConfirmDeletePref(false);
            }
            history.remove(entryId);
            close();
        }

        title: "Delete transcription?"
        padding: Kirigami.Units.largeSpacing
        preferredWidth: Kirigami.Units.gridUnit * 22
        onOpened: deleteButton.forceActiveFocus()
        onClosed: list.forceActiveFocus()

        footer: QQC2.DialogButtonBox {
            QQC2.Button {
                id: deleteButton

                text: "Delete"
                icon.name: "edit-delete"
                QQC2.DialogButtonBox.buttonRole: QQC2.DialogButtonBox.DestructiveRole
                onClicked: deleteDialog.confirm()
            }
            QQC2.Button {
                text: "Cancel"
                icon.name: "dialog-cancel"
                QQC2.DialogButtonBox.buttonRole: QQC2.DialogButtonBox.RejectRole
                onClicked: deleteDialog.close()
            }
        }

        Shortcut {
            sequences: ["Return", "Enter"]
            enabled: deleteDialog.opened
            onActivated: deleteDialog.confirm()
        }

        ColumnLayout {
            spacing: Kirigami.Units.largeSpacing

            QQC2.Label {
                Layout.fillWidth: true
                text: "This permanently removes the saved transcript and audio clip."
                wrapMode: Text.Wrap
            }
            QQC2.CheckBox {
                id: dontAsk
                text: "Don't ask again"
            }
        }
    }

    function reloadParsed() {
        const raw = JSON.parse(history.entries || "[]");
        parsedEntries = raw.map(e => {
            const day = e.day || e.date || "";
            const time = e.time || "";
            const text = e.text || "";
            return {
                entryId: e.id,
                day: day,
                time: time,
                words: text,
                haystack: (text + "\n" + day + "\n" + time).toLowerCase()
            };
        });
        applyFilter();
    }

    function applyFilter() {
        const q = (searchField.text || "").trim().toLowerCase();
        const fresh = q.length === 0
            ? parsedEntries
            : parsedEntries.filter(e => e.haystack.includes(q));

        const atTop = list.atYBeginning;

        // Fast path 1: 1 new entry prepended at top (common case after dictating).
        if (fresh.length === entries.count + 1
                && (entries.count === 0 || fresh[1].entryId === entries.get(0).entryId)) {
            const e = fresh[0];
            entries.insert(0, { entryId: e.entryId, day: e.day, time: e.time, words: e.words });
        } else if (fresh.length + 1 === entries.count) {
            // Fast path 2: 1 entry deleted — remove in-place to preserve scroll position.
            let diff = -1;
            for (let i = 0; i < fresh.length; i++) {
                if (entries.get(i).entryId !== fresh[i].entryId) {
                    diff = i;
                    break;
                }
            }
            if (diff === -1) diff = entries.count - 1;
            let restMatch = true;
            for (let i = diff; i < fresh.length; i++) {
                if (entries.get(i + 1).entryId !== fresh[i].entryId) {
                    restMatch = false;
                    break;
                }
            }
            if (restMatch) {
                entries.remove(diff);
            } else {
                entries.clear();
                const batch = fresh.map(e => ({ entryId: e.entryId, day: e.day, time: e.time, words: e.words }));
                if (batch.length > 0) entries.append(batch);
            }
        } else {
            // Single batch replace avoids O(N) per-item model signals on load or search.
            entries.clear();
            const batch = fresh.map(e => ({ entryId: e.entryId, day: e.day, time: e.time, words: e.words }));
            if (batch.length > 0) {
                entries.append(batch);
            }
        }

        if (atTop) {
            list.positionViewAtBeginning();
        }
    }

    readonly property string current: list.currentIndex >= 0 && list.currentIndex < entries.count
        ? entries.get(list.currentIndex).entryId
        : ""
    readonly property bool canAct: current !== "" && !deleteDialog.opened

    QQC2.Action {
        id: copyAction

        text: "Copy Text"
        icon.name: "edit-copy"
        enabled: page.canAct
        onTriggered: history.copy(page.current)
    }

    QQC2.Action {
        id: saveAction

        text: "Save Recording As…"
        icon.name: "document-save-as"
        shortcut: "Ctrl+S"
        enabled: page.canAct
        onTriggered: {
            const folder = StandardPaths.writableLocation(StandardPaths.DocumentsLocation);
            saveDialog.entryId = page.current;
            saveDialog.currentFolder = folder;
            saveDialog.selectedFile = folder + "/yap-" + page.current + ".wav";
            saveDialog.open();
        }
    }

    QQC2.Action {
        id: showAction

        text: "Show in Folder"
        icon.name: "document-open-folder"
        shortcut: "Return"
        enabled: page.canAct
        onTriggered: history.showInFolder(page.current)
    }

    QQC2.Action {
        id: deleteAction

        text: "Delete"
        icon.name: "edit-delete"
        shortcut: "Delete"
        enabled: page.canAct
        onTriggered: page.remove(page.current)
    }

    QQC2.Menu {
        id: menu

        QQC2.MenuItem {
            action: copyAction
        }
        QQC2.MenuItem {
            action: saveAction
        }
        QQC2.MenuItem {
            action: showAction
        }
        QQC2.MenuSeparator {}
        QQC2.MenuItem {
            action: deleteAction
        }
    }

    FileDialog {
        id: saveDialog

        property string entryId

        title: "Save Recording"
        fileMode: FileDialog.SaveFile
        nameFilters: ["WAV audio (*.wav)"]
        defaultSuffix: "wav"
        onAccepted: {
            if (!history.saveAudio(entryId, selectedFile)) {
                applicationWindow().showPassiveNotification("Couldn't save the recording");
            }
        }
    }

    ListView {
        id: list

        model: entries
        currentIndex: -1
        reuseItems: true
        cacheBuffer: 400

        Keys.onPressed: event => {
            if (currentIndex < 0) {
                return;
            }
            if (event.key === Qt.Key_Space) {
                history.play(page.current);
            } else if (event.matches(StandardKey.Copy)) {
                page.copyEntry(page.current);
            } else if (event.key === Qt.Key_S && event.modifiers === Qt.ControlModifier) {
                saveAction.trigger();
            } else if (event.key === Qt.Key_Delete) {
                deleteAction.trigger();
            } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                showAction.trigger();
            } else {
                return;
            }
            event.accepted = true;
        }

        section.property: "day"
        section.delegate: Kirigami.ListSectionHeader {
            required property string section

            width: ListView.view.width
            text: section
        }

        delegate: QQC2.ItemDelegate {
            id: entry

            required property string entryId
            required property string time
            required property string words
            required property int index

            readonly property string copied: page.copiedEntryId === entry.entryId ? page.copiedStatus : ""

            width: ListView.view.width
            hoverEnabled: true
            Keys.onSpacePressed: history.play(entryId)
            highlighted: false
            down: false

            contentItem: RowLayout {
                spacing: Kirigami.Units.largeSpacing

                QQC2.Label {
                    Layout.alignment: Qt.AlignTop
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 3
                    text: entry.time
                    color: Kirigami.Theme.disabledTextColor
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    Layout.alignment: Qt.AlignTop
                    text: entry.words
                    wrapMode: Text.Wrap
                    maximumLineCount: 4
                    elide: Text.ElideRight
                    textFormat: Text.PlainText
                }

                RowLayout {
                    Layout.alignment: Qt.AlignTop
                    spacing: 0

                    QQC2.ToolButton {
                        id: copyButton

                        icon.name: ({yes: "checkmark", failed: "dialog-error"})[entry.copied] ?? "edit-copy"
                        text: ({yes: "Copied", failed: "Couldn't copy"})[entry.copied] ?? "Copy"
                        display: QQC2.AbstractButton.IconOnly
                        focusPolicy: Qt.TabFocus
                        QQC2.ToolTip.text: entry.copied ? text : text + " (Ctrl+C)"
                        QQC2.ToolTip.visible: hovered
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                        onClicked: page.copyEntry(entry.entryId)
                    }

                    QQC2.ToolButton {
                        readonly property bool playing: history.playing === entry.entryId

                        icon.name: playing ? "media-playback-stop" : "media-playback-start"
                        text: playing ? "Stop" : "Play Recording"
                        display: QQC2.AbstractButton.IconOnly
                        focusPolicy: Qt.TabFocus
                        QQC2.ToolTip.text: text + " (Space)"
                        QQC2.ToolTip.visible: hovered
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                        onClicked: history.play(entry.entryId)
                    }

                    QQC2.ToolButton {
                        id: more

                        icon.name: "overflow-menu"
                        text: "More"
                        display: QQC2.AbstractButton.IconOnly
                        focusPolicy: Qt.TabFocus
                        down: menu.visible && page.current === entry.entryId
                        QQC2.ToolTip.text: text
                        QQC2.ToolTip.visible: hovered && !menu.visible
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                        onClicked: {
                            list.currentIndex = entry.index;
                            menu.popup(more, 0, more.height);
                        }
                    }
                }
            }
        }

        Kirigami.PlaceholderMessage {
            anchors.centerIn: parent
            width: parent.width - Kirigami.Units.gridUnit * 4
            visible: list.count === 0
            icon.name: searchField.text.trim().length > 0 ? "search" : "view-history"
            text: searchField.text.trim().length > 0 ? "No matching transcriptions" : "No transcriptions yet"
            explanation: searchField.text.trim().length > 0
                ? "Try a different search query."
                : "Hold Ctrl+Space or press Ctrl+Shift+Space to dictate. Your transcripts and recordings will appear here."
        }
    }
}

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
                onTextChanged: history.search(text)
                Keys.onDownPressed: {
                    list.currentIndex = Math.max(list.currentIndex, 0);
                    list.forceActiveFocus();
                }
            }
        }
    }

    History {
        id: history
        highlightColor: Kirigami.Theme.linkColor.toString()
        onEntriesChanged: page.showEntries(JSON.parse(history.entries))
    }

    // What `entries` holds, as reading a ListModel is slow.
    property var shown: []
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

    // Changes only the rows that differ, which keeps the scroll position and the selection.
    function showEntries(fresh) {
        const old = shown;
        const same = (a, b) => a.id === b.id && a.day === b.day;
        const most = Math.min(old.length, fresh.length);
        let head = 0;
        while (head < most && same(old[head], fresh[head])) {
            head++;
        }
        let tail = 0;
        while (tail < most - head && same(old[old.length - 1 - tail], fresh[fresh.length - 1 - tail])) {
            tail++;
        }
        const removed = old.length - head - tail;
        const added = fresh.length - head - tail;

        const selected = current;
        const atTop = list.atYBeginning;
        if (removed > 0) {
            entries.remove(head, removed);
        }
        if (added > 0) {
            const rows = fresh.slice(head, head + added).map(e => ({
                entryId: e.id,
                day: e.day,
                time: e.time,
                words: e.text,
                markup: e.html ?? ""
            }));
            if (head === entries.count) {
                entries.append(rows);
            } else {
                entries.insert(head, rows);
            }
        }
        for (let i = 0; i < head + tail; i++) {
            const to = i < head ? i : i + added;
            const from = i < head ? i : i + removed;
            if (old[from].html !== fresh[to].html) {
                entries.setProperty(to, "markup", fresh[to].html ?? "");
            }
        }
        shown = fresh;

        if (selected !== "") {
            const index = fresh.findIndex(e => e.id === selected);
            // After deleting an entry, select the one that takes its place.
            const next = removed === 1 && added === 0 ? Math.min(head, fresh.length - 1) : -1;
            list.currentIndex = index >= 0 ? index : next;
        } else {
            list.currentIndex = -1;
        }
        if (atTop) {
            list.positionViewAtBeginning();
        }
    }

    readonly property string current: shown[list.currentIndex]?.id ?? ""
    readonly property bool canAct: current !== "" && !deleteDialog.opened
    // Keys belong to the search field while typing there.
    readonly property bool hasKeys: list.activeFocus || menu.visible

    QQC2.Action {
        id: copyAction

        text: "Copy"
        icon.name: "edit-copy"
        shortcut: page.hasKeys ? "Ctrl+C" : ""
        enabled: page.canAct
        onTriggered: page.copyEntry(page.current)
    }

    QQC2.Action {
        id: playAction

        readonly property bool playing: page.current !== "" && history.playing === page.current

        text: playing ? "Stop" : "Play"
        icon.name: playing ? "media-playback-stop" : "media-playback-start"
        enabled: page.canAct
        onTriggered: history.play(page.current)
    }

    QQC2.Action {
        id: saveAction

        text: "Save Recording As…"
        icon.name: "document-save-as"
        shortcut: page.hasKeys ? "Ctrl+S" : ""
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
        shortcut: page.hasKeys ? "Return" : ""
        enabled: page.canAct
        onTriggered: history.showInFolder(page.current)
    }

    QQC2.Action {
        id: deleteAction

        text: "Delete"
        icon.name: "edit-delete"
        shortcut: page.hasKeys ? "Delete" : ""
        enabled: page.canAct
        onTriggered: page.remove(page.current)
    }

    QQC2.Menu {
        id: menu

        onClosed: list.forceActiveFocus()

        QQC2.MenuItem {
            action: copyAction
        }
        QQC2.MenuItem {
            action: playAction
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

        // The actions above handle the other keys.
        Keys.onSpacePressed: playAction.trigger()
        Keys.onEnterPressed: showAction.trigger()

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
            required property string markup
            required property int index

            function select() {
                list.currentIndex = index;
                list.forceActiveFocus();
            }

            readonly property string copied: page.copiedEntryId === entry.entryId ? page.copiedStatus : ""

            width: ListView.view.width
            hoverEnabled: true
            highlighted: false
            down: false
            // Buttons take Space for themselves otherwise.
            Keys.onSpacePressed: playAction.trigger()

            onClicked: select()
            onDoubleClicked: page.copyEntry(entryId)

            background: Rectangle {
                readonly property real strength: entry.ListView.isCurrentItem ? 0.22 : entry.hovered ? 0.08 : 0

                color: Qt.alpha(Kirigami.Theme.highlightColor, strength)
            }

            TapHandler {
                acceptedButtons: Qt.RightButton
                gesturePolicy: TapHandler.WithinBounds
                onTapped: {
                    entry.select();
                    menu.popup();
                }
            }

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
                    text: entry.markup || entry.words
                    wrapMode: Text.Wrap
                    maximumLineCount: 4
                    elide: Text.ElideRight
                    textFormat: entry.markup ? Text.StyledText : Text.PlainText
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
                            entry.select();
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

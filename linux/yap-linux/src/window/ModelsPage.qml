import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import io.github.mohiwalla.yap

Kirigami.ScrollablePage {
    id: page

    title: "Models"

    readonly property Models models: applicationWindow().models
    readonly property var catalog: JSON.parse(models.catalog)
    readonly property var states: JSON.parse(models.state)
    // What the offline fallback can use: "Nothing", then every downloaded model.
    readonly property var fallbacks: [{ id: "", name: "Nothing (show an error)" }]
        .concat(catalog.filter(model => states[model.id].downloaded))

    // Lines text up with the labels of radio buttons.
    readonly property real indent: Kirigami.Units.iconSizes.small + Kirigami.Units.largeSpacing

    Component.onCompleted: models.refresh()

    Kirigami.Dialog {
        id: deleteDialog

        property string modelId
        property string modelName

        function ask(id, name) {
            modelId = id;
            modelName = name;
            open();
        }

        function confirm() {
            page.models.remove(modelId);
            close();
        }

        title: "Delete " + modelName + "?"
        padding: Kirigami.Units.largeSpacing
        preferredWidth: Kirigami.Units.gridUnit * 22
        onOpened: deleteButton.forceActiveFocus()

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

        QQC2.Label {
            text: "You can download it again anytime."
            wrapMode: Text.Wrap
        }
    }

    component Section: Kirigami.Heading {
        Layout.fillWidth: true
        Layout.topMargin: Kirigami.Units.largeSpacing
        level: 3
    }

    component Card: QQC2.Frame {
        Layout.fillWidth: true
        padding: Kirigami.Units.largeSpacing
    }

    component Caption: QQC2.Label {
        Layout.fillWidth: true
        font: Kirigami.Theme.smallFont
        color: Kirigami.Theme.disabledTextColor
        linkColor: Kirigami.Theme.linkColor
        wrapMode: Text.Wrap
        onLinkActivated: link => page.models.openUrl(link)

        HoverHandler {
            enabled: parent.hoveredLink !== ""
            cursorShape: Qt.PointingHandCursor
        }
    }

    // Progress, then the button that starts, stops or manages a download.
    component DownloadControls: RowLayout {
        id: controls

        required property string modelId
        required property string modelName
        property string downloadText: "Download"
        readonly property var state: page.states[modelId]

        spacing: Kirigami.Units.smallSpacing

        QQC2.Label {
            visible: controls.state.downloading
            text: controls.state.status === "Downloading"
                ? "Downloading… " + Math.floor(controls.state.progress * 100) + "%"
                : controls.state.status + "…"
            font: Kirigami.Theme.smallFont
            color: Kirigami.Theme.disabledTextColor
        }

        QQC2.Button {
            visible: controls.state.downloading
            text: "Cancel"
            icon.name: "dialog-cancel"
            onClicked: page.models.cancel(controls.modelId)
        }

        QQC2.Button {
            visible: !controls.state.downloading && !controls.state.downloaded
            text: controls.state.error ? "Retry" : controls.downloadText
            icon.name: controls.state.error ? "view-refresh" : "download"
            onClicked: page.models.download(controls.modelId)
        }

        QQC2.ToolButton {
            id: more

            visible: controls.state.downloaded
            icon.name: "overflow-menu"
            text: "Manage " + controls.modelName
            display: QQC2.AbstractButton.IconOnly
            down: menu.visible
            QQC2.ToolTip.text: text
            QQC2.ToolTip.visible: hovered && !menu.visible
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            onClicked: menu.popup(more, 0, more.height)

            QQC2.Menu {
                id: menu

                QQC2.MenuItem {
                    visible: controls.modelId !== "cleanup"
                    height: visible ? implicitHeight : 0
                    text: "Open Folder"
                    icon.name: "document-open-folder"
                    onTriggered: page.models.openFolder(controls.modelId)
                }
                QQC2.MenuItem {
                    text: "Delete…"
                    icon.name: "edit-delete"
                    onTriggered: deleteDialog.ask(controls.modelId, controls.modelName)
                }
            }
        }
    }

    component Problem: Caption {
        required property string modelId

        visible: text !== ""
        text: page.states[modelId].error
        color: Kirigami.Theme.negativeTextColor
    }

    component Progress: QQC2.ProgressBar {
        required property string modelId

        Layout.fillWidth: true
        visible: page.states[modelId].downloading
        value: page.states[modelId].progress
        indeterminate: visible && page.states[modelId].status !== "Downloading"
    }

    component ModelChoice: QQC2.RadioButton {
        required property string modelId

        autoExclusive: false
        checked: page.models.selected === modelId
        // Clicking unchecks or checks it by itself, but the model may still need a download.
        onClicked: {
            page.models.select(modelId);
            checked = Qt.binding(() => page.models.selected === modelId);
        }
    }

    ColumnLayout {
        spacing: Kirigami.Units.smallSpacing

        Section {
            Layout.topMargin: 0
            text: "Cloud"
        }

        Card {

            contentItem: ColumnLayout {
                spacing: 0

                ModelChoice {
                    modelId: "cloud"
                    text: "Yap Cloud"
                }
                Caption {
                    Layout.leftMargin: page.indent
                    text: "Free · Accurate · Nothing to download"
                }
            }
        }

        Section {
            text: "On This Computer"
        }

        Card {

            contentItem: ColumnLayout {
                spacing: Kirigami.Units.largeSpacing

                Repeater {
                    model: page.catalog

                    delegate: ColumnLayout {
                        id: row

                        required property var modelData
                        required property int index

                        Layout.fillWidth: true
                        spacing: Kirigami.Units.largeSpacing

                        Kirigami.Separator {
                            Layout.fillWidth: true
                            visible: row.index > 0
                        }

                        RowLayout {
                            spacing: Kirigami.Units.largeSpacing

                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 0

                                RowLayout {
                                    spacing: Kirigami.Units.smallSpacing

                                    ModelChoice {
                                        modelId: row.modelData.id
                                        text: row.modelData.name
                                    }
                                    QQC2.Label {
                                        visible: row.modelData.recommended
                                        text: "Recommended"
                                        font: Kirigami.Theme.smallFont
                                        color: Kirigami.Theme.linkColor
                                        leftPadding: Kirigami.Units.smallSpacing
                                        rightPadding: leftPadding
                                        background: Rectangle {
                                            radius: height / 2
                                            color: Qt.alpha(Kirigami.Theme.linkColor, 0.12)
                                        }
                                    }
                                }
                                Caption {
                                    Layout.leftMargin: page.indent
                                    textFormat: Text.StyledText
                                    text: row.modelData.description + "<br>" + row.modelData.tagline
                                        + " · " + row.modelData.size + " · <a href=\"" + row.modelData.repo
                                        + "\">" + row.modelData.license + "</a>"
                                }
                                Progress {
                                    Layout.leftMargin: page.indent
                                    Layout.topMargin: Kirigami.Units.smallSpacing
                                    modelId: row.modelData.id
                                }
                                Problem {
                                    Layout.leftMargin: page.indent
                                    modelId: row.modelData.id
                                }
                            }

                            DownloadControls {
                                modelId: row.modelData.id
                                modelName: row.modelData.name
                            }
                        }
                    }
                }
            }
        }

        Caption {
            text: "Audio never leaves this computer. Models download once from Hugging Face."
        }

        Section {
            text: "Offline"
        }

        Card {

            contentItem: RowLayout {
                spacing: Kirigami.Units.largeSpacing

                QQC2.Label {
                    Layout.fillWidth: true
                    text: "When offline, use"
                    enabled: fallback.enabled
                }
                QQC2.ComboBox {
                    id: fallback

                    enabled: page.models.selected === "cloud"
                    model: page.fallbacks
                    textRole: "name"
                    valueRole: "id"
                    currentIndex: page.fallbacks.findIndex(model => model.id === page.models.fallback)
                    onActivated: {
                        page.models.saveFallback(currentValue);
                        currentIndex = Qt.binding(() =>
                            page.fallbacks.findIndex(model => model.id === page.models.fallback));
                    }
                }
            }
        }

        Caption {
            text: page.models.selected !== "cloud"
                ? "Only applies to Yap Cloud. On-device models already work offline."
                : page.fallbacks.length === 1
                    ? "Download a model to keep dictating when Yap Cloud can't be reached."
                    : "Used when Yap Cloud can't be reached."
        }

        Section {
            text: "Transcript Cleanup"
        }

        Card {

            contentItem: ColumnLayout {
                spacing: 0

                RowLayout {
                    spacing: Kirigami.Units.largeSpacing

                    QQC2.CheckBox {
                        Layout.fillWidth: true
                        text: "Clean up dictation"
                        enabled: page.states.cleanup.downloaded
                        checked: page.models.cleanupEnabled
                        onToggled: {
                            page.models.saveCleanup(checked);
                            checked = Qt.binding(() => page.models.cleanupEnabled);
                        }
                    }
                    DownloadControls {
                        modelId: "cleanup"
                        modelName: "the cleanup model"
                        downloadText: "Download and Turn On"
                    }
                }
                Progress {
                    modelId: "cleanup"
                }
                Problem {
                    modelId: "cleanup"
                }
            }
        }

        Caption {
            textFormat: Text.StyledText
            text: "Removes English fillers and keeps spoken corrections. Runs on this computer with any model. "
                + (page.states.cleanup.downloaded ? "" : "27 MB download. ")
                + "Uses <a href=\"https://github.com/anomalyco/hex/releases/tag/model-cleanup-tagger-3\">Hex CleanupTagger</a>."
        }
    }
}

import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import io.github.mohiwalla.yap

Kirigami.ScrollablePage {
    id: page

    title: "Welcome to Yap"

    Onboarding {
        id: setup

        // Focus the test box once dictation can work.
        onReadyChanged: if (ready) testBox.forceActiveFocus()
    }

    readonly property var checks: JSON.parse(setup.checks)
    property bool dictated: false

    // Called when the window closes. Shows up again next time unless everything already works.
    function leave() {
        if (setup.ready) {
            setup.finish(true);
        }
    }

    Component.onCompleted: setup.refresh()

    // Looks again only while something is missing and the user could be fixing it.
    Timer {
        interval: 2000
        running: !setup.ready && page.visible && Qt.application.state === Qt.ApplicationActive
        repeat: true
        onTriggered: setup.refresh()
    }

    footer: QQC2.ToolBar {
        contentItem: RowLayout {
            QQC2.Button {
                text: "Settings…"
                flat: true
                onClicked: {
                    if (setup.ready) {
                        setup.finish(false);
                    }
                    applicationWindow().selectTab("settings");
                }
            }
            Item {
                Layout.fillWidth: true
            }
            QQC2.Button {
                text: setup.ready ? "Start Using Yap" : "Skip for Now"
                highlighted: setup.ready
                onClicked: {
                    setup.finish(setup.ready);
                    // Not `close()`, which would call `leave()` as well.
                    applicationWindow().currentTab = "";
                    applicationWindow().close();
                }
            }
        }
    }

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing

        Image {
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: Kirigami.Units.iconSizes.huge
            Layout.preferredHeight: Kirigami.Units.iconSizes.huge
            source: "qrc:/yap/assets/icon.png"
            sourceSize: Qt.size(Kirigami.Units.iconSizes.huge * 2, Kirigami.Units.iconSizes.huge * 2)
            fillMode: Image.PreserveAspectFit
            smooth: true
        }
        Kirigami.Heading {
            Layout.alignment: Qt.AlignHCenter
            text: "Welcome to Yap"
        }
        QQC2.Label {
            Layout.alignment: Qt.AlignHCenter
            Layout.bottomMargin: Kirigami.Units.largeSpacing
            text: "Dictate anywhere on your computer."
            color: Kirigami.Theme.disabledTextColor
        }

        QQC2.Frame {
            Layout.fillWidth: true
            padding: Kirigami.Units.largeSpacing

            contentItem: ColumnLayout {
                spacing: Kirigami.Units.largeSpacing

                Repeater {
                    model: page.checks

                    delegate: ColumnLayout {
                        id: check

                        required property var modelData
                        required property int index

                        Layout.fillWidth: true
                        spacing: Kirigami.Units.largeSpacing

                        Kirigami.Separator {
                            Layout.fillWidth: true
                            visible: check.index > 0
                        }
                        RowLayout {
                            spacing: Kirigami.Units.largeSpacing

                            Kirigami.Icon {
                                source: check.modelData.icon
                                isMask: true
                                color: Kirigami.Theme.textColor
                                implicitWidth: Kirigami.Units.iconSizes.smallMedium
                                implicitHeight: implicitWidth
                            }
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 0

                                QQC2.Label {
                                    text: check.modelData.title
                                }
                                QQC2.Label {
                                    Layout.fillWidth: true
                                    text: check.modelData.detail
                                    textFormat: Text.PlainText
                                    font: Kirigami.Theme.smallFont
                                    color: Kirigami.Theme.disabledTextColor
                                    wrapMode: Text.Wrap
                                }
                                CopyableCommand {
                                    Layout.topMargin: Kirigami.Units.smallSpacing
                                    visible: command !== ""
                                    command: check.modelData.command
                                    copy: text => setup.copyText(text)
                                }
                            }
                            StatusBadge {
                                // Yap can't tell whether the command is bound.
                                ok: check.modelData.ok && check.modelData.command === ""
                                text: ok ? "Ready" : check.modelData.ok ? "Set this up" : "Needs attention"
                            }
                        }
                    }
                }
            }
        }

        QQC2.Frame {
            Layout.fillWidth: true
            padding: Kirigami.Units.largeSpacing

            contentItem: ColumnLayout {
                spacing: Kirigami.Units.smallSpacing

                RowLayout {
                    QQC2.Label {
                        Layout.fillWidth: true
                        text: setup.keys !== ""
                            ? setup.verb + " " + setup.keys + " and say something"
                            : "Try it now"
                    }
                    StatusBadge {
                        visible: page.dictated
                        ok: true
                        text: "Works"
                    }
                }
                QQC2.TextArea {
                    id: testBox

                    property int previousLength: 0

                    Layout.fillWidth: true
                    Layout.preferredHeight: Kirigami.Units.gridUnit * 5
                    wrapMode: TextEdit.Wrap
                    textFormat: TextEdit.PlainText
                    placeholderText: "Your words will appear here…"
                    onTextChanged: {
                        // Dictation arrives all at once, unlike typing.
                        if (length > previousLength + 1) {
                            page.dictated = true;
                        }
                        previousLength = length;
                    }
                }
            }
        }
    }
}

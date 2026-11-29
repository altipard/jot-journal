import QtQuick
import QtQuick.Controls
import QtQuick.Controls.Material
import QtQuick.Layouts

ApplicationWindow {
    id: win
    width: 1000
    height: 680
    minimumWidth: 640
    minimumHeight: 420
    visible: true
    title: backend.currentTitle ? qsTr("%1 — Jot").arg(backend.currentTitle) : "Jot"
    color: "#0e0e10"

    Material.theme: Material.Dark
    Material.accent: theme.accent
    Material.roundedScale: theme.radius

    property bool helpVisible: false
    // Single-key shortcuts only apply while the user isn't typing.
    readonly property bool typing: editor.activeFocus || search.activeFocus
    readonly property bool browsing: !typing && !deleteDialog.visible
    property bool loading: false
    property string loadedId: ""

    function edit() { editor.forceActiveFocus() }
    function browse() { browser.forceActiveFocus() }
    function find() { search.forceActiveFocus(); search.selectAll() }
    function quit() { backend.close(); Qt.quit() }

    function formatDate(date) {
        translator.language // re-render when the language changes
        const now = new Date()
        if (date.toDateString() === now.toDateString())
            return date.toLocaleTimeString(Qt.locale(), Locale.ShortFormat)
        return date.toLocaleDateString(Qt.locale(), Locale.ShortFormat)
    }

    function revealCurrent() {
        const notes = backend.notes
        for (let i = 0; i < notes.length; ++i)
            if (notes[i].id === backend.currentId) {
                list.positionViewAtIndex(i, ListView.Contain)
                return
            }
    }

    onClosing: backend.close()

    Connections {
        target: backend
        function onTextLoaded(text) {
            // A reload of the same note keeps the cursor where it was; a
            // newly opened note starts at its end, ready to add to.
            const keep = backend.currentId === win.loadedId
            const position = editor.cursorPosition
            win.loading = true
            editor.text = text
            editor.cursorPosition = keep ? Math.min(position, text.length) : text.length
            win.loading = false
            win.loadedId = backend.currentId
        }
        function onCurrentChanged() { Qt.callLater(win.revealCurrent) }
        function onNotesChanged() { Qt.callLater(win.revealCurrent) }
    }

    Shortcut { sequences: [StandardKey.New]; context: Qt.ApplicationShortcut; onActivated: { backend.newNote(); win.edit() } }
    Shortcut { sequences: [StandardKey.Find]; context: Qt.ApplicationShortcut; onActivated: win.find() }
    Shortcut { sequence: "/"; enabled: win.browsing; context: Qt.ApplicationShortcut; onActivated: win.find() }
    Shortcut { sequence: "Alt+Up"; context: Qt.ApplicationShortcut; onActivated: backend.openRelative(-1) }
    Shortcut { sequence: "Alt+Down"; context: Qt.ApplicationShortcut; onActivated: backend.openRelative(1) }
    Shortcut { sequences: ["Up", "K"]; enabled: win.browsing; context: Qt.ApplicationShortcut; onActivated: backend.openRelative(-1) }
    Shortcut { sequences: ["Down", "J"]; enabled: win.browsing; context: Qt.ApplicationShortcut; onActivated: backend.openRelative(1) }
    Shortcut { sequences: ["Space", "Return", "Enter", "E"]; enabled: win.browsing; context: Qt.ApplicationShortcut; onActivated: { win.helpVisible = false; win.edit() } }
    Shortcut { sequence: "N"; enabled: win.browsing; context: Qt.ApplicationShortcut; onActivated: { backend.newNote(); win.edit() } }
    Shortcut { sequence: "Ctrl+Del"; context: Qt.ApplicationShortcut; onActivated: deleteDialog.open() }
    Shortcut { sequence: "Del"; enabled: win.browsing; context: Qt.ApplicationShortcut; onActivated: deleteDialog.open() }
    Shortcut { sequence: "Escape"; enabled: win.browsing; context: Qt.ApplicationShortcut
        onActivated: win.helpVisible ? win.helpVisible = false : search.text = "" }
    Shortcut { sequences: ["?", "Shift+?"]; enabled: win.browsing; context: Qt.ApplicationShortcut; onActivated: win.helpVisible = !win.helpVisible }
    Shortcut { sequence: "F1"; context: Qt.ApplicationShortcut; onActivated: win.helpVisible = !win.helpVisible }
    Shortcut { sequences: [StandardKey.Quit, "Ctrl+Q"]; context: Qt.ApplicationShortcut; onActivated: win.quit() }
    Shortcut { sequence: "Q"; enabled: win.browsing; context: Qt.ApplicationShortcut; onActivated: win.quit() }

    // Right-to-left languages mirror the window; the Translator sets the
    // application's layout direction.
    Item {
        id: browser
        anchors.fill: parent
        focus: true
        LayoutMirroring.enabled: Qt.application.layoutDirection === Qt.RightToLeft
        LayoutMirroring.childrenInherit: true

        RowLayout {
            anchors.fill: parent
            spacing: 0

            // Sidebar: search and the list of notes, newest first.
            Rectangle {
                Layout.preferredWidth: 300
                Layout.fillHeight: true
                color: "#131316"

                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 12
                    spacing: 8

                    TextField {
                        id: search
                        Layout.fillWidth: true
                        placeholderText: qsTr("Search notes")
                        onTextChanged: backend.filter = text
                        Keys.onEscapePressed: text ? text = "" : win.browse()
                        Keys.onReturnPressed: { backend.openFirstMatch(); win.edit() }
                        Keys.onEnterPressed: { backend.openFirstMatch(); win.edit() }
                        Keys.onDownPressed: { backend.openFirstMatch(); win.browse() }
                    }

                    ListView {
                        id: list
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        clip: true
                        spacing: 2
                        model: backend.notes
                        boundsBehavior: Flickable.StopAtBounds
                        ScrollBar.vertical: ScrollBar {}

                        delegate: ItemDelegate {
                            id: row
                            required property var modelData
                            readonly property bool selected: modelData.id === backend.currentId
                            width: ListView.view.width
                            height: 62
                            focusPolicy: Qt.NoFocus
                            onClicked: { backend.open(modelData.id); win.edit() }

                            background: Rectangle {
                                radius: Math.min(4, theme.radius)
                                color: row.selected ? "#202027" : row.hovered ? "#19191e" : "transparent"
                                Rectangle {
                                    anchors.left: parent.left
                                    anchors.verticalCenter: parent.verticalCenter
                                    width: 3
                                    height: parent.height - 18
                                    color: theme.accent
                                    visible: row.selected
                                }
                            }

                            contentItem: ColumnLayout {
                                spacing: 3
                                Label {
                                    Layout.fillWidth: true
                                    text: row.modelData.title || qsTr("Untitled")
                                    font.pixelSize: 14
                                    font.weight: Font.DemiBold
                                    color: row.modelData.title ? "#ededf0" : "#8a8a93"
                                    elide: Text.ElideRight
                                    horizontalAlignment: Text.AlignLeft
                                }
                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: 8
                                    Label {
                                        text: win.formatDate(row.modelData.modified)
                                        font.pixelSize: 12
                                        color: row.selected ? theme.accent : "#8a8a93"
                                    }
                                    Label {
                                        Layout.fillWidth: true
                                        text: row.modelData.preview
                                        font.pixelSize: 12
                                        color: "#6e6e77"
                                        elide: Text.ElideRight
                                        horizontalAlignment: Text.AlignLeft
                                    }
                                }
                            }
                        }

                        Label {
                            anchors.centerIn: parent
                            visible: list.count === 0 && search.text !== ""
                            text: qsTr("No matching notes")
                            color: "#8a8a93"
                        }
                    }
                }
            }

            Rectangle {
                Layout.preferredWidth: 1
                Layout.fillHeight: true
                color: "#222228"
            }

            // The editor for the open note, with a status line under it.
            ColumnLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                spacing: 0

                Rectangle {
                    Layout.fillWidth: true
                    visible: backend.error !== ""
                    implicitHeight: errorLabel.implicitHeight + 16
                    color: "#3a1418"
                    Label {
                        id: errorLabel
                        anchors.fill: parent
                        anchors.margins: 8
                        anchors.leftMargin: 24
                        text: backend.error
                        color: "#ffb4ab"
                        wrapMode: Text.Wrap
                    }
                }

                ScrollView {
                    id: scroller
                    Layout.fillWidth: true
                    Layout.fillHeight: true

                    TextArea {
                        id: editor
                        leftPadding: 32
                        rightPadding: 32
                        topPadding: 28
                        bottomPadding: 28
                        wrapMode: TextArea.Wrap
                        textFormat: TextEdit.PlainText
                        font.pixelSize: 16
                        color: "#ededf0"
                        selectionColor: theme.accent
                        selectedTextColor: theme.accentForeground
                        placeholderText: qsTr("Start writing…")
                        placeholderTextColor: "#5a5a63"
                        background: null
                        onTextChanged: if (!win.loading) backend.setText(text)
                        Keys.onEscapePressed: win.browse()
                    }
                }

                RowLayout {
                    Layout.fillWidth: true
                    Layout.leftMargin: 24
                    Layout.rightMargin: 24
                    Layout.bottomMargin: 10
                    Layout.topMargin: 6
                    spacing: 12

                    Label {
                        Layout.fillWidth: true
                        text: qsTr("%n notes", "", backend.totalCount) + "  ·  " + backend.directory
                        color: "#6e6e77"
                        font.pixelSize: 12
                        elide: Text.ElideMiddle
                        horizontalAlignment: Text.AlignLeft
                    }
                    Label {
                        text: backend.dirty ? qsTr("Saving…") : qsTr("Saved")
                        color: "#6e6e77"
                        font.pixelSize: 12
                    }
                    Label {
                        text: qsTr("? for shortcuts")
                        color: "#6e6e77"
                        font.pixelSize: 12
                        visible: !win.typing
                    }
                }
            }
        }

        // Every shortcut, shown with ? or F1.
        Rectangle {
            anchors.fill: parent
            visible: win.helpVisible
            color: "#cc0e0e10"

            MouseArea { anchors.fill: parent; onClicked: win.helpVisible = false }

            Rectangle {
                anchors.centerIn: parent
                width: helpContent.implicitWidth + 56
                height: helpContent.implicitHeight + 56
                color: "#18181c"
                border.color: "#2a2a31"
                radius: theme.radius

                ColumnLayout {
                    id: helpContent
                    anchors.centerIn: parent
                    spacing: 16
                    Label {
                        text: qsTr("Keyboard shortcuts")
                        font.pixelSize: 18
                        font.weight: Font.DemiBold
                    }
                    ColumnLayout {
                        spacing: 8
                        Repeater {
                            model: [
                                ["Ctrl+N", qsTr("New note")],
                                ["Ctrl+F  /", qsTr("Search notes")],
                                ["Alt+↑ ↓", qsTr("Previous or next note")],
                                ["Esc", qsTr("Leave the editor to browse")],
                                ["↑ ↓  J K", qsTr("Previous or next note, while browsing")],
                                ["Space  Enter", qsTr("Edit the selected note")],
                                ["N", qsTr("New note, while browsing")],
                                ["Ctrl+Del  Del", qsTr("Move the note to the trash")],
                                ["Ctrl+Z  Ctrl+Shift+Z", qsTr("Undo and redo")],
                                ["?  F1", qsTr("Show or hide shortcuts")],
                                ["Ctrl+Q  Q", qsTr("Quit")]
                            ]
                            delegate: RowLayout {
                                required property var modelData
                                spacing: 28
                                Label {
                                    Layout.preferredWidth: 170
                                    text: modelData[0]
                                    color: theme.accent
                                    font.family: "monospace"
                                }
                                Label { text: modelData[1]; color: "#d6d6dc" }
                            }
                        }
                    }
                    Label {
                        text: qsTr("Notes save themselves as you type.")
                        color: "#8a8a93"
                        font.pixelSize: 12
                    }
                }
            }
        }
    }

    Dialog {
        id: deleteDialog
        anchors.centerIn: parent
        modal: true
        focus: true
        title: qsTr("Move this note to the trash?")
        // Popups live in the window's overlay and don't inherit its theme.
        Material.theme: Material.Dark
        Material.accent: theme.accent
        Material.background: "#18181c"
        Material.roundedScale: theme.radius
        onAccepted: backend.removeCurrent()
        onClosed: win.browse()

        width: Math.min(480, win.width - 64)
        padding: 24
        topPadding: 8

        // Drawn by hand so the dialog matches the window's corners and dark
        // panels instead of Material's elevated card.
        background: Rectangle {
            color: "#18181c"
            border.color: "#2a2a31"
            radius: theme.radius
        }
        Overlay.modal: Rectangle { color: "#b30e0e10" }

        header: Label {
            text: deleteDialog.title
            wrapMode: Text.Wrap
            padding: 24
            bottomPadding: 8
            font.pixelSize: 18
            font.weight: Font.DemiBold
            color: "#ededf0"
        }

        contentItem: Label {
            text: qsTr("“%1” can be restored from the trash.").arg(backend.currentTitle || qsTr("Untitled"))
            wrapMode: Text.Wrap
            color: "#c4c4cc"
        }

        Shortcut { sequences: ["Return", "Enter"]; enabled: deleteDialog.visible; onActivated: deleteDialog.accept() }

        footer: DialogButtonBox {
            background: null
            padding: 12
            Button {
                text: qsTr("Cancel")
                flat: true
                DialogButtonBox.buttonRole: DialogButtonBox.RejectRole
            }
            Button {
                text: qsTr("Move to trash")
                highlighted: true
                DialogButtonBox.buttonRole: DialogButtonBox.AcceptRole
            }
        }
    }
}

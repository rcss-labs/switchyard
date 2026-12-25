import QtQuick

/// A field to search in: a lens, and a button that empties it (Escape does the same).
EntryField {
    id: box
    iconName: "search"
    rightPadding: text !== "" ? Look.control : Look.m
    Keys.onEscapePressed: (event) => { if (text !== "") clear(); else event.accepted = false }
    ActionButton {
        visible: box.text !== ""
        anchors { right: parent.right; rightMargin: Look.xs; verticalCenter: parent.verticalCenter }
        width: Look.control - Look.s; height: width
        kind: "ghost"; icon.name: "edit-clear"; tip: "Clear"
        onClicked: box.clear()
    }
}

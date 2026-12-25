import QtQuick

/// A setting that is on or off.
SettingRow {
    id: row
    property alias checked: toggle.checked
    property alias switchName: toggle.objectName
    signal toggled()
    Toggle {
        id: toggle
        text: row.label
        Accessible.name: row.label
        Accessible.description: row.hint
        onToggled: row.toggled()
    }
}

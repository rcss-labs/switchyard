import QtQuick
import QtQuick.Layouts

/// Common frame of a settings category: one column of cards that scrolls, and below it, only when something differs from
/// what is stored, the bar that saves it. A pane that stores through `settings.save` gives `draftFrom` (the values of
/// the settings), `fill` (shows such values; it leaves a field that already says so alone) and `collect` (what the fields say).
Item {
    id: pane
    property string title
    /// Shown above the cards, with one line under it; the cards' own titles are enough where this is empty.
    property string heading: ""
    property string sub: ""
    property alias actions: headActions.data
    property string saveName: "settingsSave"
    property string discardName: saveName.replace("Save", "Discard")
    property var draftFrom: null
    property var fill: null
    property var collect: null
    /// Why this cannot be stored; empty when it can.
    property var problem: (draft) => ""
    /// Why nothing can be saved as the fields are now, said beside the button without pressing it.
    property string blocked: ""
    onBlockedChanged: if (blocked === "") error = ""
    property var clean: (patch) => patch
    /// Runs just before the fields are stored.
    property var prepare: () => {}
    /// The stored values the fields were last filled from.
    property var shownAs: null
    property bool dirty: shownAs !== null && collect !== null && differing(collect(), shownAs).length > 0
    property bool saving: false
    property string error: ""
    default property alias content: inner.data
    signal saveRequested()
    signal discardRequested()
    /// Core has stored what Save sent.
    signal saved()

    function stable(value) {
        return JSON.stringify(value, (key, v) => v && typeof v === "object" && !Array.isArray(v)
            ? Object.keys(v).sort().reduce((o, k) => { o[k] = v[k]; return o }, {}) : v)
    }
    function differing(a, b) { return Object.keys(a).filter(k => stable(a[k]) !== stable(b[k])) }
    /// Fills the fields from the settings; what the owner changed and has not saved stays.
    function load() {
        if (saving) return
        const stored = draftFrom(app.settings)
        fill(shownAs ? app.rebasedSettings(collect(), shownAs, stored) : stored)
        shownAs = stored
    }
    function store() {
        prepare()
        const sent = collect()
        error = problem(sent)
        if (error !== "") return
        const patch = {}
        for (const key of differing(sent, shownAs)) patch[key] = sent[key]
        saving = true
        app.saveSettings(clean(patch), function(ok, message) {
            pane.saving = false
            pane.error = ok ? "" : message
            if (!ok) return
            pane.saved()
            // What was typed while it was on its way stays; the rest shows what Core stored.
            pane.shownAs = sent
            pane.load()
        })
    }
    onSaveRequested: if (draftFrom !== null) store()
    onDiscardRequested: {
        error = ""
        if (draftFrom === null) return
        const stored = draftFrom(app.settings)
        fill(stored)
        shownAs = stored
    }
    onDirtyChanged: {
        if (!dirty) error = ""
        if (draftFrom !== null) app.setUnsavedSettings(title, dirty)
    }
    onVisibleChanged: if (visible) body.contentY = 0

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        PageBody {
            id: body
            objectName: "settingsBody"
            Layout.fillWidth: true
            Layout.fillHeight: true
            maxWidth: 720
            // Less to show than before: never leave the view below the end.
            onContentHeightChanged: if (contentY > Math.max(0, contentHeight - height)) contentY = Math.max(0, contentHeight - height)

            RowLayout {
                visible: pane.heading !== ""
                Layout.fillWidth: true
                Layout.bottomMargin: -Look.s
                spacing: Look.m
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Look.xs
                    Words { text: pane.heading; font.pixelSize: Look.size(17); font.weight: Font.DemiBold; Layout.fillWidth: true }
                    Words { visible: text !== ""; text: pane.sub; quiet: true; wrapMode: Text.WordWrap; Layout.fillWidth: true }
                }
                RowLayout { id: headActions; spacing: Look.s; Layout.alignment: Qt.AlignTop }
            }
            ColumnLayout { id: inner; Layout.fillWidth: true; spacing: Look.xl }
        }
        Rectangle {
            objectName: pane.saveName + "Bar"
            visible: pane.dirty || pane.saving || pane.blocked !== ""
            Layout.fillWidth: true
            implicitHeight: bar.implicitHeight + Look.m * 2
            color: Look.side
            Rectangle { width: parent.width; height: 1; color: Look.line }
            RowLayout {
                id: bar
                anchors { left: parent.left; right: parent.right; verticalCenter: parent.verticalCenter; leftMargin: Look.xl; rightMargin: Look.xl }
                spacing: Look.s
                Words {
                    objectName: pane.saveName + "State"
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    readonly property string wrong: pane.blocked !== "" ? pane.blocked : pane.error
                    color: wrong !== "" ? Look.toneInk("bad") : Look.ink
                    text: pane.saving ? "Saving\u2026" : wrong !== "" ? wrong : "You have unsaved changes"
                    Accessible.role: wrong !== "" ? Accessible.AlertMessage : Accessible.StaticText
                    Accessible.name: text
                }
                ActionButton { objectName: pane.discardName; text: "Discard"; enabled: !pane.saving; onClicked: pane.discardRequested() }
                ActionButton { objectName: pane.saveName; kind: "primary"; text: pane.saving ? "Saving\u2026" : "Save"; enabled: !pane.saving && pane.blocked === ""; onClicked: pane.saveRequested() }
            }
        }
    }
}

import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

/// Policy profiles (admin): capability rules, approvable flags and lists (design 8.1, 8.2).
SettingsPane {
    id: pane
    title: "Policies"
    admin: true
    saveText: "Save profile"
    property var draft: null        // { name, rules: {cap: {mode, approvable}}, network_allowlist: [], ... }
    property bool isNew: false

    function lines(text) { return text.split("\n").map(s => s.trim()).filter(s => s !== "") }
    function select(profile) {
        isNew = false
        draft = JSON.parse(JSON.stringify(profile))
        message = ""
        loadFields()
    }
    function startNew() {
        isNew = true
        const rules = {}
        for (const c of app.capabilities()) rules[c.id] = { mode: "ask", approvable: true }
        draft = { name: "", rules: rules, network_allowlist: [], protected_branches: ["main"], prod_aws_profiles: [], mcp_allowlist: [], credential_bindings: [] }
        message = ""
        loadFields()
    }
    /// Every capability this client knows, then any extra ones the Core sent (shown by a readable name).
    function capabilityRows() {
        const rows = app.capabilities()
        const known = rows.map(c => c.id)
        if (draft) for (const id of Object.keys(draft.rules)) if (known.indexOf(id) < 0) rows.push({ id: id, label: app.capabilityLabel(id) })
        return rows
    }
    function selectFirstIfNone() {
        if (draft === null && !isNew && app.policies.length > 0) select(app.policies[0])
    }
    Component.onCompleted: selectFirstIfNone()
    Connections { target: app; function onConfigChanged() { pane.selectFirstIfNone() } }
    function loadFields() {
        nameField.text = draft.name
        network.text = (draft.network_allowlist || []).join("\n")
        branches.text = (draft.protected_branches || []).join("\n")
        prod.text = (draft.prod_aws_profiles || []).join("\n")
        mcp.text = (draft.mcp_allowlist || []).join("\n")
    }
    function setRule(cap, key, value) {
        const next = JSON.parse(JSON.stringify(draft))
        next.rules[cap] = Object.assign({ mode: "ask", approvable: true }, next.rules[cap])
        next.rules[cap][key] = value
        draft = next
    }
    function toggleBinding(name, on) {
        const next = JSON.parse(JSON.stringify(draft))
        const set = (next.credential_bindings || []).filter(n => n !== name)
        if (on) set.push(name)
        next.credential_bindings = set
        draft = next
    }
    onSaveRequested: {
        const profile = JSON.parse(JSON.stringify(draft))
        profile.name = nameField.text.trim()
        profile.network_allowlist = lines(network.text)
        profile.protected_branches = lines(branches.text)
        profile.prod_aws_profiles = lines(prod.text)
        profile.mcp_allowlist = lines(mcp.text)
        if (profile.name === "") { report(false, "Give the profile a name"); return }
        saving = true
        app.call("policies.save", { profile: profile }, function(ok, r, m) {
            report(ok, ok ? "Saved" : m)
            if (ok) { isNew = false; draft = r }
        })
    }

    Kirigami.InlineMessage {
        Layout.fillWidth: true
        visible: app.loadErrors.policies !== undefined
        type: Kirigami.MessageType.Error
        text: app.plainText("Could not load policies: " + app.loadErrors.policies)
        actions: Kirigami.Action { text: "Retry"; onTriggered: app.refreshAll() }
    }
    RowLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.largeSpacing
        QQC2.Label { text: "Profile:" }
        Repeater {
            model: app.policyNames
            QQC2.ToolButton {
                required property string modelData
                text: app.plainText(modelData)
                checkable: true
                autoExclusive: true
                checked: !pane.isNew && pane.draft !== null && pane.draft.name === modelData
                onClicked: { for (const p of app.policies) if (p.name === modelData) pane.select(p) }
            }
        }
        QQC2.ToolButton { text: "New profile"; icon.name: "list-add"; onClicked: pane.startNew() }
        Item { Layout.fillWidth: true }
    }
    QQC2.Label { textFormat: Text.PlainText; visible: pane.draft === null; text: app.policyNames.length === 0 ? "No policy profiles yet. Create one." : "Pick a profile to edit its rules."; opacity: 0.75 }

    ColumnLayout {
        visible: pane.draft !== null
        Layout.fillWidth: true
        spacing: Kirigami.Units.largeSpacing
        QQC2.TextField { id: nameField; Layout.fillWidth: true; placeholderText: "Profile name (lowercase, hyphens)"; readOnly: !pane.isNew }
        QQC2.Label { text: "Blocked rows that are not approvable cannot be loosened by an approval or a per-agent override."; opacity: 0.75; wrapMode: Text.Wrap; Layout.fillWidth: true }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 0
            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.largeSpacing
                QQC2.Label { text: "Capability"; font.bold: true; Layout.fillWidth: true }
                QQC2.Label { text: "Mode"; font.bold: true; Layout.preferredWidth: Kirigami.Units.gridUnit * 7 }
                QQC2.Label { text: "Approvable"; font.bold: true; Layout.preferredWidth: Kirigami.Units.gridUnit * 5 }
            }
            Kirigami.Separator { Layout.fillWidth: true }
            Repeater {
                model: pane.draft ? pane.capabilityRows() : []
                delegate: RowLayout {
                    id: crow
                    required property var modelData
                    readonly property var rule: pane.draft && pane.draft.rules[modelData.id] ? pane.draft.rules[modelData.id] : { mode: "ask", approvable: true }
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.largeSpacing
                    QQC2.Label { textFormat: Text.PlainText; text: crow.modelData.label; Layout.fillWidth: true; elide: Text.ElideRight }
                    QQC2.ComboBox {
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 7
                        model: ["allow", "ask", "block"]
                        currentIndex: Math.max(0, model.indexOf(crow.rule.mode))
                        onActivated: pane.setRule(crow.modelData.id, "mode", currentText)
                        Accessible.name: crow.modelData.label + " mode"
                    }
                    QQC2.CheckBox {
                        checked: crow.rule.approvable !== false
                        onToggled: pane.setRule(crow.modelData.id, "approvable", checked)
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 5
                        Accessible.name: crow.modelData.label + " approvable"
                    }
                }
            }
        }

        Kirigami.FormLayout {
            Layout.fillWidth: true
            TextBlock { id: network; Kirigami.FormData.label: "Network allowlist:"; Layout.fillWidth: true; rows: 4; placeholderText: "One host per line"; monospace: "monospace" }
            TextBlock { id: branches; Kirigami.FormData.label: "Protected branches:"; Layout.fillWidth: true; rows: 3; placeholderText: "One branch per line"; monospace: "monospace" }
            TextBlock { id: prod; Kirigami.FormData.label: "Prod AWS profiles:"; Layout.fillWidth: true; rows: 3; placeholderText: "One profile per line"; monospace: "monospace" }
            TextBlock { id: mcp; objectName: "mcpAllowlist"; Kirigami.FormData.label: "MCP allowlist:"; Layout.fillWidth: true; rows: 3; placeholderText: "One tool name per line, or a server prefix ending in *"; monospace: "monospace" }
            ColumnLayout {
                Kirigami.FormData.label: "Credential bindings:"
                Repeater {
                    model: app.credentials
                    QQC2.CheckBox {
                        required property var modelData
                        text: app.plainText(modelData.name)
                        checked: pane.draft && (pane.draft.credential_bindings || []).indexOf(modelData.name) >= 0
                        onToggled: pane.toggleBinding(modelData.name, checked)
                    }
                }
                QQC2.Label { visible: app.credentials.length === 0; text: "No credential bindings defined"; opacity: 0.7 }
            }
        }
        RowLayout {
            visible: !pane.isNew
            QQC2.Button { text: "Delete profile..."; icon.name: "edit-delete"; onClicked: confirmDelete.open() }
        }
    }

    SyDialog {
        id: confirmDelete
        title: "Delete profile"
        property string error: ""
        onOpened: error = ""
        ColumnLayout {
            spacing: Kirigami.Units.largeSpacing
            QQC2.Label { textFormat: Text.PlainText; text: "Delete the policy profile \"" + (pane.draft ? pane.draft.name : "") + "\"? Agents using it keep running with their current rules."; wrapMode: Text.Wrap; Layout.fillWidth: true }
            Kirigami.InlineMessage { Layout.fillWidth: true; visible: confirmDelete.error !== ""; type: Kirigami.MessageType.Error; text: app.plainText(confirmDelete.error) }
            DialogButtons {
                acceptText: "Delete"
                destructive: true
                onRejected: confirmDelete.close()
                onAccepted: app.call("policies.delete", { name: pane.draft.name }, function(ok, r, m) {
                    if (ok) { confirmDelete.close(); pane.draft = null } else confirmDelete.error = m
                })
            }
        }
    }
}

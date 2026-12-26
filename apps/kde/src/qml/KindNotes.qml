import QtQuick

/// What a form says about the kind that is chosen, when it cannot do all that the others can.
Words {
    id: notes
    property string wire
    readonly property var kind: app.kindByWire[wire] || null
    visible: text !== ""
    wrapMode: Text.Wrap
    quiet: true
    small: true
    text: {
        if (!kind) return ""
        const lines = []
        if (kind.wire === "opencode") lines.push(kind.name + " uses its own default model.")
        const missing = ["limits", "search", "steps"].filter(a => kind.abilities[a] !== true)
        if (missing.length > 0) lines.push("Not yet for " + kind.name + ": " + missing.join(", ") + ".")
        return lines.join("\n")
    }
}

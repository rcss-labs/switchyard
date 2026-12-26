import QtQuick

/// A choice of the kinds of agent Core knows, by name. A kind it was given that Core does not name (any more) stays
/// in the list under its word, so that saving says what was there.
Dropdown {
    id: box
    /// Choices before the kinds: [{wire, name}].
    property var lead: []
    /// The word last set or chosen.
    property string kept: "claude"
    readonly property var choices: {
        const list = lead.concat(app.agentKinds)
        return list.some(k => k.wire === kept) ? list : list.concat([{ wire: kept, name: kept }])
    }
    readonly property string wire: choices[currentIndex] ? choices[currentIndex].wire : kept
    function indexOfWire(word) { return Math.max(0, choices.findIndex(k => k.wire === word)) }
    function select(word) {
        kept = word
        currentIndex = indexOfWire(word)
    }
    model: choices.map(k => k.name)
    // A list that is replaced starts at its first entry again.
    onModelChanged: currentIndex = indexOfWire(kept)
    Component.onCompleted: currentIndex = indexOfWire(kept)
    onActivated: kept = wire
}

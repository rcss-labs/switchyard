import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

/// One row of an item's detail: a section heading, a comment's head, a link, or a block of its text. Every text comes
/// from outside; a link is opened only by app.openLink.
Item {
    id: block
    required property var row
    readonly property string kind: row.kind
    readonly property bool isText: kind === "text" || kind === "code" || kind === "table" || kind === "rule"
    readonly property bool marked: row.marked === true
    readonly property int quote: isText ? row.quote : 0
    readonly property bool rtl: isText && row.rtl === true
    readonly property int step: Kirigami.Units.smallSpacing
    readonly property color quiet: Qt.alpha(Kirigami.Theme.textColor, 0.68)
    readonly property color faint: Qt.alpha(Kirigami.Theme.textColor, 0.14)
    readonly property bool dark: Kirigami.Theme.backgroundColor.hslLightness < 0.5
    readonly property color toneInk: Brand.tone(dark, row.tone || "neutral", Qt.alpha(Kirigami.Theme.textColor, 0.55))

    readonly property int topGap: kind === "section" ? (row.first ? step * 2 : step * 6)
        : kind === "comment" ? (row.first ? step : step * 3)
        : kind === "link" ? (row.first ? step * 2 : 0)
        : kind === "note" ? step * 3 : row.gap * step
    // A quote or a marked message reaches up to the block before it, so its edge is one line.
    readonly property int above: isText && (row.join === true || (marked && kind !== "comment")) ? 0 : topGap
    readonly property int inside: isText ? topGap - above : 0
    readonly property int below: marked && (kind === "comment" ? row.bare : row.end === true) ? step * 2 : quote > 0 ? step : 0
    readonly property int edge: marked ? step * 3 : 0
    readonly property int under: isText && row.marked !== undefined ? Kirigami.Units.gridUnit * 1.5 + step * 2 : 0 // below a writer's name
    implicitHeight: Math.round(above + inside + content.height + below)
    height: implicitHeight

    // The message the owner reacted to.
    Rectangle {
        visible: block.marked
        y: block.above
        width: parent.width
        height: parent.height - y
        color: Qt.alpha(Brand.signalOrange, block.dark ? 0.12 : 0.08)
        Rectangle { width: 3; height: parent.height; color: Brand.signalOrange }
    }
    // A quote, or a panel such as Jira's "Warning".
    Rectangle {
        visible: block.quote > 0
        x: block.edge + block.under
        y: block.above
        width: parent.width - x
        height: parent.height - y - (block.quote > 0 ? 0 : block.below)
        color: Qt.alpha(block.toneInk, 0.09)
        Repeater {
            model: block.quote
            Rectangle {
                required property int index
                x: block.rtl ? parent.width - width - index * block.step * 3 : index * block.step * 3
                width: 3
                height: parent.height
                color: block.toneInk
            }
        }
    }

    Loader {
        id: content
        x: block.edge + block.under + (block.rtl ? 0 : block.quote * block.step * 3) + (block.quote > 0 && !block.rtl ? block.step : 0)
        y: block.above + block.inside + (block.quote > 0 && block.row.join !== true ? block.step : 0)
        width: parent.width - block.edge - block.under - block.quote * block.step * 3 - (block.quote > 0 ? block.step * 3 : 0) - (block.marked ? block.step * 2 : 0)
        sourceComponent: block.kind === "text" ? textBlock : block.kind === "code" ? codeBlock : block.kind === "table" ? tableBlock
            : block.kind === "rule" ? ruleBlock : block.kind === "section" ? sectionRow : block.kind === "comment" ? commentRow
            : block.kind === "link" ? linkRow : noteRow
    }

    // The style of the rich text that markdownblocks.cpp writes: colours of the scheme, monospace for code.
    component Rich: TextEdit {
        property string html
        property bool heading: false
        property bool rightToLeft: block.rtl // by its own words, paragraph by paragraph
        readOnly: true
        selectByMouse: true
        textFormat: TextEdit.RichText
        wrapMode: TextEdit.Wrap
        color: Kirigami.Theme.textColor
        selectionColor: Kirigami.Theme.highlightColor
        selectedTextColor: Kirigami.Theme.highlightedTextColor
        font.family: Kirigami.Theme.defaultFont.family
        font.pointSize: Kirigami.Theme.defaultFont.pointSize * 1.05
        text: "<html><head><style>a { color: " + Kirigami.Theme.linkColor + "; text-decoration: none; } .c { font-family: monospace; background-color: "
              + (block.dark ? "#3a3f44" : "#e8eaed") + "; }</style></head><body><p" + (rightToLeft ? " dir=\"rtl\"" : "") + " style=\"line-height:" + (heading ? 100 : 128) + "%\">" + html + "</p></body></html>"
        onLinkActivated: (link) => app.openLink(link)
        HoverHandler { cursorShape: parent.hoveredLink !== "" ? Qt.PointingHandCursor : Qt.IBeamCursor }
    }

    Component {
        id: textBlock
        Item {
            readonly property var row: block.row
            readonly property int level: row.level
            readonly property string marker: row.marker
            readonly property int hang: marker === "" ? 0 : Kirigami.Units.gridUnit * 1.4
            readonly property int indented: Math.max(0, row.indent - (marker === "" ? 0 : 1)) * Kirigami.Units.gridUnit * 1.4
            implicitHeight: words.implicitHeight

            QQC2.Label {
                visible: parent.marker !== "" && parent.marker !== "todo" && parent.marker !== "done"
                x: block.rtl ? parent.width - parent.indented - width : parent.indented
                width: parent.hang
                horizontalAlignment: block.rtl ? Text.AlignLeft : Text.AlignHCenter
                anchors.baseline: words.baseline
                textFormat: Text.PlainText
                text: parent.marker
                color: block.quiet
                font: words.font
            }
            // A task: a box, ticked when done.
            Rectangle {
                objectName: "inboxTask"
                visible: parent.marker === "todo" || parent.marker === "done"
                x: block.rtl ? parent.width - parent.indented - width : parent.indented
                // Beside the middle of the first line (contentHeight: read again once the text is laid out).
                y: { const line = words.contentHeight > 0 ? words.positionToRectangle(0) : Qt.rect(0, 0, 0, 0); return line.y + (line.height - height) / 2 }
                width: Kirigami.Units.gridUnit * 0.85
                height: width
                radius: 3
                color: parent.marker === "done" ? Kirigami.Theme.highlightColor : "transparent"
                border.width: parent.marker === "done" ? 0 : 1.5
                border.color: block.quiet
                QQC2.Label { anchors.centerIn: parent; visible: parent.parent.marker === "done"; text: "\u2713"; color: Kirigami.Theme.highlightedTextColor; font.pixelSize: parent.height * 0.85; font.bold: true; Accessible.ignored: true }
                Accessible.role: Accessible.CheckBox
                Accessible.name: parent.marker === "done" ? "Done" : "To do"
            }
            Rich {
                id: words
                objectName: "inboxText"
                readonly property string plain: parent.row.plain
                x: block.rtl ? 0 : parent.indented + parent.hang
                width: parent.width - parent.indented - parent.hang
                html: parent.row.html
                heading: parent.level > 0
                font.pointSize: Kirigami.Theme.defaultFont.pointSize * (parent.level === 1 ? 1.4 : parent.level === 2 ? 1.22 : parent.level === 3 ? 1.1 : 1.05)
                font.weight: parent.level > 0 ? Font.DemiBold : Font.Normal
                opacity: parent.marker === "done" ? 0.7 : 1
                Accessible.name: plain
            }
        }
    }

    Component {
        id: codeBlock
        // As wide as the page at most: a long line scrolls inside.
        Rectangle {
            objectName: "inboxCode"
            implicitHeight: code.implicitHeight + block.step * 4 + (flick.contentWidth > flick.width ? bar.height : 0)
            radius: Kirigami.Units.cornerRadius
            color: Qt.alpha(Kirigami.Theme.textColor, 0.055)
            border.width: 1
            border.color: block.faint
            Flickable {
                id: flick
                anchors.fill: parent
                anchors.margins: 1
                clip: true
                contentWidth: code.implicitWidth + block.step * 6
                contentHeight: height
                flickableDirection: Flickable.HorizontalFlick
                boundsBehavior: Flickable.StopAtBounds
                interactive: contentWidth > width
                QQC2.ScrollBar.horizontal: QQC2.ScrollBar { id: bar; policy: flick.contentWidth > flick.width ? QQC2.ScrollBar.AlwaysOn : QQC2.ScrollBar.AlwaysOff }
                TextEdit {
                    id: code
                    x: block.step * 3
                    y: block.step * 2
                    readOnly: true
                    selectByMouse: true
                    textFormat: TextEdit.PlainText
                    text: block.row.text
                    color: Kirigami.Theme.textColor
                    selectionColor: Kirigami.Theme.highlightColor
                    selectedTextColor: Kirigami.Theme.highlightedTextColor
                    font.family: "monospace"
                    font.pointSize: Kirigami.Theme.defaultFont.pointSize * 0.98
                    Accessible.name: "Code"
                }
            }
            QQC2.Label {
                anchors { right: parent.right; top: parent.top; rightMargin: block.step * 2; topMargin: block.step }
                visible: block.row.lang !== "" && code.implicitWidth + width + block.step * 8 < parent.width
                textFormat: Text.PlainText
                text: block.row.lang
                color: block.quiet
                font: Kirigami.Theme.smallFont
            }
        }
    }

    Component {
        id: tableBlock
        Flickable {
            id: table
            objectName: "inboxTable"
            readonly property int columns: block.row.columns
            readonly property var widths: columnWidths(width)
            readonly property real total: widths.reduce((sum, w) => sum + w, 0)
            // By what is in them; narrower ones first keep their longest word whole, and only then does it scroll.
            function columnWidths(available) {
                const letter = Kirigami.Units.gridUnit * 0.5, pad = block.step * 5
                const want = block.row.longest.map(n => Math.min(Math.max(n * letter + pad, Kirigami.Units.gridUnit * 4), Kirigami.Units.gridUnit * 20))
                const need = block.row.longestWord.map((n, i) => Math.min(n * letter + pad, want[i]))
                const wanted = want.reduce((a, b) => a + b, 0), needed = need.reduce((a, b) => a + b, 0)
                if (wanted <= available) return wanted > available * 0.6 ? want.map(w => w * available / wanted) : want
                if (needed >= available) return need
                return want.map((w, i) => need[i] + (w - need[i]) * (available - needed) / (wanted - needed))
            }
            implicitHeight: rows.implicitHeight + (contentWidth > width + 1 ? bar.height : 0)
            contentWidth: total
            contentHeight: rows.implicitHeight
            clip: true
            flickableDirection: Flickable.HorizontalFlick
            boundsBehavior: Flickable.StopAtBounds
            interactive: contentWidth > width + 1
            QQC2.ScrollBar.horizontal: QQC2.ScrollBar { id: bar; policy: table.contentWidth > table.width + 1 ? QQC2.ScrollBar.AlwaysOn : QQC2.ScrollBar.AlwaysOff }
            Rectangle { // around the whole table
                z: 1
                width: table.total
                height: rows.implicitHeight
                color: "transparent"
                border.width: 1
                border.color: block.faint
            }
            Column {
                id: rows
                LayoutMirroring.enabled: block.rtl
                LayoutMirroring.childrenInherit: true
                Repeater {
                    model: block.row.cells.length / table.columns
                    Rectangle {
                        id: line
                        required property int index
                        width: table.total
                        height: cells.implicitHeight + block.step * 3
                        color: index === 0 ? Qt.alpha(Kirigami.Theme.textColor, 0.07) : index % 2 === 0 ? Qt.alpha(Kirigami.Theme.textColor, 0.025) : "transparent"
                        Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: block.faint }
                        Row {
                            id: cells
                            y: block.step * 1.5
                            Repeater {
                                model: table.columns
                                Item {
                                    id: cell
                                    required property int index
                                    width: table.widths[index]
                                    implicitHeight: words.implicitHeight
                                    Rich {
                                        id: words
                                        x: block.step * 2
                                        width: cell.width - block.step * 4
                                        html: block.row.cells[line.index * table.columns + cell.index] || ""
                                        font.pointSize: Kirigami.Theme.defaultFont.pointSize
                                        font.weight: line.index === 0 ? Font.DemiBold : Font.Normal
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    Component {
        id: ruleBlock
        Kirigami.Separator {}
    }

    Component {
        id: sectionRow
        Item {
            objectName: "inboxSection-" + block.row.title
            signal clicked()
            onClicked: app.reader.toggle(block.row.title)
            implicitHeight: head.implicitHeight + block.step * 2 + 1
            Row {
                id: head
                spacing: block.step * 2
                Kirigami.Icon {
                    anchors.verticalCenter: parent.verticalCenter
                    width: Kirigami.Units.iconSizes.small
                    height: width
                    source: block.row.open ? "arrow-down" : "arrow-right"
                }
                Kirigami.Heading {
                    id: title
                    level: 3
                    font.weight: Font.Bold
                    textFormat: Text.PlainText
                    text: block.row.title
                    Accessible.role: Accessible.Heading
                }
                ToneChip { anchors.verticalCenter: parent.verticalCenter; visible: !!block.row.count; text: block.row.count || "" }
            }
            Kirigami.Separator { anchors.bottom: parent.bottom; width: parent.width }
            TapHandler { onTapped: parent.clicked() }
            HoverHandler { cursorShape: Qt.PointingHandCursor }
            activeFocusOnTab: true
            Accessible.role: Accessible.Button
            Accessible.name: block.row.title + (block.row.open ? ", open" : ", closed")
            Keys.onSpacePressed: clicked()
            Keys.onReturnPressed: clicked()
        }
    }

    Component {
        id: commentRow
        Item {
            implicitHeight: (rule.visible ? block.step * 3 : 0) + Math.max(face.height, head.implicitHeight) + (block.marked ? block.step * 2 : 0)
            Kirigami.Separator { id: rule; width: parent.width; visible: !block.row.first && !block.marked }
            // Initials, as a face to find a writer by.
            Rectangle {
                id: face
                y: head.y
                width: Kirigami.Units.gridUnit * 1.5
                height: width
                radius: width / 2
                color: Qt.alpha(Kirigami.Theme.textColor, 0.1)
                QQC2.Label {
                    anchors.centerIn: parent
                    textFormat: Text.PlainText
                    text: block.row.author.split(/[\s._-]+/).filter(word => word !== "").slice(0, 2).map(word => word[0].toUpperCase()).join("")
                    font.pointSize: Kirigami.Theme.defaultFont.pointSize * 0.82
                    font.bold: true
                    color: block.quiet
                    Accessible.ignored: true
                }
            }
            Column {
                id: head
                x: face.width + block.step * 2
                width: parent.width - x
                y: (rule.visible ? block.step * 3 : 0) + (block.marked ? block.step * 2 : 0)
                topPadding: Math.max(0, (face.height - line.height) / 2)
                spacing: block.step / 2
                Flow {
                    id: line
                    width: parent.width
                    spacing: block.step * 2
                    QQC2.Label { textFormat: Text.PlainText; text: block.row.author; font.bold: true; height: Math.max(implicitHeight, mark.visible ? mark.height : 0); verticalAlignment: Text.AlignVCenter }
                    QQC2.Label {
                        height: Math.max(implicitHeight, mark.visible ? mark.height : 0)
                        verticalAlignment: Text.AlignVCenter
                        textFormat: Text.PlainText
                        text: app.formatTime(block.row.at)
                        visible: text !== ""
                        color: block.quiet
                        font: Kirigami.Theme.smallFont
                    }
                    ToneChip { id: mark; visible: !!block.row.chip.text; text: block.row.chip.text || ""; tone: block.row.chip.tone || "neutral" }
                }
                QQC2.Label {
                    visible: block.row.place !== ""
                    width: parent.width
                    elide: Text.ElideLeft
                    textFormat: Text.PlainText
                    text: block.row.place
                    color: block.quiet
                    font.family: "monospace"
                    font.pointSize: Kirigami.Theme.defaultFont.pointSize * 0.88
                }
            }
        }
    }

    Component {
        id: linkRow
        Rectangle {
            id: link
            objectName: "inboxLink"
            signal clicked()
            onClicked: if (block.row.url !== "") app.openLink(block.row.url)
            implicitHeight: Math.max(titleLabel.implicitHeight, chipItem.implicitHeight) + block.step * 4
            color: hover.hovered && block.row.url !== "" ? Qt.alpha(Kirigami.Theme.highlightColor, 0.14) : Kirigami.Theme.alternateBackgroundColor
            activeFocusOnTab: block.row.url !== ""
            Keys.onReturnPressed: clicked()
            Keys.onSpacePressed: clicked()
            Accessible.role: block.row.url !== "" ? Accessible.Link : Accessible.StaticText
            Accessible.name: block.row.key + " " + block.row.title + " " + (block.row.chip.text || "")
            // The rows together are one card: sides on every row, top and bottom at its ends.
            Rectangle { width: 1; height: parent.height; color: block.faint }
            Rectangle { x: parent.width - 1; width: 1; height: parent.height; color: block.faint }
            Rectangle { width: parent.width; height: 1; color: block.faint }
            Rectangle { visible: block.row.last; y: parent.height - 1; width: parent.width; height: 1; color: block.faint }
            Rectangle { anchors.fill: parent; anchors.margins: 1; visible: link.activeFocus; color: "transparent"; border.color: Kirigami.Theme.highlightColor }
            QQC2.Label {
                id: keyLabel
                visible: text !== ""
                x: block.step * 3
                anchors.verticalCenter: parent.verticalCenter
                width: Math.min(implicitWidth, parent.width * 0.35)
                elide: Text.ElideRight
                textFormat: Text.PlainText
                text: block.row.key
                color: block.quiet
                font.family: "monospace"
                font.pointSize: Kirigami.Theme.defaultFont.pointSize * 0.88
            }
            QQC2.Label {
                id: titleLabel
                x: block.step * 3 + (keyLabel.visible ? keyLabel.width + block.step * 3 : 0)
                anchors.verticalCenter: parent.verticalCenter
                width: parent.width - x - (chipItem.visible ? chipItem.width + block.step * 4 : block.step * 3) - (give.visible ? give.width + block.step * 2 : 0)
                wrapMode: Text.Wrap
                maximumLineCount: 3
                elide: Text.ElideRight
                textFormat: Text.PlainText
                text: block.row.title
                color: block.row.url !== "" ? Kirigami.Theme.linkColor : Kirigami.Theme.textColor
            }
            // A ticket's file can be unpacked for an agent.
            QQC2.ToolButton {
                id: give
                // Every row has one, shown only for a file: the name tells them apart.
                objectName: block.row.attachmentId ? "giveBundle_" + block.row.attachmentId : ""
                visible: app.bundles.supported && !!block.row.attachmentId
                anchors { right: chipItem.visible ? chipItem.left : parent.right; rightMargin: block.step * 2; verticalCenter: parent.verticalCenter }
                text: "Give its bundle"
                onClicked: {
                    receivers.model = app.bundleReceivers(app.reader.item.id)
                    receivers.open()
                }
                QQC2.Menu {
                    id: receivers
                    property var model: []
                    y: give.height
                    QQC2.MenuItem { enabled: false; visible: receivers.model.length === 0; height: visible ? implicitHeight : 0; text: "No agent is at work" }
                    Instantiator {
                        model: receivers.model
                        delegate: QQC2.MenuItem {
                            required property var modelData
                            objectName: "giveTo_" + modelData.id
                            text: modelData.name.replace(/&/g, "&&")
                            onTriggered: {
                                app.bundles.fromTicket(modelData.id, app.reader.item.id, block.row.attachmentId)
                                app.openAgent(modelData.id, "bundles")
                            }
                        }
                        onObjectAdded: (index, object) => receivers.insertItem(index, object)
                        onObjectRemoved: (index, object) => receivers.removeItem(object)
                    }
                }
            }
            ToneChip {
                id: chipItem
                visible: !!block.row.chip.text
                anchors { right: parent.right; rightMargin: block.step * 3; verticalCenter: parent.verticalCenter }
                text: block.row.chip.text || ""
                tone: block.row.chip.tone || "neutral"
            }
            HoverHandler { id: hover; cursorShape: block.row.url !== "" ? Qt.PointingHandCursor : Qt.ArrowCursor }
            TapHandler { onTapped: link.clicked() }
        }
    }

    Component {
        id: noteRow
        QQC2.Label {
            objectName: "inboxNote"
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            text: block.row.text
            color: block.quiet
            font: Kirigami.Theme.smallFont
        }
    }
}

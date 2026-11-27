import QtQuick
import QtQuick.Controls

Bench {
    id: root
    scenario: "editor"
    defaultFrames: 600

    readonly property string typed: "hello world "
    readonly property string tail: "  The quick brown fox jumps over the lazy dog. Pack my box with five dozen liquor jugs."

    function makeText() {
        const lines = new Array(100000);
        for (let i = 0; i < 100000; i++)
            lines[i] = String(i + 1).padStart(6, "0") + tail;
        return lines.join("\n");
    }

    ScrollView {
        id: scroll
        anchors.fill: parent

        TextArea {
            id: area
            text: root.makeText()
            wrapMode: TextEdit.NoWrap
            textFormat: TextEdit.PlainText
            font.family: "monospace"
            font.pixelSize: 13
            color: "#d8dbe0"
            selectionColor: "#4a8cff"
            background: Rectangle {
                color: "#1d1f23"
            }
            focus: true

            Component.onCompleted: {
                // All lines have the same length: put the caret at the
                // start of line 50,000 and scroll it into view.
                const lineLen = 6 + root.tail.length + 1;
                cursorPosition = 49999 * lineLen;
                forceActiveFocus();
                const f = scroll.contentItem;
                f.contentY = Math.max(0, cursorRectangle.y - scroll.height / 2);
            }
        }
    }

    onStep: k => {
        const ch = k % 40 === 39 ? "\n" : root.typed[k % 12];
        area.insert(area.cursorPosition, ch);
    }
}

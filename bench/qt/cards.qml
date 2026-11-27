import QtQuick
import QtQuick.Effects

Bench {
    id: root
    scenario: "cards"
    defaultFrames: 600

    readonly property real halfW: (1280 - 120) / 2
    readonly property real halfH: (800 - 64) / 2

    function cardX(i, t) {
        return halfW + halfW * Math.sin(t * (0.5 + (i % 7) * 0.1) + i);
    }
    function cardY(i, t) {
        return halfH + halfH * Math.cos(t * (0.4 + (i % 5) * 0.1) + i * 1.3);
    }

    Repeater {
        id: cards
        model: 500

        // Moved by a Translate transform, so no layout runs.
        delegate: Item {
            id: card
            required property int index
            property alias move: move
            width: 120
            height: 64
            transform: Translate {
                id: move
                x: root.cardX(card.index, 0)
                y: root.cardY(card.index, 0)
            }

            // A shader-drawn shadow for rounded rectangles (no
            // offscreen blur pass, unlike MultiEffect).
            RectangularShadow {
                anchors.fill: body
                offset.x: 0
                offset.y: 4
                blur: 12
                radius: 8
                color: Qt.rgba(0, 0, 0, 0.4)
            }
            Rectangle {
                id: body
                anchors.fill: parent
                radius: 8
                color: Qt.hsla(((card.index * 37) % 360) / 360, 0.55, 0.45, 1)
            }
            Text {
                anchors.centerIn: parent
                text: "Card " + card.index
                color: "white"
                font.pixelSize: 13
            }
        }
    }

    onStep: k => {
        const t = k / 60;
        for (let i = 0; i < 500; i++) {
            const m = cards.itemAt(i).move;
            m.x = root.cardX(i, t);
            m.y = root.cardY(i, t);
        }
    }
}

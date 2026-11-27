import QtQuick
import QtQuick.Controls

Bench {
    id: root
    scenario: "list"
    defaultFrames: 600

    readonly property var statuses: ["Open", "Closed", "Pending", "Review"]

    function hash(i) {
        return Math.imul(i, 2654435761) >>> 0;
    }

    Text {
        id: title
        x: 16
        y: 12
        text: "10,000 rows"
        color: "#d8dbe0"
        font.pixelSize: 20
        font.bold: true
    }

    ListView {
        id: list
        anchors.top: title.bottom
        anchors.topMargin: 12
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        clip: true
        model: 10000
        reuseItems: true
        boundsBehavior: Flickable.StopAtBounds
        ScrollBar.vertical: ScrollBar {}

        delegate: Rectangle {
            id: row
            required property int index
            readonly property double h: root.hash(index)
            width: ListView.view.width
            height: 24
            color: index % 2 === 1 ? "#26282d" : "transparent"

            Row {
                x: 16
                anchors.verticalCenter: parent.verticalCenter
                Text {
                    width: 60
                    text: String(row.index + 1).padStart(5, "0")
                    color: "#d8dbe0"
                    font.pixelSize: 13
                }
                Text {
                    width: 200
                    text: "Item " + (row.index + 1)
                    color: "#d8dbe0"
                    font.pixelSize: 13
                }
                Text {
                    width: 100
                    text: ((row.h % 100000) / 100).toFixed(2)
                    color: "#d8dbe0"
                    font.pixelSize: 13
                }
                Text {
                    text: root.statuses[row.h % 4]
                    color: "#d8dbe0"
                    font.pixelSize: 13
                }
            }
        }
    }

    onStep: k => list.contentY = list.originY + k * 40
}

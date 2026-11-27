import QtQuick
import QtQuick.Controls

Bench {
    id: root
    scenario: "hello"
    defaultFrames: 300

    property int count: 0

    Column {
        x: 24
        y: 24
        spacing: 12
        Text {
            text: "Hello, world"
            color: "#d8dbe0"
            font.pixelSize: 24
            font.bold: true
        }
        Button {
            text: "Click me"
            onClicked: root.count++
        }
        Text {
            text: "Clicked " + root.count + " times"
            color: "#d8dbe0"
            font.pixelSize: 13
        }
    }

    onStep: k => root.count = k
}

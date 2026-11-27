import QtQuick
import QtQuick.Controls

Bench {
    id: root
    scenario: "app"
    defaultFrames: 300

    property int selectedRow: -1

    menuBar: MenuBar {
        Menu { title: "File" }
        Menu { title: "Edit" }
        Menu { title: "View" }
        Menu { title: "Object" }
        Menu { title: "Window" }
        Menu { title: "Help" }
    }

    header: ToolBar {
        Row {
            x: 4
            anchors.verticalCenter: parent.verticalCenter
            spacing: 2
            Repeater {
                model: 24
                delegate: ToolButton {
                    required property int index
                    width: 28
                    height: 28
                    text: "T" + (index + 1)
                    font.pixelSize: 11
                    padding: 0
                }
            }
        }
    }

    footer: ToolBar {
        height: 24
        Row {
            x: 8
            anchors.verticalCenter: parent.verticalCenter
            spacing: 24
            Text { text: "Ready"; color: "#d8dbe0"; font.pixelSize: 13 }
            Text { text: "300 nodes"; color: "#d8dbe0"; font.pixelSize: 13 }
            Text { text: "100 properties"; color: "#d8dbe0"; font.pixelSize: 13 }
        }
    }

    // Left panel: 300 tree rows, all real (not virtual).
    Rectangle {
        id: left
        width: 260
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        color: "#26282d"

        ScrollView {
            anchors.fill: parent
            clip: true
            Column {
                width: 260
                Repeater {
                    id: tree
                    model: 300
                    delegate: Rectangle {
                        id: node
                        required property int index
                        property bool selected: false
                        width: 260
                        height: 22
                        color: selected ? "#4a8cff" : "transparent"
                        Text {
                            x: 8 + (node.index % 4) * 16
                            anchors.verticalCenter: parent.verticalCenter
                            text: "Node " + node.index
                            color: "#d8dbe0"
                            font.pixelSize: 13
                        }
                    }
                }
            }
        }
    }

    Rectangle {
        anchors.left: left.right
        width: 1
        height: parent.height
        color: "#3a3d44"
    }

    // Center: tabs and a 2 x 2 grid of views.
    Item {
        id: center
        anchors.left: left.right
        anchors.right: right.left
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        anchors.leftMargin: 1
        anchors.rightMargin: 1

        TabBar {
            id: tabs
            width: parent.width
            TabButton { text: "Scene" }
            TabButton { text: "Graph" }
            TabButton { text: "Script" }
            TabButton { text: "Render" }
        }

        Grid {
            id: views
            anchors.top: tabs.bottom
            anchors.bottom: parent.bottom
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.margins: 8
            columns: 2
            spacing: 8
            Repeater {
                model: 4
                delegate: Rectangle {
                    required property int index
                    width: (views.width - views.spacing) / 2
                    height: (views.height - views.spacing) / 2
                    color: "#16181b"
                    border.color: "#3a3d44"
                    Text {
                        x: 8
                        y: 6
                        text: "View " + (parent.index + 1)
                        color: "#d8dbe0"
                        font.pixelSize: 13
                    }
                }
            }
        }
    }

    Rectangle {
        anchors.right: right.left
        width: 1
        height: parent.height
        color: "#3a3d44"
    }

    // Right panel: 100 property rows.
    Rectangle {
        id: right
        width: 300
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        color: "#26282d"

        ScrollView {
            anchors.fill: parent
            clip: true
            Column {
                width: 300
                spacing: 2
                Repeater {
                    id: props
                    model: 100
                    delegate: Row {
                        id: prop
                        required property int index
                        property alias field: field
                        x: 8
                        spacing: 8
                        Text {
                            width: 100
                            height: 24
                            verticalAlignment: Text.AlignVCenter
                            text: "Property " + prop.index
                            color: "#d8dbe0"
                            font.pixelSize: 13
                        }
                        TextField {
                            id: field
                            width: 170
                            height: 24
                            topPadding: 2
                            bottomPadding: 2
                            text: (prop.index * 1.5).toFixed(1)
                            font.pixelSize: 13
                        }
                    }
                }
            }
        }
    }

    onStep: k => {
        if (root.selectedRow >= 0)
            tree.itemAt(root.selectedRow).selected = false;
        root.selectedRow = k % 300;
        tree.itemAt(root.selectedRow).selected = true;
        props.itemAt(k % 100).field.text = String(k);
    }
}

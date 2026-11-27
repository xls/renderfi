import QtQuick
import QtQuick.Shapes

Bench {
    id: root
    scenario: "dashboard"
    defaultFrames: 600

    readonly property int samples: 200
    // The next sample number. Samples next-200 .. next-1 are shown.
    property int next: samples
    // Version counter: charts and tiles redraw when it changes.
    property int version: 0
    // values[s] holds the last 200 samples of series s, oldest first.
    property var values: makeStart()

    function sample(s, n) {
        return 50 + 30 * Math.sin(0.05 * n * (s + 1)) + 10 * Math.sin(0.31 * n + s);
    }

    function makeStart() {
        const v = [];
        for (let s = 0; s < 4; s++) {
            const a = [];
            for (let n = 0; n < samples; n++)
                a.push(sample(s, n));
            v.push(a);
        }
        return v;
    }

    Row {
        id: tiles
        x: 16
        y: 16
        spacing: 16
        Repeater {
            model: 4
            delegate: Rectangle {
                id: tile
                required property int index
                width: (1280 - 16 * 5) / 4
                height: 72
                radius: 6
                color: "#26282d"
                border.color: "#3a3d44"
                Column {
                    x: 12
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 4
                    Text {
                        text: "Series " + (tile.index + 1)
                        color: "#d8dbe0"
                        font.pixelSize: 13
                    }
                    Text {
                        text: (root.version, root.values[tile.index][root.samples - 1].toFixed(1))
                        color: "#d8dbe0"
                        font.pixelSize: 24
                    }
                }
            }
        }
    }

    Grid {
        id: charts
        x: 16
        anchors.top: tiles.bottom
        anchors.topMargin: 16
        columns: 2
        spacing: 16
        readonly property real cw: (1280 - 16 * 3) / 2
        readonly property real ch: (800 - tiles.height - 16 * 4) / 2

        Repeater {
            model: 4
            delegate: Rectangle {
                id: chart
                required property int index
                width: charts.cw
                height: charts.ch
                radius: 6
                color: "#26282d"
                border.color: "#3a3d44"

                // Grid lines at 25, 50 and 75.
                Repeater {
                    model: 3
                    delegate: Rectangle {
                        required property int index
                        x: 1
                        width: chart.width - 2
                        height: 1
                        y: Math.round(chart.height * (1 - (index + 1) * 0.25))
                        color: "#3a3d44"
                    }
                }

                Shape {
                    anchors.fill: parent
                    ShapePath {
                        strokeColor: "#4a8cff"
                        strokeWidth: 2
                        fillColor: "transparent"
                        joinStyle: ShapePath.RoundJoin
                        PathPolyline {
                            path: {
                                root.version;
                                const v = root.values[chart.index];
                                const w = chart.width, h = chart.height;
                                const dx = w / (root.samples - 1);
                                const pts = new Array(v.length);
                                for (let i = 0; i < v.length; i++)
                                    pts[i] = Qt.point(i * dx, h - v[i] / 100 * h);
                                return pts;
                            }
                        }
                    }
                }
            }
        }
    }

    // Add sample 200+k to every series; the oldest drops off.
    onStep: k => {
        const n = root.next;
        for (let s = 0; s < 4; s++) {
            const a = root.values[s];
            a.shift();
            a.push(root.sample(s, n));
        }
        root.next = n + 1;
        root.version++;
    }
}

import QtQuick
import QtQuick.Controls

Bench {
    id: root
    scenario: "form"
    defaultFrames: 600

    readonly property var initialValues: ["Alice", "a@b.co", "42", "abcd", "short"]
    readonly property var invalidValues: ["", "nope", "500", "ab", "this is far too long"]
    readonly property var errorTexts: ["Required", "Invalid email", "0 to 120",
                                       "At least 3 characters", "At most 10 characters"]
    property int invalidCount: 0

    // Returns the error text, or "" when the value is valid.
    function validate(rule, s) {
        let ok;
        switch (rule) {
        case 0:
            ok = s.length > 0;
            break;
        case 1: {
            const at = s.indexOf("@");
            ok = at >= 0 && s.indexOf(".", at + 1) > at;
            break;
        }
        case 2:
            ok = /^[0-9]+$/.test(s) && parseInt(s, 10) <= 120;
            break;
        case 3:
            ok = s.length >= 3;
            break;
        default:
            ok = s.length <= 10;
        }
        return ok ? "" : errorTexts[rule];
    }

    Text {
        id: title
        x: 16
        y: 12
        text: "Form"
        color: "#d8dbe0"
        font.pixelSize: 20
        font.bold: true
    }

    Grid {
        id: grid
        x: 16
        anchors.top: title.bottom
        anchors.topMargin: 12
        rows: 25
        flow: Grid.TopToBottom
        rowSpacing: 3
        columnSpacing: 32

        Repeater {
            id: fields
            model: 50

            delegate: Row {
                id: fieldRow
                required property int index
                readonly property int rule: index % 5
                property alias input: input
                property string error: ""
                spacing: 8

                Text {
                    width: 90
                    height: 24
                    verticalAlignment: Text.AlignVCenter
                    text: "Field " + (fieldRow.index + 1)
                    color: "#d8dbe0"
                    font.pixelSize: 13
                }
                TextField {
                    id: input
                    width: 200
                    height: 24
                    topPadding: 2
                    bottomPadding: 2
                    text: root.initialValues[fieldRow.rule]
                    color: "#d8dbe0"
                    font.pixelSize: 13
                    background: Rectangle {
                        color: "#26282d"
                        radius: 3
                        border.width: 1
                        border.color: fieldRow.error === "" ? "#3a3d44" : "#e5534b"
                    }
                    // The change handler: validate this field and update
                    // the count of invalid fields (the Submit button).
                    onTextChanged: {
                        const was = fieldRow.error !== "";
                        fieldRow.error = root.validate(fieldRow.rule, text);
                        const now = fieldRow.error !== "";
                        if (was !== now)
                            root.invalidCount += now ? 1 : -1;
                    }
                }
                Text {
                    width: 150
                    height: 24
                    verticalAlignment: Text.AlignVCenter
                    text: fieldRow.error
                    color: "#e5534b"
                    font.pixelSize: 13
                }
            }
        }
    }

    Button {
        x: 16
        anchors.top: grid.bottom
        anchors.topMargin: 12
        text: "Submit"
        enabled: root.invalidCount === 0
    }

    onStep: k => {
        const j = k % 50;
        const rule = j % 5;
        fields.itemAt(j).input.text = Math.floor(k / 50) % 2 === 0
                ? root.invalidValues[rule] : root.initialValues[rule];
    }
}

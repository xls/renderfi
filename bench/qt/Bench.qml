// Shared code for every scenario: the window, the arguments (mode,
// frames, vsync), first-frame timing and frame-interval collection.
// A scenario uses Bench as its root and handles onStep(k).
import QtQuick
import QtQuick.Controls

ApplicationWindow {
    id: bench

    // Set by the scenario.
    property string scenario: "hello"
    property int defaultFrames: 300

    // From the command line: qml6 x.qml -- <mode> <frames> <vsync>
    // (QML cannot read environment variables).
    readonly property var benchArgs: {
        const a = Qt.application.arguments;
        const i = a.indexOf("--");
        return i < 0 ? [] : a.slice(i + 1);
    }
    readonly property string mode: benchArgs.length > 0 ? benchArgs[0] : "script"
    readonly property int frames: benchArgs.length > 1 && parseInt(benchArgs[1]) > 0
                                  ? parseInt(benchArgs[1]) : defaultFrames
    readonly property bool vsync: benchArgs.length > 2 ? benchArgs[2] === "1" : false
    // Optional 4th argument; the harness usually kills the app first.
    readonly property int idleSeconds: benchArgs.length > 3 && parseInt(benchArgs[3]) > 0
                                       ? parseInt(benchArgs[3]) : 15

    // Frame k applies step k.
    signal step(int k)

    width: 1280
    height: 800
    minimumWidth: 1280
    maximumWidth: 1280
    minimumHeight: 800
    maximumHeight: 800
    visible: true
    title: "bench " + scenario
    color: "#1d1f23"
    font.pixelSize: 13
    palette.window: "#1d1f23"
    palette.windowText: "#d8dbe0"
    palette.text: "#d8dbe0"
    palette.base: "#26282d"
    palette.button: "#26282d"
    palette.buttonText: "#d8dbe0"
    palette.highlight: "#4a8cff"

    property bool firstFrameSeen: false
    property bool swapDriven: false
    property int frameIndex: 0
    property var intervals: []
    property double scriptStart: 0
    property double lastSwap: 0

    onFrameSwapped: {
        if (firstFrameSeen)
            return;
        firstFrameSeen = true;
        console.log("RFBENCH first_frame " + Date.now());
        if (mode === "start")
            Qt.quit();
        else if (mode === "idle")
            idleTimer.start();
        else
            scriptDelay.start();
    }

    // One script tick. "ms" is the time since the last tick, that is
    // the frame that showed step k-1. Tick k applies step k; the tick
    // after the last step only records and quits.
    function tick(ms) {
        const k = frameIndex;
        if (k === 0)
            scriptStart = Date.now();
        else
            intervals.push(ms);
        if (k < frames) {
            step(k);
            frameIndex = k + 1;
            return true;
        }
        console.log("RFBENCH frames " + intervals.length + " " + intervals.join(" "));
        console.log("RFBENCH done");
        console.log("bench wall_ms " + (Date.now() - scriptStart) + " for " + frames + " frames");
        Qt.quit();
        return false;
    }

    // Vsync off: the render thread has taken the scene for frame k-1
    // (afterSynchronizing). Apply step k now, while that frame renders,
    // and ask for frame k. The render loop starts it as soon as frame
    // k-1 was swapped. One tick per frame, as fast as Qt can go.
    // Date.now() has only whole milliseconds.
    onAfterSynchronizing: if (swapDriven) swapTick()

    function swapTick() {
        const now = Date.now();
        const more = tick(now - lastSwap);
        lastSwap = now;
        if (more)
            update();
        else
            swapDriven = false;
    }

    Timer {
        id: idleTimer
        interval: bench.idleSeconds * 1000
        onTriggered: Qt.quit()
    }

    Timer {
        id: scriptDelay
        interval: 500
        onTriggered: {
            if (bench.vsync) {
                driver.running = true;
            } else {
                bench.swapDriven = true;
                bench.swapTick();
            }
        }
    }

    // Vsync on: the frame callback of Qt Quick. frameTime is the real
    // time between two frames, in seconds, with sub-millisecond detail.
    FrameAnimation {
        id: driver
        running: false
        onTriggered: {
            if (!bench.tick((frameTime * 1000).toFixed(3)))
                running = false;
        }
    }
}

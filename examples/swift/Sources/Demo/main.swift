// renderfi from Swift: a real window with markup and CSS, widgets (a button
// that updates a text, a slider), tree reads, and Swift objects kept as
// node user data and released by the destroy callback.
//
// Run: scripts/build_swift_example.sh (on a Mac: cd examples/swift && swift run).
// RF_AUTOCLOSE_MS=2000 closes the window after two seconds.
import Foundation
import RenderFi

/// The object Swift keeps for a node (what a script host's wrapper would be).
final class Row {
    let title: String
    init(_ title: String) { self.title = title }
    deinit { print("released the Row of \(title)") }
}

let markup = """
<box style='flex-direction: column; gap: 10; padding: 20; background-color: #1d1f23; color: #d8dbe0'>
  <text id='title' style='font-size: 20' text='Hello from Swift'/>
  <box id='list' style='flex-direction: column; gap: 4'/>
  <button on-click='add' style='align-self: flex-start; padding: 6 14'><text text='Add one'/></button>
  <text id='count' text='Clicked 0 times'/>
  <slider id='volume' max='100' value='25' on-change='volume' style='width: 240'/>
  <text id='level' text='Volume 25'/>
</box>
"""

do {
    // the app first: on macOS it must be made on the main thread (this one)
    let app = try App(name: "Swift demo", id: "org.renderfi.swift-demo")
    let ui = try Context()
    try ui.enableWidgets() // <button>, <slider>, <select>, <tree-view>, ...
    try ui.setRoot(try ui.loadMarkup(markup))

    // Swift objects as user data: retained here, released when their node is destroyed
    try ui.setNodesDestroyedCallback { nodes, count in
        guard let nodes = nodes else { return }
        for i in 0..<Int(count) {
            if let data = nodes[i].userData {
                Unmanaged<Row>.fromOpaque(data).release()
            }
        }
    }
    let list = try ui.getNodeById("list")
    for title in ["one", "two", "three"] {
        // one call makes the node with its parent and text (RfNodeCreateInfo also has id, classes, CSS and properties)
        let node = try "text".withCString { type in
            try title.withCString { text in
                var ci = RfNodeCreateInfo() // createNode sets sType
                ci.typeName = type
                ci.typeNameLength = 4
                ci.parent = list.handle
                ci.text = text
                ci.textLength = title.utf8.count
                return try ui.createNode(ci)
            }
        }
        try node.setUserData(Unmanaged.passRetained(Row(title)).toOpaque())
    }

    // read the tree back
    try ui.update(480, 360)
    for node in try ui.querySelectorAll("#list > text") { // the whole tree; node.querySelectorAll: below a node
        let row = try node.userData().map { Unmanaged<Row>.fromOpaque($0).takeUnretainedValue() }
        print("\(try node.text()) at y \(try node.box()?.borderBox.y ?? 0), row object: \(row?.title ?? "none")")
    }

    // a picture without a window: the struct's init takes keyword arguments
    // with defaults, sets sType, and copies the path for the call
    try ui.renderToImage(RenderToImageInfo(path: "out/swift_demo.png", width: 480, height: 360))
    let jpeg = try ui.renderToImage(RenderToImageInfo(format: .jpeg, quality: 85, width: 480, height: 360))
    print("wrote out/swift_demo.png and a JPEG of \(jpeg.count) bytes in memory")

    let window = try app.window(ui, title: "renderfi from Swift", width: 480, height: 360)
    print("window open, drawn by the \(try window.getState().gpu != 0 ? "GPU" : "CPU")")

    var clicks = 0
    let value = ui.atom("value")
    // once per turn of the loop; the thread sleeps while nothing changes
    try app.run {
        do {
            while true {
                guard let action = try ui.nextAction() else { break } // no more actions (RF_EMPTY)
                switch action.nameText {
                case "add":
                    clicks += 1
                    try ui.getNodeById("count").set("text", "Clicked \(clicks) times")
                case "volume":
                    let v = try ui.node(action.node).get(value) // a Node with its context, from the handle
                    try ui.getNodeById("level").set("text", "Volume \(Int(v.number.0))")
                default:
                    break
                }
            }
            while let e = try app.nextEvent() {
                if e.type == RF_APP_EVENT_RESIZED { print("window: \(e.width)x\(e.height) at scale \(e.scale)") }
            }
        } catch {
            print("error: \(error)")
            return false
        }
        return true // false would end the loop
    }
    // the window closed: the list goes, the destroy callback releases the Row objects
    try list.destroy()
    try ui.update(480, 360)
    _ = window
} catch {
    print("error: \(error)")
    exit(1)
}

// renderfi from Swift: markup and CSS, a click and its action, tree reads,
// and Swift objects kept as node user data and released by the destroy
// callback. Run: scripts/build_swift_example.sh
import Foundation
import RenderFi

/// The object Swift keeps for a node (what a script host's wrapper would be).
final class Row {
    let title: String
    init(_ title: String) { self.title = title }
    deinit { print("released the Row of \(title)") }
}

let markup = """
<box style='flex-direction: column; gap: 8; padding: 16; background-color: #1d1f23; color: #d8dbe0'>
  <text id='title' text='Hello from Swift'/>
  <box id='list' style='flex-direction: column; gap: 4'/>
  <box id='ok' class='btn' on-click='ok'><text text='OK'/></box>
</box>
"""

do {
    let ui = try Context(workerThreads: 1)
    let root = try ui.loadMarkup(markup)
    try ui.setRoot(root)
    try ui.setStylesheet("theme", ".btn { align-self: flex-start; padding: 6 14; border-radius: 4; background-color: #383b42 }")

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
        let node = try ui.createNode(ui.atom("text"))
        try ui.set(node, "text", title)
        try ui.appendChild(list, node)
        try ui.setNodeUserData(node, Unmanaged.passRetained(Row(title)).toOpaque())
    }
    try ui.update(480, 300)

    // read the tree back
    for node in try ui.querySelectorAll(Node.null, "#list > text") {
        let box = try ui.getNodeBox(node)
        let row = try ui.getNodeUserData(node).map { Unmanaged<Row>.fromOpaque($0).takeUnretainedValue() }
        let text = try ui.getText(node)
        print("\(text) at y \(box.borderBox.y), row object: \(row?.title ?? "none")")
    }
    let children = try ui.getChildCount(list)
    print("the list has \(children) children")

    // click OK like a user, then read the actions
    let ok = try ui.getNodeBox(try ui.getNodeById("ok")).borderBox
    var e = RfInputEvent()
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT
    e.x = ok.x + ok.width / 2
    e.y = ok.y + ok.height / 2
    for type in [RF_INPUT_POINTER_MOVE, RF_INPUT_POINTER_DOWN, RF_INPUT_POINTER_UP] {
        e.type = type
        try ui.input(e)
    }
    while true {
        let action = try ui.nextAction()
        if action.name == nil { break } // no more actions (RF_EMPTY)
        print("action \(action.nameText)")
    }

    // the list goes: the destroy callback releases the three Row objects at the next update
    try ui.destroyNode(list)
    try ui.update(480, 300)

    let path = "out/swift.png"
    try path.withCString { p in
        var png = RfRenderToPngInfo()
        png.sType = RF_STRUCTURE_TYPE_RENDER_TO_PNG_INFO
        png.path = p
        png.pathLength = path.utf8.count
        png.width = 480
        png.height = 300
        png.scale = 1
        try ui.renderToPng(png)
    }
    print("wrote \(path)")
} catch {
    print("error: \(error)")
    exit(1)
}

//! The agent: it answers the protocol's methods on a [`Ui`].
//!
//! It is the one access path of all tools into an app: the socket server
//! ([`crate::Server`]) calls it for remote clients, and the inspector in
//! the same process calls it directly ([`Agent::call`]). So a tool sees
//! the same thing in both places.
//!
//! Everything runs on the UI thread, between frames. Nothing blocks:
//! input for the app is queued ([`Agent::take_inputs`]) and goes through
//! the app's own input path, and a `Renderfi.waitFor` is checked again in
//! every turn of the loop until it holds or its time is up.

use renderfi::{AccessNode, DeclState, EditChange, Highlight, Input, Key, Modifiers, NodeId, PointerButton, Rect, StyleDecl, StyleRule, StyleTarget, Ui, Value, flags};
use rf_testkit::{Found, Locator, Need};
use rf_util::Json;
use std::time::Duration;
use renderfi::time::Instant;

/// The protocol's version. It grows when a method changes its meaning.
pub const PROTOCOL_VERSION: &str = "0.1";

/// Every method: name, parameters, what it does. `Inspector.getMethods`
/// returns the list, and the guide's reference is checked against it.
pub const METHODS: &[(&str, &str, &str)] = &[
    ("Inspector.attach", "token, or proof", "The first call of a connection: the token of the endpoint file. Returns app, pid, mode, protocolVersion, viewport. On the remote listener it comes after Inspector.pair and has the proof of the pairing code (HMAC-SHA256, hex); the answer then also has serverProof and, after a pairing with the code, session (a session token, masked)."),
    ("Inspector.pair", "clientNonce, sessionId?", "The first call on the remote listener (an app on another device): 16 random bytes as hex. Returns serverNonce, app and protocolVersion. sessionId: use the session token of an earlier pairing in place of the code the app shows. See docs/guide/inspecting.md, Remote devices."),
    ("Inspector.getInfo", "", "App name, pid, mode, protocol version, viewport size and what is in the tree (node count)."),
    ("Inspector.getMethods", "", "This list: name, params and doc of every method."),
    ("DOM.enable", "", "Send DOM.documentUpdated (the tree's structure changed) and DOM.attributesChanged (properties changed) events to this connection."),
    ("DOM.disable", "", "Stop the DOM events."),
    ("DOM.getDocument", "depth?, parts?", "The root node with its children down to depth (default 2; -1 for the whole tree). The parts of native widgets and part hosts are children too, with virtual true and a part id as nodeId (parts false leaves them out)."),
    ("DOM.describeNode", "nodeId, depth?, parts?", "One node (or part: nodeId is a part id): type, attributes, child count, bounds, source position; children down to depth (default 0)."),
    ("DOM.requestChildNodes", "nodeId, depth?, parts?", "The children of a node or part (depth default 1), returned as nodes."),
    ("DOM.querySelector", "selector, nodeId?", "The first node that matches a CSS selector (inside nodeId when given). nodeId 0 when none."),
    ("DOM.querySelectorAll", "selector, nodeId?", "All nodes that match a CSS selector, in tree order."),
    ("DOM.getAttributes", "nodeId", "The properties set on the node that are not styles, as [name, value, name, value...]."),
    ("DOM.setAttributeValue", "nodeId, name, value, thisNode?", "Set a property (an attribute or a style). The value is text, a number or a boolean. A text property that comes from a language key (text with text-key, label with label-key, title, tooltip, placeholder) while a language is active: the key's text in that language changes, for every node with the key (see Language.setTranslation); thisNode true takes the key away from this node and sets the property instead."),
    ("DOM.removeAttribute", "nodeId, name", "Reset a property to its default."),
    ("DOM.getBoxModel", "nodeId", "The content, padding, border and margin boxes on screen as quads of 8 numbers, with width and height."),
    ("DOM.getNodeForLocation", "x, y", "The deepest node or part at a window point (also nodes that take no pointer input). A real node inside a widget with parts wins over the part around it (a dropdown in a timeline row); then nodeId is a part id, with partId and ownerNodeId."),
    ("DOM.getSource", "nodeId", "Where the node came from in markup: file, line, column, byte span, attribute spans. Needs source positions (debug or editor mode)."),
    ("DOM.focus", "nodeId", "Give a node the keyboard focus (nodeId 0 clears it)."),
    ("DOM.scrollIntoViewIfNeeded", "nodeId", "Scroll the containers around a node so that it shows."),
    ("CSS.enable", "", "Send CSS.styleSheetChanged events (stylesheets or live edits changed) to this connection."),
    ("CSS.disable", "", "Stop the CSS events."),
    ("CSS.getStyleSheets", "", "The stylesheets in cascade order: name and rule count."),
    ("CSS.getMatchedStylesForNode", "nodeId", "inlineStyle (the node's own values), matchedCSSRules in cascade order (weakest first) and inherited rules. Every property says if it is overridden, disabled or edited, and where it is in its file."),
    ("CSS.getComputedStyleForNode", "nodeId", "Every style property with its computed value."),
    ("CSS.setProperty", "styleId, name, value, important?", "A live edit: change or add one property of a rule or of a node. Returns editId."),
    ("CSS.toggleProperty", "styleId, name, disabled", "A live edit: switch a property off, or on again (a value edited before is kept)."),
    ("CSS.setStyleText", "styleId, text", "Replace the declarations of a rule or node with CSS text ('color: red; width: 10px'): properties left out are switched off."),
    ("CSS.addRule", "selector", "Add an empty rule as the last one of the cascade. Returns its styleId."),
    ("CSS.getEdits", "", "The live edits: editId, styleId, name, value or disabled."),
    ("CSS.revertEdit", "editId", "Take one live edit back."),
    ("CSS.revertAll", "", "Take all live edits back and remove added rules."),
    ("CSS.exportDiff", "", "The live edits as a CSS diff text with file and line comments."),
    ("Overlay.highlightNode", "nodeId or partId, highlightConfig?", "Mark a node in the app's picture: margin, border, padding and content colors, a label, flex/grid item outlines. highlightConfig: showInfo, showBoxModel, showLayout (all default true)."),
    ("Overlay.hideHighlight", "", "Take the mark away."),
    ("Overlay.setInspectMode", "mode", "'searchForNode': the next pointer moves highlight the node under the pointer and a click picks it (the click does not reach the app); an Overlay.inspectNodeRequested event names it. 'none' ends it."),
    ("Input.dispatchMouseEvent", "type, x, y, button?, modifiers?, deltaX?, deltaY?", "type: mousePressed, mouseReleased, mouseMoved or mouseWheel. button: left, right, middle. modifiers: Alt=1, Ctrl=2, Meta=4, Shift=8. The event goes through the app's own input path."),
    ("Input.dispatchKeyEvent", "type, key?, text?, modifiers?", "type: keyDown, keyUp or char. key: a name such as Enter, Tab, Escape, ArrowLeft, F2, or one character. char sends text."),
    ("Input.insertText", "text", "Type text into the focused text field."),
    ("Page.captureScreenshot", "format?, scale?, clip?, nodeId?", "The UI as a PNG in base64 (data), drawn by the CPU renderer. clip: x, y, width, height; or nodeId for one node. Content of GPU render targets (3D views) is not in it."),
    ("Page.getLayoutMetrics", "", "The viewport size in logical pixels."),
    ("Accessibility.getFullAXTree", "", "The accessibility tree as a flat list of nodes: nodeId (ax), backendDOMNodeId, role, name, value, states, bounds, childIds."),
    ("Accessibility.getPartialAXTree", "nodeId", "The accessibility node of one UI node and the nodes inside it."),
    ("Renderfi.getTypes", "", "All node types: name, base, doc, property count."),
    ("Renderfi.describeType", "name", "One node type with its properties: name, kind, enum values, default, flags, category, doc, declaredBy."),
    ("Renderfi.getProperties", "nodeId", "Reflection of one node: its type, whether it is a native widget, and every property with its value, whether it is set, kind, category and the type that declares it. A text property with a language key while a language is active has keyed: keyProperty, key, language, template (the language's text, null when it lacks the key), file, writable, placeholders and args (the names text-args passes); shadowedBy, shadowKey and shownValue when the language's text is what shows."),
    ("Renderfi.setProperty", "nodeId, name, value, thisNode?", "Set a property through reflection (null resets it). A text property with a language key changes the key's text, like DOM.setAttributeValue."),
    ("Renderfi.snapshot", "nodeId?, all?", "A text snapshot of the UI for AI agents: one line per element with role, name, state and a ref (the node id), indented as a tree. all: also unnamed groups."),
    ("Renderfi.dumpTree", "", "The laid-out node tree as text: type, id, classes, rect and set properties per node."),
    ("Renderfi.getSignals", "nodeId?, prefix?, search?, path?", "The signals (the state by name): path, kind (value, list or computed), value, rows of a list, and readers: who reads the signal (a property of a node with its nodeId, description and expression, a computed signal, a watch). A computed signal has expression, stale, reads (the paths it reads), runs (how often it was computed) and computedAt (the UI time of the last time). It shows why something did or did not update. nodeId: only the signals that node reads. prefix: only paths that start with it. search: only paths that have this text (any case). path: only this signal (a list then has items: its rows as objects with key and fields). The fields of the rows of lists are left out unless prefix, search or path names them."),
    ("Renderfi.dumpSignals", "", "The signals as text: one line per signal with its value, and under it who reads it."),
    ("Signals.getBindings", "nodeId", "The data bindings of a node in the order of its markup. bindings: property, kind (path, two-way, expression, text, style, variable), expression (the text between the braces; a text with bindings is the whole text), value (now), reads (signal paths), writes (the path of a two-way binding), error (its last value could not be used: a type an operator cannot take, a value the property cannot take), file, line, column (with source positions: debug and editor mode). handlers: the on-* handlers that write a signal, with property, expression, reads, writes and place."),
    ("Signals.getReaders", "path", "Who reads a signal: nodes (property readers with nodeId, type, description, property, expression) and others (computed signals, watches)."),
    ("Signals.setValue", "path, value or json", "Write a signal through the normal write path, as one step: its readers follow at once. value: text, a number, a boolean or null; an object writes each field below the path (a record); an array of objects replaces a list (the key of a row is its key or id field, else its index). json: the same as JSON text. The write is named as coming from a tool in the change log. Returns written and undo (the steps Signals.undo can take back)."),
    ("Signals.undo", "", "Take the newest Signals.setValue back: the old values are written again. done false: there was none."),
    ("Signals.enable", "capacity?", "Start the change log: each write of a signal is kept with its time, path, old and new value and source. It keeps the newest capacity writes (default 1000). While it is off a write costs one branch. Returns the log's state: enabled, paused, capacity, next, dropped, count, undo."),
    ("Signals.disable", "", "Stop the change log and forget its writes."),
    ("Signals.pauseLog", "paused?", "Stop recording writes (paused true, the default) and keep what is there, or record again (false)."),
    ("Signals.clearLog", "", "Forget the writes in the change log."),
    ("Signals.getLog", "since?, path?, limit?", "The writes in the change log with a seq of since or more, oldest first: seq, time (the UI time), path, old and new (a list has list: what changed in its rows), and source: kind (code, c-api, thread, handler, two-way, tool, renderfi), and for a handler nodeId, description, expression, property and its file, line and column; for a two-way binding nodeId and property. path: only that signal and the paths below it. limit: the newest ones (default 500). Also the log's state as Signals.enable returns it."),
    ("Overlay.highlightNodes", "nodeIds", "Mark these nodes in the app's picture with a green outline, beside the highlight of Overlay.highlightNode: the readers of a signal. An empty list takes the marks away."),
    ("Renderfi.getBlockedActions", "", "The actions that sandboxed documents sent and their policies dropped (the latest 256 the app did not take yet): document (the container's node id), nodeId, name, event, reason."),
    ("Renderfi.find", "<locator> or x, y", "Elements by selector, role (with name or nameContains), text, textContains, id or nodeId; filters hasText, visible, enabled; nth. Returns nodes with nodeId, role, name, bounds, visible, enabled. A selector with >> finds parts: 'timeline >> key[time=12]' (nodeId is then a part id, with partId, kind and heldNodeIds: the real nodes the part holds). With x and y: the deepest node or part at that point, as DOM.getNodeForLocation picks it."),
    ("Renderfi.click", "<locator> or x, y; button?, count?, modifiers?", "Click an element as a user would: it is scrolled into view, and the call fails when it is hidden, disabled or covered. count 2 is a double click. A selector with >> or a partId clicks the middle of a part."),
    ("Renderfi.hover", "<locator> or x, y", "Move the pointer over an element."),
    ("Renderfi.type", "text, <locator>?", "Type text: with a locator the element is clicked first (a text field takes the focus)."),
    ("Renderfi.press", "key", "Press and release a key with modifiers: 'Ctrl+S', 'Shift+Tab', 'Enter'."),
    ("Renderfi.scroll", "<locator> or x, y; deltaX?, deltaY?", "Turn the wheel over an element or a point."),
    ("Renderfi.getParts", "nodeId or partId", "The parts inside a native widget or a part host (the timeline): kind, id, label, bounds, states, properties (name, value, type, editable, choices), vars (CSS variables with value and styleId) and children. A part's id is the node id and its path: 4294967338/row:12/cell:3. pending true: a part host has not given its parts yet."),
    ("Renderfi.setPartProperty", "partId, name, value", "Change an editable property of a part through its widget (a keyframe's time, a cell's value). The value is brought to the property's type. queued true: a part host makes the change at its next frame. Undo goes through the app as for a change by the user."),
    ("Renderfi.waitFor", "<locator>, state?, timeout?", "Wait until an element is visible (default), hidden, attached or detached. timeout in milliseconds (default 5000). The app keeps running while it waits."),
    ("Editor.enable", "", "Start the layout editor: the app goes into editor mode, and the pointer in its window selects, resizes and moves elements instead of using them. Returns the state."),
    ("Editor.disable", "", "End editing with the pointer: the app is used as before, in the mode it had. Changes and undo steps stay."),
    ("Editor.getState", "", "enabled, mode, selection (node ids), undo and redo (the labels of the next steps), dirty (there are unsaved changes), notes, inserting."),
    ("Editor.select", "nodeIds", "Select these nodes (an empty list: nothing)."),
    ("Editor.getPalette", "", "What can be inserted, from the type registry: name, group (Components, Elements, Widgets), doc, markup, and the type's own properties with kind, values, default and doc."),
    ("Editor.getSource", "nodeId", "The element of a node as its file has it now, with all unsaved changes: file, path, writable, markup, attributes as [name, value...]. editable false: the node was made in code (editableNodeId is the element around it)."),
    ("Editor.getHandles", "nodeId?", "The handles of a node (default: the selected one) where they are drawn: kind (size, width, height, padding, margin, gap), side, rect, and the point x, y to press."),
    ("Editor.setStyle", "nodeId, name, value?", "Set one property in the element's style attribute, in the UI and in the markup (no value: take it away)."),
    ("Editor.beginInsert", "markup", "The next click in the app puts this markup there: before or after the element under the pointer, or into a container."),
    ("Editor.cancel", "", "End Editor.beginInsert without inserting."),
    ("Editor.duplicate", "", "A copy of each selected element right after it. Returns nodeIds."),
    ("Editor.diff", "", "What Editor.save would write: files (file, path, writable, new, diff in the unified form), notes (changes that have no file to go to) and text (all diffs)."),
    ("Editor.save", "file?", "Write every changed markup, CSS and language file that can be written; stylesheets load again by hot reload. file: the CSS file new rules go to. Returns saved and skipped (file, reason): files of a bundle or text in code are skipped."),
    ("Editor.export", "file, path", "Write one file as the editor has it now to a path on disk: for markup that cannot be saved where it came from."),
    ("Editor.revert", "", "Take back every change since the last save."),
    ("Editor.undo", "", "Take the newest editor step back. done false: there was none."),
    ("Editor.redo", "", "Do the step again that was undone last."),
    ("Editor.saveAsComponent", "nodeId, name, props?, file?", "Make a markup component from an element: a new file with <component name>, a <link> to it in the page, and an instance in the element's place. props: the attributes that stay settable per instance. Returns nodeId (the instance) and file."),
    ("DOM.moveTo", "nodeId or nodeIds, targetNodeId, insertBeforeNodeId?", "Move elements into the target, before one of its children or to the end, in the UI and in the markup. The node ids stay. Returns nodeId and nodeIds."),
    ("DOM.copyTo", "nodeId or nodeIds, targetNodeId, insertBeforeNodeId?", "Like DOM.moveTo, but copies go there. Returns the copies' nodeId and nodeIds."),
    ("DOM.removeNode", "nodeId or nodeIds", "Delete elements from the UI and from the markup."),
    ("DOM.insertMarkup", "targetNodeId, insertBeforeNodeId?, markup", "Add one new element (markup text) to the target, indented like the elements beside it. Returns nodeId."),
    ("DOM.wrapNodes", "nodeId or nodeIds, container?", "Put elements that follow each other into a new container: row, column (default), grid, or an element type's name. Returns the container's nodeId."),
    ("DOM.unwrapNode", "nodeId", "Put what is inside an element in its place and take the element away. Returns nodeIds."),
    ("Language.getLanguages", "", "The languages the app knows: code, file (the asset file it came from; null when the app gave it in code), writable (Editor.save can write it), keys (how many), active; and the active code."),
    ("Language.getTable", "code?, search?, nodeId?", "Every key of every language side by side: key, values (code -> text; only code's when given), missing (the languages without the key), used (how many nodes use it), placeholders. search: in keys and texts. nodeId: only the keys the node and the nodes inside it use."),
    ("Language.setTranslation", "key, text, code?", "Give a key a text in a language (default: the active one). Every node with the key shows it at once. In editor mode it is an undo step of the layout editor and Editor.save writes it to the language file (only that line; a new key goes beside the keys like it). Returns code, key, file, writable, writeBack, and warning when the text drops a {placeholder} that the markup passes."),
    ("Language.getKeyUsage", "key", "The nodes that use a key: nodeId, property (text-key, label-key...) and description."),
    ("Language.setLanguage", "code", "Show another loaded language (null: none, every node shows its own text). Returns what Language.getLanguages returns."),
    ("Memory.getUsage", "text?", "Where the app's memory goes now: total, entries (category such as nodes/tree or gpu/vulkan/images, bytes, count), heap (live, blocks, allocs) when the app counts its allocations, rows with the peak of each category and its change since the first call, and leakHints (categories that only grew in the last idle samples: samples, bytes, count). text true adds a summary as text."),
    ("Memory.snapshot", "details?", "Take a snapshot: the usage with details (nodes by type, images by name, widgets by type). Returns snapshotId, time, total and the number of details; details true adds the whole snapshot. The latest 16 are kept."),
    ("Memory.getSnapshots", "", "The snapshots kept: snapshotId, time, total, details."),
    ("Memory.diff", "from?, to?, limit?", "What changed from snapshot from (default: the latest) to snapshot to (default: now): changes (category, key, bytesBefore, bytesAfter, bytes, countBefore, countAfter, count), the largest growth first, at most limit (default 100); total is the change of all categories."),
    ("Inspector.getVersions", "", "What changed, as numbers that grow (tree, props, style, pick, edit, parts, log, signals), with root, picked (nodeId, 0 for none), pickedPart, pickMode and editing: a remote tool asks this to know when to ask again."),
    ("Renderfi.getAncestors", "nodeId", "The node and the nodes above it up to the root: nodes (nodeId, and partId when a part of a native widget holds the node), attached (false: the node is out of the tree)."),
    ("Page.captureFrame", "scale?, since?", "The UI as pixels for a remote tool: the box that changed since the frame 'since' (the frame number of an earlier answer), or unchanged true (then nothing is drawn). Returns frame, width, height, x, y, w, h, full, encoding (runs) and data (base64). scale: 0.05 to 4 (default 1)."),
    ("Profiler.enable", "interval?, zones?, minZoneMicros?, buffer?", "Send the app's trace records (rf-trace) to this connection as Profiler.data events, at most one per interval (milliseconds, default 100). zones false: frames, counters and events only. minZoneMicros: leave out shorter zones below the top level. buffer: the most bytes of packets that wait on the app's side while the connection is slow (default 4 MiB; then the oldest go). Tracing is on while a connection is subscribed. Returns the settings in use."),
    ("Profiler.disable", "", "Stop the Profiler.data events of this connection. Tracing goes off when nobody else wants it."),
    ("Profiler.getState", "", "tracing (records are made now), subscribers (connections with a stream) and polls (how often the trace was read for them)."),
    ("Profiler.getFrames", "slowest?, limit?", "The last 32 frames that did work (an update or a list change), and what caused each: time, updates, ms (the updates), styleMs, layoutMs, textMs, displayListMs, styled, laidOut, causes (kind: list-change, list-set or signals; path, more, added, removed, moved, index, markup (file:line of the row markup), nodesMade, nodesGone, bindings, ms) and text (the same as lines). slowest true: the slowest first. limit: at most this many (default 32). For finding which markup and which state change made a frame slow."),
    ("Animation.getAnimations", "nodeId?, subtree?, finished?", "The transitions and keyframe animations there are: id, nodeId, description, kind (transition or animation), name, properties, from, to, startTime, delay, duration, easing, curve, iterations (null: infinite), iteration, progress, currentTime, direction, fill, playState (running, paused, finished), source (styleId, selector, sourceURL, line of the rule that gives it), keyframesLine; and the clock: time, playbackRate, paused. nodeId: only that node's (subtree true: and the nodes inside it); finished false: leave finished ones out."),
    ("Animation.getPlaybackState", "", "The animation clock: time, playbackRate, paused."),
    ("Animation.pause", "paused?", "Stop the animation clock (paused true, the default) or let it run again (false). Every transition and animation stands where it is."),
    ("Animation.setPlaybackRate", "playbackRate", "How fast the animation clock runs: 1 is real time, 0.25 four times slower (0.01 to 16)."),
    ("Animation.seek", "time", "Move the animation clock to a time (seconds, as startTime): every animation shows where it is then. For scrubbing."),
    ("Animation.replay", "nodeId?", "Start the transitions and animations of a node (default: all) again from their beginning."),
    ("Log.enable", "", "Keep the app's log lines and send Log.entryAdded events to this connection."),
    ("Log.disable", "", "Stop the Log.entryAdded events."),
    ("Log.getEntries", "since?, level?, text?, limit?", "The kept log lines after the line number 'since': seq, level (error, warn, info, debug), source, text, time, and file, line, column when the text names a place. level: that one and more serious; text: in the text or source; limit: the newest ones. next: the number of the newest line."),
    ("Log.clear", "", "Forget the kept log lines."),
    ("CSS.extractClass", "nodeId, className", "Make the rule .className from the element's style attribute: the element gets the class and loses the attribute. Returns the rule's styleId; Editor.save writes the rule into a stylesheet file."),
];

/// The events: name and when it is sent.
pub const EVENTS: &[(&str, &str)] = &[
    ("DOM.documentUpdated", "A node was made, destroyed or moved (after DOM.enable)."),
    ("DOM.attributesChanged", "A property of some node changed (after DOM.enable)."),
    ("CSS.styleSheetChanged", "A stylesheet or a live edit changed (after CSS.enable)."),
    ("Overlay.inspectNodeRequested", "The user picked a node in inspect mode: nodeId, and partId when the pick was on a part of a widget."),
    ("Log.entryAdded", "A log line (after Log.enable): seq, level, source, text, time, and file, line, column when the text names a place."),
    ("Profiler.data", "New trace records (after Profiler.enable): seq, firstName and names (the names that are new, with the id of the first), records, dropped (records the app could not keep for a slow connection) and data (a packet of rf_trace::stream in base64; rf_trace::Collector::feed reads it)."),
];

/// A failed call.
#[derive(Clone, Debug, PartialEq)]
pub struct Error {
    /// -32601: no such method. -32602: bad parameters. -32000: the app could not do it.
    pub code: i32,
    pub message: String,
}

impl Error {
    pub(crate) fn params(message: impl Into<String>) -> Error {
        Error { code: -32602, message: message.into() }
    }

    pub(crate) fn failed(message: impl Into<String>) -> Error {
        Error { code: -32000, message: message.into() }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

type Reply = Result<Json, Error>;

/// What `Renderfi.waitFor` waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitState {
    Visible,
    Hidden,
    Attached,
    Detached,
}

/// A `Renderfi.waitFor` that does not hold yet.
#[derive(Clone, Debug)]
pub struct Wait {
    pub(crate) what: Waiting,
    deadline: Instant,
}

/// What a [`Wait`] waits for.
#[derive(Clone, Debug)]
pub(crate) enum Waiting {
    /// `Renderfi.waitFor`.
    Element { locator: Locator, state: WaitState },
    /// Part hosts that were asked for their parts (parts.rs): the call is
    /// made again when they gave them.
    Parts { method: String, params: Json },
}

/// What a method call came to.
#[derive(Debug)]
pub enum Outcome {
    /// The result.
    Done(Json),
    /// The result, to hand over after the queued input went through the
    /// app ([`Agent::take_inputs`]).
    AfterInput(Json),
    /// Not yet: ask [`Agent::check_wait`] again in the next turns.
    Wait(Wait),
}

/// What the tools watch: each number grows when its part changes. Compare
/// with the values seen last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Versions {
    /// The tree's structure.
    pub tree: u64,
    /// Any property of any node.
    pub props: u64,
    /// The stylesheets and the live edits.
    pub style: u64,
    /// A node was picked in inspect mode ([`Agent::picked`]).
    pub pick: u64,
    /// The layout editor: its selection, its steps, whether it is on.
    pub edit: u64,
    /// A part host gave new parts (`Ui::regions_version`).
    pub parts: u64,
    /// A log line came (the number of the newest one, `logs::version`).
    pub log: u64,
    /// A signal changed (`Ui::signal_version`).
    pub signals: u64,
}

/// The protocol's state for one [`Ui`].
pub struct Agent {
    /// The app's name, as tools show it.
    pub app: String,
    inputs: Vec<Input>,
    /// Inspect (pick) mode is on.
    pick: bool,
    /// The node under the pointer in pick mode.
    hover: Option<NodeId>,
    picked: Option<NodeId>,
    pick_seq: u64,
    /// The release of the click that picked is not the app's.
    swallow_release: bool,
    /// The versions the layout was last brought up to date for.
    fresh: (u64, u64, u64),
    /// The layout editor (edit.rs).
    pub(crate) edit: crate::edit::Editing,
    /// The part picked last, and the one under the pointer in pick mode (part ids).
    picked_part: Option<String>,
    hover_part: Option<String>,
    /// Part hosts this call asked for parts (parts.rs).
    pub(crate) asked: Vec<NodeId>,
    /// The call is made again after a wait for parts: hosts are not asked again.
    pub(crate) reuse_parts: bool,
    /// The real nodes the parts of each node with parts hold, for one call (parts.rs).
    pub(crate) held: rf_util::FastMap<NodeId, std::sync::Arc<rf_util::FastSet<NodeId>>>,
    /// Snapshots and the monitor of the `Memory` domain (memory.rs).
    pub(crate) memory: crate::memory::MemoryState,
    /// The picture last sent to a remote tool (`Page.captureFrame`, frames.rs).
    pub(crate) sent: crate::frames::Sent,
    /// The edits of signals `Signals.undo` takes back: each the writes
    /// that put the old values back (signals.rs).
    pub(crate) signal_undo: Vec<Vec<renderfi::SignalOp>>,
}

/// Reads the parameters of one call.
pub(crate) struct Params<'a>(pub(crate) &'a Json);

impl<'a> Params<'a> {
    pub(crate) fn str(&self, key: &str) -> Result<&'a str, Error> {
        self.0.get(key).as_str().ok_or_else(|| Error::params(format!("the parameter '{key}' (text) is missing")))
    }

    pub(crate) fn opt_str(&self, key: &str) -> Option<&'a str> {
        self.0.get(key).as_str()
    }

    pub(crate) fn num(&self, key: &str) -> Result<f32, Error> {
        self.0.get(key).as_f64().map(|v| v as f32).ok_or_else(|| Error::params(format!("the parameter '{key}' (a number) is missing")))
    }

    pub(crate) fn num_or(&self, key: &str, default: f32) -> f32 {
        self.0.get(key).as_f64().map_or(default, |v| v as f32)
    }

    pub(crate) fn flag(&self, key: &str, default: bool) -> bool {
        self.0.get(key).as_bool().unwrap_or(default)
    }

    /// The node of `nodeId`. It must be alive.
    pub(crate) fn node(&self, ui: &Ui) -> Result<NodeId, Error> {
        self.opt_node(ui)?.ok_or_else(|| Error::params("the parameter 'nodeId' is missing"))
    }

    /// The node of `nodeId` when there is one (0 counts as none).
    pub(crate) fn opt_node(&self, ui: &Ui) -> Result<Option<NodeId>, Error> {
        match self.0.get("nodeId") {
            j if j.as_u64().is_none_or(|id| id == 0) => Ok(None),
            j => self.node_of(ui, j).map(Some),
        }
    }

    /// The node a JSON number names. It must be alive.
    pub(crate) fn node_of(&self, ui: &Ui, j: &Json) -> Result<NodeId, Error> {
        match j.as_u64() {
            Some(id) if ui.context().node(NodeId(id)).is_some() => Ok(NodeId(id)),
            Some(id) => Err(Error::failed(format!("no node with the id {id} (it was destroyed, or the id is from another app)"))),
            None => Err(Error::params("a node id is a whole number")),
        }
    }

    /// CDP's modifier bits: Alt=1, Ctrl=2, Meta=4, Shift=8.
    fn modifiers(&self) -> Modifiers {
        let bits = self.0.get("modifiers").as_i64().unwrap_or(0);
        Modifiers { alt: bits & 1 != 0, ctrl: bits & 2 != 0, logo: bits & 4 != 0, shift: bits & 8 != 0 }
    }

    /// The elements the locator parameters describe: `selector`, `role`,
    /// `text`, `textContains`, `id` or `nodeId`, narrowed by `name`,
    /// `nameContains`, `hasText`, `visible`, `enabled` and `nth`.
    fn locator(&self, ui: &Ui) -> Result<Locator, Error> {
        let mut loc = if let Some(s) = self.opt_str("selector") {
            rf_markup::parse_selectors(s).map_err(|d| Error::params(format!("selector '{s}': {}", d.message)))?;
            rf_testkit::css(s)
        } else if let Some(r) = self.opt_str("role") {
            rf_testkit::role(r)
        } else if let Some(t) = self.opt_str("text") {
            rf_testkit::text(t)
        } else if let Some(t) = self.opt_str("textContains") {
            rf_testkit::text_contains(t)
        } else if let Some(i) = self.opt_str("id") {
            rf_testkit::id(i)
        } else if let Some(n) = self.opt_node(ui)? {
            rf_testkit::node(n)
        } else {
            return Err(Error::params("no element is named: give selector, role, text, textContains, id or nodeId"));
        };
        if let Some(n) = self.opt_str("name") {
            loc = loc.name(n);
        }
        if let Some(n) = self.opt_str("nameContains") {
            loc = loc.name_contains(n);
        }
        if let Some(t) = self.opt_str("hasText") {
            loc = loc.has_text(t);
        }
        if self.flag("visible", false) {
            loc = loc.visible();
        }
        if self.flag("enabled", false) {
            loc = loc.enabled();
        }
        if let Some(n) = self.0.get("nth").as_u64() {
            loc = loc.nth(n as usize);
        }
        Ok(loc)
    }
}

pub(crate) fn node_id(n: NodeId) -> Json {
    Json::Int(n.0 as i64)
}

pub(crate) fn rect_json(r: Rect) -> Json {
    Json::arr([r.x, r.y, r.width, r.height])
}

/// A property value as JSON: text for colors, lengths and keywords.
pub(crate) fn value_json(ui: &Ui, v: &Value) -> Json {
    match v {
        Value::Null => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Int(i) => Json::Int(*i),
        Value::Float(f) => Json::Num(*f),
        Value::String(s) => Json::Str(s.to_string()),
        Value::Node(n) => node_id(*n),
        other => Json::Str(ui.format_value(other)),
    }
}

/// A JSON value as a property value (text is parsed by the property's kind).
fn json_value(v: &Json) -> Result<Value, Error> {
    Ok(match v {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Int(i) => Value::Int(*i),
        Json::Num(n) => Value::Float(*n),
        Json::Str(s) => Value::from(s.as_str()),
        _ => return Err(Error::params("a value is text, a number, a boolean or null")),
    })
}

pub(crate) fn type_name(ui: &Ui, node: NodeId) -> String {
    let ctx = ui.context();
    ctx.type_info(node).and_then(|t| ctx.atom_name(t.name)).map(|s| s.to_string()).unwrap_or_default()
}

/// The style id of a target: `node:<id>` or `rule:<sheet>:<index>`.
pub(crate) fn style_id(ui: &Ui, target: &StyleTarget) -> String {
    match target {
        StyleTarget::Node(n) => format!("node:{}", n.0),
        StyleTarget::Rule { .. } => ui.style_of(target).map(|r| format!("rule:{}:{}", r.sheet, r.index)).unwrap_or_default(),
    }
}

/// The target a style id names.
pub(crate) fn style_target(ui: &Ui, id: &str) -> Result<StyleTarget, Error> {
    let bad = || Error::params(format!("'{id}' is not a style id (node:<nodeId> or rule:<sheet>:<index>)"));
    if let Some(n) = id.strip_prefix("node:") {
        let node = NodeId(n.parse().map_err(|_| bad())?);
        return ui.context().node(node).map(|_| StyleTarget::Node(node)).ok_or_else(|| Error::failed(format!("no node with the id {n}")));
    }
    let (sheet, index) = id.strip_prefix("rule:").and_then(|r| r.rsplit_once(':')).ok_or_else(bad)?;
    ui.rule_target(sheet, index.parse().map_err(|_| bad())?).ok_or_else(|| Error::failed(format!("no rule {index} in the stylesheet '{sheet}'")))
}

fn span_json(s: renderfi::Span) -> Json {
    Json::obj([("start", s.start.into()), ("end", s.end.into())])
}

fn decl_json(d: &StyleDecl) -> Json {
    let mut j = Json::obj([("name", d.name.as_str().into()), ("value", d.value.as_str().into())]);
    if d.important {
        j.set("important", true);
    }
    match d.state {
        DeclState::Active => {}
        DeclState::Overridden => {
            j.set("overridden", true);
        }
        DeclState::Disabled => {
            j.set("disabled", true);
        }
    }
    if let Some(e) = d.edit {
        j.set("editId", e);
    }
    if let Some(o) = &d.original {
        j.set("originalValue", o.as_str());
    }
    if d.line > 0 {
        j.set("line", d.line).set("column", d.column);
    }
    if let Some(s) = d.span {
        j.set("range", span_json(s.decl)).set("valueRange", span_json(s.value));
    }
    j
}

fn rule_json(ui: &Ui, r: &StyleRule) -> Json {
    let id = style_id(ui, &r.target);
    let style = Json::obj([("styleId", id.as_str().into()), ("cssProperties", Json::arr(r.declarations.iter().map(decl_json)))]);
    let mut j = Json::obj([("styleId", id.as_str().into()), ("selectorList", Json::obj([("text", r.selectors.as_str().into())])), ("style", style)]);
    if !r.sheet.is_empty() {
        j.set("styleSheetId", r.sheet.as_str());
        j.set("origin", if r.sheet == renderfi::TOOL_SHEET { "inspector" } else { "regular" });
    }
    if let Some(m) = &r.media {
        j.set("media", m.as_str());
    }
    if let Some(f) = &r.file {
        j.set("sourceURL", f.as_str());
    }
    if r.line > 0 {
        j.set("line", r.line).set("column", r.column);
    }
    if let Some(s) = r.span {
        j.set("range", span_json(s.rule)).set("selectorRange", span_json(s.selectors)).set("blockRange", span_json(s.block));
    }
    j
}

/// The accessibility nodes of a tree in tree order.
fn flatten<'a>(n: &'a AccessNode, out: &mut Vec<&'a AccessNode>) {
    out.push(n);
    for c in &n.children {
        flatten(c, out);
    }
}

/// The states of an accessibility node as words: `disabled`, `focused`...
fn states(a: &AccessNode) -> Vec<String> {
    let mut out = Vec::new();
    let mut flag = |on: bool, name: &str| {
        if on {
            out.push(name.to_string());
        }
    };
    flag(a.disabled, "disabled");
    flag(a.focused, "focused");
    flag(a.selected, "selected");
    flag(a.checked == Some(true), "checked");
    flag(a.checked == Some(false), "unchecked");
    flag(a.expanded == Some(true), "expanded");
    flag(a.expanded == Some(false), "collapsed");
    out
}

/// The id of an accessibility node: the node id, and the part inside a
/// native widget after a dot.
fn ax_id(a: &AccessNode) -> String {
    if a.virtual_id == 0 { a.node.0.to_string() } else { format!("{}.{}", a.node.0, a.virtual_id) }
}

fn ax_json(a: &AccessNode) -> Json {
    let mut j = Json::obj([("nodeId", ax_id(a).into()), ("backendDOMNodeId", node_id(a.node)), ("role", a.role.as_str().into()), ("name", a.name.as_str().into()), ("bounds", rect_json(a.bounds))]);
    if let Some(v) = &a.value {
        j.set("value", v.as_str());
    }
    if !a.description.is_empty() {
        j.set("description", a.description.as_str());
    }
    let st = states(a);
    if !st.is_empty() {
        j.set("states", Json::arr(st));
    }
    if !a.actions.is_empty() {
        j.set("actions", Json::arr(a.actions.iter().copied()));
    }
    j.set("childIds", Json::arr(a.children.iter().map(ax_id)));
    j
}

/// The text snapshot: one line per element, indented as a tree.
fn snapshot(a: &AccessNode, depth: usize, all: bool, out: &mut String) {
    // a group with no name only holds other things: its children move up
    let plain = !all && a.name.is_empty() && a.value.is_none() && matches!(a.role.as_str(), "group" | "none" | "generic");
    let depth = if plain {
        depth
    } else {
        out.push_str(&"  ".repeat(depth));
        out.push_str("- ");
        out.push_str(&a.role);
        if !a.name.is_empty() {
            out.push_str(&format!(" {:?}", a.name));
        }
        if let Some(v) = a.value.as_ref().filter(|v| !v.is_empty() && **v != a.name) {
            // (a long text, such as a terminal's screen, is cut)
            let short: String = v.chars().take(80).collect();
            out.push_str(&format!(" value={short:?}"));
        }
        for s in states(a) {
            out.push_str(&format!(" [{s}]"));
        }
        out.push_str(&format!(" [ref={}]\n", ax_id(a)));
        depth + 1
    };
    for c in &a.children {
        snapshot(c, depth, all, out);
    }
}

impl Agent {
    pub fn new(app: &str) -> Agent {
        Agent { app: app.to_string(), inputs: Vec::new(), pick: false, hover: None, picked: None, pick_seq: 0, swallow_release: false, fresh: (0, 0, 0), edit: Default::default(), picked_part: None, hover_part: None, asked: Vec::new(), reuse_parts: false, held: Default::default(), sent: Default::default(), memory: Default::default(), signal_undo: Vec::new() }
    }

    /// What tools watch for changes (four numbers to compare).
    pub fn versions(&self, ui: &Ui) -> Versions {
        Versions { tree: ui.context().structure_version(), props: ui.context().paint_version(), style: ui.style_version(), pick: self.pick_seq, edit: self.edit_version(), parts: ui.regions_version(), log: crate::logs::version(), signals: ui.signal_version() }
    }

    /// Input that methods queued (`Input.*`, `Renderfi.click`...): feed it
    /// through the app's own input path, in order.
    pub fn take_inputs(&mut self) -> Vec<Input> {
        std::mem::take(&mut self.inputs)
    }

    pub fn has_inputs(&self) -> bool {
        !self.inputs.is_empty()
    }

    // ---- inspect (pick) mode --------------------------------------------------------

    /// True while the next click picks a node.
    pub fn pick_mode(&self) -> bool {
        self.pick
    }

    /// Start or end inspect mode.
    pub fn set_pick_mode(&mut self, ui: &mut Ui, on: bool) {
        if self.pick && !on {
            ui.set_highlight(None);
        }
        (self.pick, self.hover, self.hover_part) = (on, None, None);
    }

    /// The node picked last in inspect mode ([`Versions::pick`] grows with
    /// each pick).
    pub fn picked(&self) -> Option<NodeId> {
        self.picked
    }

    /// The part picked last (a part id), when the pick was on a part of
    /// a native widget or part host.
    pub fn picked_part(&self) -> Option<&str> {
        self.picked_part.as_deref()
    }

    /// Mark what is at a window point: the part of a widget there, else the node.
    fn mark_at(&mut self, ui: &mut Ui, node: Option<NodeId>, part: Option<&str>) {
        match (node, part) {
            (Some(_), Some(id)) if self.highlight_region(ui, id).is_ok() => {}
            (n, _) => ui.set_highlight(n.map(Highlight::new)),
        }
    }

    /// Give the app's input to inspect mode first. True when the event was
    /// the inspector's: a move highlights the node under the pointer, a
    /// click picks it and ends the mode (one pick, as in a browser),
    /// Escape ends the mode. The app must not see it. The wheel and the
    /// other keys stay the app's. Out of inspect mode nothing is taken
    /// but the release of the click that picked.
    pub fn pick_event(&mut self, ui: &mut Ui, input: &Input) -> bool {
        if !self.pick {
            // (moves between the press and the release keep the release the pick's)
            return matches!(input, Input::PointerUp { .. } | Input::PointerCancel) && std::mem::take(&mut self.swallow_release);
        }
        match *input {
            Input::PointerMove { x, y } => {
                // (the app does not see the move; its wheel scrolls what is under the pointer now)
                ui.note_pointer(Some((x, y)));
                // the deepest node or part under the pointer
                self.held.clear();
                let (node, part) = self.pick_at(ui, x, y);
                if node != self.hover || part != self.hover_part {
                    (self.hover, self.hover_part) = (node, part.clone());
                    self.mark_at(ui, node, part.as_deref());
                }
                true
            }
            Input::PointerDown { x, y, button: PointerButton::Primary, .. } => {
                self.held.clear();
                // (a part selects the node with the parts, and the part)
                let (node, part) = self.pick_at(ui, x, y);
                (self.picked, self.picked_part, self.pick, self.hover, self.hover_part) = (node, part.clone(), false, None, None);
                self.pick_seq += 1;
                self.swallow_release = true;
                self.mark_at(ui, node, part.as_deref());
                self.edit_picked(ui, node);
                true
            }
            Input::Key { key: Key::Escape, pressed: true, .. } => {
                self.set_pick_mode(ui, false);
                true
            }
            Input::PointerLeave => {
                (self.hover, self.hover_part) = (None, None);
                ui.set_highlight(None);
                false
            }
            // (other buttons are the pick's too; the wheel still scrolls the app)
            Input::PointerDown { .. } | Input::PointerUp { .. } => true,
            _ => false,
        }
    }

    // ---- calls ------------------------------------------------------------------------

    /// Call a method and get its result now. For clients in the same
    /// process. A `Renderfi.waitFor` that does not hold yet is an error
    /// here (only the server can wait); queued input stays queued
    /// ([`Agent::take_inputs`]).
    pub fn call(&mut self, ui: &mut Ui, method: &str, params: &Json) -> Reply {
        match self.dispatch(ui, method, params)? {
            Outcome::Done(j) | Outcome::AfterInput(j) => Ok(j),
            Outcome::Wait(w) => self.check_wait(ui, &Wait { deadline: Instant::now(), ..w }).unwrap_or_else(|| Err(Error::failed("timeout"))),
        }
    }

    /// Bring styles and layout up to date when something changed since the
    /// last call, so that answers show the tree as it is now.
    pub(crate) fn refresh(&mut self, ui: &mut Ui) {
        let now = (ui.context().structure_version(), ui.context().paint_version(), ui.style_version());
        let (w, h) = ui.viewport();
        if now != self.fresh && w > 0.0 && h > 0.0 {
            ui.update(w, h);
            self.fresh = (ui.context().structure_version(), ui.context().paint_version(), ui.style_version());
        }
    }

    /// Call a method. See [`Outcome`].
    pub fn dispatch(&mut self, ui: &mut Ui, method: &str, params: &Json) -> Result<Outcome, Error> {
        self.refresh(ui);
        self.asked.clear();
        self.held.clear();
        let out = self.dispatch_now(ui, method, params)?;
        // a part host was asked for its parts: answer when it gave them
        if let (Outcome::Done(_), Some(what)) = (&out, self.wait_for_parts(ui, method, params)) {
            return Ok(Outcome::Wait(Wait { what, deadline: Instant::now() + Duration::from_secs(2) }));
        }
        Ok(out)
    }

    fn dispatch_now(&mut self, ui: &mut Ui, method: &str, params: &Json) -> Result<Outcome, Error> {
        // the parts of native widgets (parts.rs)
        if let Some(done) = self.parts_call(ui, method, params) {
            return done.map(Outcome::Done);
        }
        // the languages, and text properties that come from a language key (lang.rs)
        if let Some(done) = self.lang_call(ui, method, params) {
            return done;
        }
        // memory usage, snapshots and diffs (memory.rs)
        if let Some(done) = self.memory_call(ui, method, params) {
            return done;
        }
        // the signals: bindings, edits, the change log (signals.rs)
        if let Some(done) = self.signals_call(ui, method, params) {
            return done;
        }
        // the animations and their clock (anim.rs), the log (logs.rs)
        if let Some(done) = self.anim_call(ui, method, params).or_else(|| self.log_call(ui, method, params)) {
            return done;
        }
        // the layout editor's methods, and the methods that write to the markup while it edits
        if let Some(done) = self.edit_call(ui, method, params) {
            return done;
        }
        self.plain(ui, method, params)
    }

    /// The methods that are not the layout editor's.
    pub(crate) fn plain(&mut self, ui: &mut Ui, method: &str, params: &Json) -> Result<Outcome, Error> {
        let p = Params(params);
        let done = |r: Reply| r.map(Outcome::Done);
        let empty = || Json::obj::<&str>([]);
        match method {
            "Inspector.attach" | "Inspector.getInfo" => done(Ok(self.info(ui))),
            "Inspector.getMethods" => {
                let methods = METHODS.iter().map(|(name, params, doc)| Json::obj([("name", (*name).into()), ("params", (*params).into()), ("doc", (*doc).into())]));
                let events = EVENTS.iter().map(|(name, doc)| Json::obj([("name", (*name).into()), ("doc", (*doc).into())]));
                done(Ok(Json::obj([("methods", Json::arr(methods)), ("events", Json::arr(events))])))
            }
            "Profiler.getFrames" => {
                let mut frames = ui.recent_frames();
                if p.flag("slowest", false) {
                    frames.sort_by_key(|f| std::cmp::Reverse(f.work.sum.layout_micros));
                }
                frames.truncate(params.get("limit").as_i64().map_or(32, |l| l.max(0) as usize));
                let ms = |us: u128| Json::from(us as f64 / 1000.0);
                let frames = frames.iter().map(|f| {
                    let s = &f.work.sum;
                    let causes = f.causes.iter().map(|c| {
                        let kind = match c.kind {
                            renderfi::CauseKind::ListChange => "list-change",
                            renderfi::CauseKind::ListSet => "list-set",
                            renderfi::CauseKind::Signals => "signals",
                        };
                        Json::obj([
                            ("kind", kind.into()),
                            ("path", c.path.as_str().into()),
                            ("more", c.more.into()),
                            ("added", c.added.into()),
                            ("removed", c.removed.into()),
                            ("moved", c.moved.into()),
                            ("index", c.index.into()),
                            ("markup", c.markup.as_str().into()),
                            ("nodesMade", c.nodes_made.into()),
                            ("nodesGone", c.nodes_gone.into()),
                            ("bindings", c.bindings.into()),
                            ("ms", (c.micros as f64 / 1000.0).into()),
                        ])
                    });
                    Json::obj([
                        ("time", f.time.into()),
                        ("updates", f.work.updates.into()),
                        ("ms", ms(s.layout_micros)),
                        ("styleMs", ms(s.style_micros)),
                        ("layoutMs", ms(s.flex_micros)),
                        ("textMs", ms(s.text_micros)),
                        ("displayListMs", ms(s.display_list_micros)),
                        ("styled", s.styled.into()),
                        ("laidOut", s.laid_out.into()),
                        ("causes", Json::arr(causes)),
                        ("text", f.report().into()),
                    ])
                });
                done(Ok(Json::obj([("frames", Json::arr(frames))])))
            }
            "Profiler.enable" | "Profiler.disable" | "Profiler.getState" => Err(Error::failed("the profiler stream belongs to a connection: call this method over the socket (in the same process, read rf-trace with a Collector)")),
            // (the server keeps the subscriptions; a local client compares `versions`)
            "DOM.enable" | "DOM.disable" | "CSS.enable" | "CSS.disable" => done(Ok(empty())),

            "DOM.getDocument" => {
                let depth = params.get("depth").as_i64().unwrap_or(2);
                let root = ui.context().root().ok_or_else(|| Error::failed("the UI has no root node yet"))?;
                let parts = p.flag("parts", true);
                done(Ok(Json::obj([("root", self.node_json(ui, root, depth, parts))])))
            }
            "DOM.describeNode" => {
                let depth = params.get("depth").as_i64().unwrap_or(0);
                if let Some(id) = params.get("nodeId").as_str().or(p.opt_str("partId")) {
                    return done(self.describe_part(ui, id, depth).map(|j| Json::obj([("node", j)])));
                }
                let parts = p.flag("parts", true);
                done(Ok(Json::obj([("node", self.node_json(ui, p.node(ui)?, depth, parts))])))
            }
            "DOM.requestChildNodes" => {
                let depth = params.get("depth").as_i64().unwrap_or(1);
                if let Some(id) = params.get("nodeId").as_str() {
                    let part = self.describe_part(ui, id, depth)?;
                    return done(Ok(Json::obj([("parentId", id.into()), ("nodes", part.get("children").clone())])));
                }
                let node = p.node(ui)?;
                let with_parts = p.flag("parts", true);
                let children = self.child_nodes(ui, node, with_parts);
                let mut nodes: Vec<Json> = Vec::new();
                for c in children {
                    nodes.push(self.node_json(ui, c, depth - 1, with_parts));
                }
                if with_parts {
                    nodes.extend(self.part_children(ui, node, depth - 1));
                }
                done(Ok(Json::obj([("parentId", node_id(node)), ("nodes", Json::Arr(nodes))])))
            }
            "DOM.querySelector" | "DOM.querySelectorAll" => {
                let selector = p.str("selector")?;
                let mut found = ui.select(selector).map_err(|d| Error::params(format!("selector '{selector}': {}", d.message)))?;
                if let Some(scope) = p.opt_node(ui)? {
                    let tree = ui.context().tree();
                    found.retain(|&n| n != scope && tree.is_ancestor(scope, n));
                }
                done(Ok(if method == "DOM.querySelector" { Json::obj([("nodeId", node_id(found.first().copied().unwrap_or(NodeId(0))))]) } else { Json::obj([("nodeIds", Json::arr(found.into_iter().map(node_id)))]) }))
            }
            "DOM.getAttributes" => done(Ok(Json::obj([("attributes", self.attributes(ui, p.node(ui)?))]))),
            "DOM.setAttributeValue" | "Renderfi.setProperty" => {
                let (node, name) = (p.node(ui)?, p.str("name")?);
                ui.set(node, name, json_value(params.get("value"))?).map_err(|e| Error::failed(format!("{name}: {e}")))?;
                done(Ok(empty()))
            }
            "DOM.removeAttribute" => {
                let (node, name) = (p.node(ui)?, p.str("name")?);
                ui.set(node, name, Value::Null).map_err(|e| Error::failed(format!("{name}: {e}")))?;
                done(Ok(empty()))
            }
            "DOM.getBoxModel" => {
                let b = ui.box_model(p.node(ui)?).ok_or_else(|| Error::failed("the node is not laid out (it is not in the tree, or display: none)"))?;
                let quad = |r: Rect| Json::arr([r.x, r.y, r.x + r.width, r.y, r.x + r.width, r.y + r.height, r.x, r.y + r.height]);
                let model = Json::obj([
                    ("content", quad(b.content)),
                    ("padding", quad(b.padding)),
                    ("border", quad(b.border)),
                    ("margin", quad(b.margin)),
                    ("width", b.border.width.into()),
                    ("height", b.border.height.into()),
                    ("marginWidths", Json::arr(b.margin_widths)),
                    ("borderWidths", Json::arr(b.border_widths)),
                    ("paddingWidths", Json::arr(b.padding_widths)),
                ]);
                done(Ok(Json::obj([("model", model)])))
            }
            "DOM.getNodeForLocation" => {
                // the deepest node or part there (see Ui::pick_at)
                let (x, y) = (p.num("x")?, p.num("y")?);
                done(Ok(match self.pick_at(ui, x, y) {
                    (Some(owner), Some(part)) => Json::obj([("nodeId", part.as_str().into()), ("partId", part.as_str().into()), ("ownerNodeId", node_id(owner))]),
                    (node, _) => Json::obj([("nodeId", node_id(node.unwrap_or(NodeId(0))))]),
                }))
            }
            "DOM.getSource" => {
                let node = p.node(ui)?;
                let s = ui.node_source(node).ok_or_else(|| Error::failed(if ui.source_positions() { "the node was made in code, not from markup" } else { "source positions are off: run the app in debug or editor mode (RF_MODE=debug)" }))?;
                let attrs = s.attrs.iter().map(|(name, pos, span)| {
                    let mut a = Json::obj([("name", name.as_str().into()), ("line", pos.line.into()), ("column", pos.col.into())]);
                    if let Some(sp) = span {
                        a.set("range", span_json(sp.attr)).set("valueRange", span_json(sp.value));
                    }
                    a
                });
                let mut j = Json::obj([("file", s.file.clone().into()), ("line", s.line.into()), ("column", s.column.into()), ("attributes", Json::arr(attrs))]);
                if let Some(sp) = s.span {
                    j.set("range", span_json(sp.node)).set("openTagRange", span_json(sp.open));
                }
                done(Ok(j))
            }
            "DOM.focus" => {
                ui.focus(p.opt_node(ui)?);
                done(Ok(empty()))
            }
            "DOM.scrollIntoViewIfNeeded" => {
                let node = p.node(ui)?;
                ui.scroll_into_view(node, Default::default());
                done(Ok(empty()))
            }

            "CSS.getStyleSheets" => {
                let names: Vec<String> = ui.stylesheet_names().map(str::to_string).collect();
                let sheets = names.iter().map(|n| Json::obj([("styleSheetId", n.as_str().into()), ("ruleCount", (0..).take_while(|&i| ui.rule_target(n, i).is_some()).count().into())]));
                done(Ok(Json::obj([("styleSheets", Json::arr(sheets))])))
            }
            "CSS.getMatchedStylesForNode" => {
                let styles = ui.matched_styles(p.node(ui)?);
                let matched = |rules: &[StyleRule]| Json::arr(rules.iter().map(|r| Json::obj([("rule", rule_json(ui, r))])));
                let inherited = styles.inherited.iter().map(|(from, rules)| {
                    let (own, rest): (Vec<&StyleRule>, Vec<&StyleRule>) = rules.iter().partition(|r| matches!(r.target, StyleTarget::Node(_)));
                    let rest: Vec<StyleRule> = rest.into_iter().cloned().collect();
                    let mut j = Json::obj([("nodeId", node_id(*from)), ("description", ui.describe(*from).into()), ("matchedCSSRules", matched(&rest))]);
                    if let Some(own) = own.first() {
                        j.set("inlineStyle", rule_json(ui, own).get("style").clone());
                    }
                    j
                });
                let inline = styles.own.as_ref().map(|r| rule_json(ui, r).get("style").clone());
                done(Ok(Json::obj([("inlineStyle", inline.into()), ("matchedCSSRules", matched(&styles.rules)), ("inherited", Json::arr(inherited))])))
            }
            "CSS.getComputedStyleForNode" => {
                let style = ui.computed_style(p.node(ui)?);
                done(Ok(Json::obj([("computedStyle", Json::arr(style.iter().map(|(n, v)| Json::obj([("name", (&**n).into()), ("value", v.as_str().into())]))))])))
            }
            "CSS.setProperty" => {
                let target = style_target(ui, p.str("styleId")?)?;
                let (name, value) = (p.str("name")?, p.str("value")?);
                let id = ui.edit_style(&target, name, EditChange::Set { value: value.to_string(), important: p.flag("important", false) }).map_err(|e| Error::failed(format!("{name}: {value}: {e}")))?;
                done(Ok(Json::obj([("editId", id.into())])))
            }
            "CSS.toggleProperty" => {
                let target = style_target(ui, p.str("styleId")?)?;
                let name = p.str("name")?;
                // (on again: a value that was edited before is still there)
                let change = if p.flag("disabled", true) { EditChange::Disable } else { EditChange::Enable };
                let id = ui.edit_style(&target, name, change).map_err(|e| Error::failed(format!("{name}: {e}")))?;
                done(Ok(Json::obj([("editId", id.into())])))
            }
            "CSS.setStyleText" => {
                let target = style_target(ui, p.str("styleId")?)?;
                let text = p.str("text")?;
                let decls = rf_markup::parse_declarations(text).map_err(|d| Error::params(d.iter().map(|d| d.message.clone()).collect::<Vec<_>>().join("; ")))?;
                let now = ui.style_of(&target).map(|r| r.declarations).unwrap_or_default();
                let fail = |name: &str, e: renderfi::Error| Error::failed(format!("{name}: {e}"));
                for d in &decls {
                    let same = now.iter().any(|n| n.name == d.name && n.value == d.value && n.important == d.important && n.state != DeclState::Disabled);
                    if !same {
                        ui.edit_style(&target, &d.name, EditChange::Set { value: d.value.clone(), important: d.important }).map_err(|e| fail(&d.name, e))?;
                    }
                }
                for n in now.iter().filter(|n| n.state != DeclState::Disabled && !decls.iter().any(|d| d.name == n.name)) {
                    ui.edit_style(&target, &n.name, EditChange::Disable).map_err(|e| fail(&n.name, e))?;
                }
                done(Ok(empty()))
            }
            "CSS.addRule" => {
                let selector = p.str("selector")?;
                let target = ui.add_style_rule(selector).map_err(|d| Error::params(format!("selector '{selector}': {}", d.message)))?;
                done(Ok(Json::obj([("styleId", style_id(ui, &target).into())])))
            }
            "CSS.getEdits" => {
                let edits = ui.style_edits().iter().map(|e| {
                    let mut j = Json::obj([("editId", e.id.into()), ("styleId", style_id(ui, &e.target).into()), ("name", e.name.as_str().into())]);
                    if let Some((value, important)) = &e.value {
                        j.set("value", value.as_str()).set("important", *important);
                    }
                    if e.disabled {
                        j.set("disabled", true);
                    }
                    match &e.target {
                        StyleTarget::Rule { selectors, sheet, .. } => j.set("selector", selectors.as_str()).set("styleSheetId", sheet.as_str()),
                        StyleTarget::Node(n) => j.set("nodeId", node_id(*n)),
                    };
                    j
                });
                done(Ok(Json::obj([("edits", Json::arr(edits))])))
            }
            "CSS.revertEdit" => {
                let id = params.get("editId").as_u64().ok_or_else(|| Error::params("the parameter 'editId' is missing"))? as u32;
                if !ui.revert_style_edit(id) {
                    return Err(Error::failed(format!("no live edit with the id {id}")));
                }
                done(Ok(empty()))
            }
            "CSS.revertAll" => {
                ui.revert_style_edits();
                done(Ok(empty()))
            }
            "CSS.exportDiff" => done(Ok(Json::obj([("text", ui.style_edits_diff().into())]))),

            "Overlay.highlightNode" => {
                if let Some(id) = params.get("nodeId").as_str().or(p.opt_str("partId")) {
                    return done(self.highlight_region(ui, id).map(|_| empty()));
                }
                let node = p.node(ui)?;
                let c = Params(params.get("highlightConfig"));
                ui.set_highlight(Some(Highlight { node, box_model: c.flag("showBoxModel", true), label: c.flag("showInfo", true), layout: c.flag("showLayout", true), part: None }));
                done(Ok(empty()))
            }
            "Overlay.hideHighlight" => {
                ui.set_highlight(None);
                done(Ok(empty()))
            }
            "Overlay.setInspectMode" => {
                let mode = p.str("mode")?;
                self.set_pick_mode(ui, mode == "searchForNode");
                done(Ok(empty()))
            }

            "Input.dispatchMouseEvent" => {
                let (x, y) = (p.num("x")?, p.num("y")?);
                let button = match p.opt_str("button").unwrap_or("left") {
                    "left" | "none" => PointerButton::Primary,
                    "right" => PointerButton::Secondary,
                    "middle" => PointerButton::Middle,
                    other => return Err(Error::params(format!("button '{other}': use left, right or middle"))),
                };
                self.inputs.push(Input::PointerMove { x, y });
                match p.str("type")? {
                    "mouseMoved" => {}
                    "mousePressed" => self.inputs.push(Input::PointerDown { x, y, button, mods: p.modifiers() }),
                    "mouseReleased" => self.inputs.push(Input::PointerUp { x, y, button }),
                    // (CDP: a positive deltaY scrolls down, as our Wheel does)
                    "mouseWheel" => self.inputs.push(Input::Wheel { dx: p.num_or("deltaX", 0.0), dy: p.num_or("deltaY", 0.0) }),
                    other => return Err(Error::params(format!("type '{other}': use mousePressed, mouseReleased, mouseMoved or mouseWheel"))),
                }
                Ok(Outcome::AfterInput(empty()))
            }
            "Input.dispatchKeyEvent" => {
                let kind = p.str("type")?;
                if kind == "char" {
                    self.inputs.push(Input::Text(p.str("text")?.to_string()));
                    return Ok(Outcome::AfterInput(empty()));
                }
                let (key, _) = rf_testkit::keys::parse(p.str("key")?).map_err(Error::params)?;
                let pressed = match kind {
                    "keyDown" | "rawKeyDown" => true,
                    "keyUp" => false,
                    other => return Err(Error::params(format!("type '{other}': use keyDown, keyUp or char"))),
                };
                self.inputs.push(Input::Key { key, pressed, mods: p.modifiers() });
                Ok(Outcome::AfterInput(empty()))
            }
            "Input.insertText" => {
                self.inputs.push(Input::Text(p.str("text")?.to_string()));
                Ok(Outcome::AfterInput(empty()))
            }

            "Page.captureScreenshot" => done(self.screenshot(ui, &p)),
            "Page.captureFrame" => done(self.capture_frame(ui, &p)),
            "Inspector.getVersions" => {
                let v = self.versions(ui);
                let mut j = Json::obj([
                    ("tree", v.tree.into()),
                    ("props", v.props.into()),
                    ("style", v.style.into()),
                    ("pick", v.pick.into()),
                    ("edit", v.edit.into()),
                    ("parts", v.parts.into()),
                    ("log", v.log.into()),
                    ("signals", v.signals.into()),
                    ("root", node_id(ui.context().root().unwrap_or(NodeId(0)))),
                    ("picked", node_id(self.picked.unwrap_or(NodeId(0)))),
                    ("pickMode", self.pick.into()),
                    ("editing", self.editing().into()),
                ]);
                if let Some(part) = &self.picked_part {
                    j.set("pickedPart", part.as_str());
                }
                done(Ok(j))
            }
            "Renderfi.getAncestors" => {
                let node = p.node(ui)?;
                let ctx = ui.context();
                let mut nodes = Vec::new();
                let mut cur = Some(node);
                let mut top = node;
                while let Some(n) = cur {
                    let mut j = Json::obj([("nodeId", node_id(n))]);
                    if let Some((owner, path)) = ui.region_holding(n) {
                        j.set("partId", format!("{}/{path}", owner.0));
                    }
                    nodes.push(j);
                    top = n;
                    cur = ctx.node(n).and_then(|x| x.parent);
                }
                done(Ok(Json::obj([("nodes", Json::Arr(nodes)), ("attached", (ctx.root() == Some(top)).into())])))
            }
            "Page.getLayoutMetrics" => {
                let (w, h) = ui.viewport();
                done(Ok(Json::obj([("cssVisualViewport", Json::obj([("clientWidth", w.into()), ("clientHeight", h.into())]))])))
            }

            "Accessibility.getFullAXTree" | "Accessibility.getPartialAXTree" => {
                let tree = ui.accessibility_tree().ok_or_else(|| Error::failed("the UI has no root node yet"))?;
                let mut all = Vec::new();
                flatten(&tree, &mut all);
                if method == "Accessibility.getPartialAXTree" {
                    let node = p.node(ui)?;
                    let top = all.iter().copied().find(|a| a.node == node).ok_or_else(|| Error::failed("the node is not in the accessibility tree (role none, hidden or inert)"))?;
                    all.clear();
                    flatten(top, &mut all);
                }
                done(Ok(Json::obj([("nodes", Json::arr(all.into_iter().map(ax_json)))])))
            }

            "Renderfi.getTypes" => {
                let (ctx, reg) = (ui.context(), ui.context().registry());
                let name = |a| ctx.atom_name(a).map(|s| s.to_string()).unwrap_or_default();
                let types = reg.ids().filter_map(|t| reg.get(t)).map(|t| {
                    let base = t.base.and_then(|b| reg.get(b)).map(|b| name(b.name));
                    Json::obj([("name", name(t.name).into()), ("base", base.into()), ("doc", (&*t.doc).into()), ("propertyCount", t.props.len().into())])
                });
                done(Ok(Json::obj([("types", Json::arr(types))])))
            }
            "Renderfi.describeType" => {
                let type_name = p.str("name")?;
                let (ctx, reg) = (ui.context(), ui.context().registry());
                let t = ctx.lookup_atom(type_name).and_then(|a| reg.find(a)).and_then(|t| reg.get(t)).ok_or_else(|| Error::failed(format!("no node type '{type_name}'")))?;
                let name = |a| ctx.atom_name(a).map(|s| s.to_string()).unwrap_or_default();
                let props = t.props.iter().map(|pi| self.property_json(ui, pi));
                let base = t.base.and_then(|b| reg.get(b)).map(|b| name(b.name));
                done(Ok(Json::obj([("name", type_name.into()), ("base", base.into()), ("doc", (&*t.doc).into()), ("properties", Json::arr(props))])))
            }
            "Renderfi.getProperties" => {
                let node = p.node(ui)?;
                let ctx = ui.context();
                let info = ctx.type_info(node).ok_or_else(|| Error::failed("the node has no type"))?;
                let props = info.props.iter().map(|pi| {
                    let mut j = self.property_json(ui, pi);
                    let set = ctx.get_set(node, pi.name);
                    let value = set.cloned().unwrap_or_else(|| pi.default.clone());
                    j.set("value", value_json(ui, &ui.shown_value(node, pi.name, &value))).set("isSet", set.is_some());
                    // a language key that wins over this property: what shows is the language's text
                    if let Some(name) = ctx.atom_name(pi.name) {
                        if let Some((key_prop, key, shown)) = ui.shadowed_by(node, &name) {
                            j.set("shadowedBy", key_prop).set("shadowKey", key).set("shownValue", shown);
                        }
                        // the language key it comes from: edits change the key's text
                        if let Some(keyed) = Agent::keyed_json(ui, node, &name) {
                            j.set("keyed", keyed);
                        }
                    }
                    j
                });
                done(Ok(Json::obj([("nodeId", node_id(node)), ("type", type_name(ui, node).into()), ("native", ui.is_native(node).into()), ("properties", Json::arr(props))])))
            }
            "Renderfi.snapshot" => {
                let tree = ui.accessibility_tree().ok_or_else(|| Error::failed("the UI has no root node yet"))?;
                let mut all = Vec::new();
                flatten(&tree, &mut all);
                let top = match p.opt_node(ui)? {
                    Some(node) => all.iter().copied().find(|a| a.node == node).ok_or_else(|| Error::failed("the node is not in the accessibility tree (role none, hidden or inert)"))?,
                    None => &tree,
                };
                let mut text = String::new();
                snapshot(top, 0, p.flag("all", false), &mut text);
                done(Ok(Json::obj([("snapshot", text.into())])))
            }
            "Renderfi.dumpTree" => done(Ok(Json::obj([("text", ui.dump_tree().into())]))),
            "Renderfi.dumpSignals" => done(Ok(Json::obj([("text", ui.dump_signals().into())]))),
            "Renderfi.getBlockedActions" => {
                let one = |b: &renderfi::BlockedAction| Json::obj([("document", Json::Int(b.document.0 as i64)), ("nodeId", Json::Int(b.node.0 as i64)), ("name", b.name.as_str().into()), ("event", b.event.into()), ("reason", b.reason.as_str().into())]);
                done(Ok(Json::obj([("actions", Json::Arr(ui.blocked_actions().iter().map(one).collect()))])))
            }
            "Renderfi.find" if p.opt_str("selector").is_some_and(|s| s.contains(">>")) => {
                let mut found = self.find_parts(ui, p.str("selector")?)?;
                if let Some(n) = params.get("nth").as_u64() {
                    found = found.into_iter().nth(n as usize).into_iter().collect();
                }
                let nodes = found.iter().map(|(node, path, part)| Self::found_part_json(ui, *node, path, part));
                done(Ok(Json::obj([("nodes", Json::arr(nodes))])))
            }
            "Renderfi.find" if params.get("x").as_f64().is_some() && params.get("y").as_f64().is_some() && p.opt_str("selector").is_none() => {
                // the deepest node or part at a point (see Ui::pick_at)
                let (x, y) = (p.num("x")?, p.num("y")?);
                let nodes = match self.pick_at(ui, x, y) {
                    (Some(_), Some(id)) => {
                        let (owner, path) = crate::parts::split_id(ui, &id)?;
                        let parts = self.parts_of(ui, owner);
                        parts.as_deref().and_then(|list| renderfi::Region::find(list, &path)).map(|part| Self::found_part_json(ui, owner, &path, part)).into_iter().collect()
                    }
                    (Some(node), None) => self.found_nodes_json(ui, &rf_testkit::node(node).resolve(ui)),
                    _ => Vec::new(),
                };
                done(Ok(Json::obj([("nodes", Json::Arr(nodes))])))
            }
            "Renderfi.find" => {
                let found = p.locator(ui)?.resolve(ui);
                done(Ok(Json::obj([("nodes", Json::Arr(self.found_nodes_json(ui, &found)))])))
            }
            "Renderfi.click" | "Renderfi.hover" | "Renderfi.scroll" => {
                let need = if method == "Renderfi.click" { Need::Act } else { Need::Reach };
                let (x, y, what) = self.point(ui, &p, need)?;
                self.inputs.push(Input::PointerMove { x, y });
                match method {
                    "Renderfi.click" => {
                        let button = match p.opt_str("button").unwrap_or("left") {
                            "right" => PointerButton::Secondary,
                            "middle" => PointerButton::Middle,
                            _ => PointerButton::Primary,
                        };
                        for _ in 0..params.get("count").as_u64().unwrap_or(1).clamp(1, 3) {
                            self.inputs.push(Input::PointerDown { x, y, button, mods: p.modifiers() });
                            self.inputs.push(Input::PointerUp { x, y, button });
                        }
                    }
                    "Renderfi.scroll" => self.inputs.push(Input::Wheel { dx: p.num_or("deltaX", 0.0), dy: p.num_or("deltaY", 0.0) }),
                    _ => {}
                }
                Ok(Outcome::AfterInput(Json::obj([("x", x.into()), ("y", y.into()), ("target", what.into())])))
            }
            "Renderfi.type" => {
                let text = p.str("text")?;
                // `text` is what to type: the element is named by the other keys
                let named = ["selector", "role", "textContains", "id", "nodeId"].iter().any(|k| !params.get(k).is_null());
                if named {
                    let target = Json::Obj(params.pairs().iter().filter(|(k, _)| k != "text").cloned().collect());
                    let (x, y, _) = self.point(ui, &Params(&target), Need::Act)?;
                    self.inputs.extend([Input::PointerMove { x, y }, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() }, Input::PointerUp { x, y, button: PointerButton::Primary }]);
                }
                self.inputs.push(Input::Text(text.to_string()));
                Ok(Outcome::AfterInput(empty()))
            }
            "Renderfi.press" => {
                let (key, mods) = rf_testkit::keys::parse(p.str("key")?).map_err(Error::params)?;
                self.inputs.extend([Input::Key { key: key.clone(), pressed: true, mods }, Input::Key { key, pressed: false, mods }]);
                Ok(Outcome::AfterInput(empty()))
            }
            "Renderfi.waitFor" => {
                let state = match p.opt_str("state").unwrap_or("visible") {
                    "visible" => WaitState::Visible,
                    "hidden" => WaitState::Hidden,
                    "attached" => WaitState::Attached,
                    "detached" => WaitState::Detached,
                    other => return Err(Error::params(format!("state '{other}': use visible, hidden, attached or detached"))),
                };
                let timeout = Duration::from_millis(params.get("timeout").as_u64().unwrap_or(5000));
                let wait = Wait { what: Waiting::Element { locator: p.locator(ui)?, state }, deadline: Instant::now() + timeout };
                match self.check_wait(ui, &Wait { deadline: Instant::now() + Duration::from_secs(1), ..wait.clone() }) {
                    Some(r) => done(r),
                    None => Ok(Outcome::Wait(wait)),
                }
            }
            _ => Err(Error { code: -32601, message: format!("no method '{method}'; Inspector.getMethods lists them") }),
        }
    }

    /// Look at a wait again: `Some(Ok)` when it holds now, `Some(Err)` when
    /// its time is up, `None` to keep waiting.
    pub fn check_wait(&mut self, ui: &mut Ui, wait: &Wait) -> Option<Reply> {
        self.refresh(ui);
        let (locator, state) = match &wait.what {
            Waiting::Element { locator, state } => (locator, *state),
            Waiting::Parts { method, params } => {
                if self.regions_pending(ui) && Instant::now() < wait.deadline {
                    return None;
                }
                // the hosts gave their parts (or the time is up: the last ones they gave)
                self.reuse_parts = true;
                self.held.clear();
                let out = self.dispatch_now(ui, method, params);
                self.reuse_parts = false;
                return Some(out.map(|o| match o {
                    Outcome::Done(j) | Outcome::AfterInput(j) => j,
                    Outcome::Wait(_) => Json::Null,
                }));
            }
        };
        let found = locator.resolve(ui);
        let seen = found.iter().find(|f| rf_testkit::is_visible(ui, f));
        let holds = match state {
            WaitState::Visible => seen.is_some(),
            WaitState::Hidden => seen.is_none(),
            WaitState::Attached => !found.is_empty(),
            WaitState::Detached => found.is_empty(),
        };
        if holds {
            let node = seen.or(found.first()).map_or(NodeId(0), |f| f.node);
            return Some(Ok(Json::obj([("nodeId", node_id(node)), ("count", found.len().into())])));
        }
        (Instant::now() >= wait.deadline).then(|| Err(Error::failed(format!("timeout: {locator} is not {state:?} ({} found)", found.len()).to_lowercase())))
    }

    /// The window point of a pointer method: `x` and `y`, or the element
    /// of the locator parameters (scrolled into view first), with what a
    /// user needs to act there. Also returns what is aimed at, as text.
    fn point(&mut self, ui: &mut Ui, p: &Params, need: Need) -> Result<(f32, f32, String), Error> {
        if let (Some(x), Some(y)) = (p.0.get("x").as_f64(), p.0.get("y").as_f64()) {
            return Ok((x as f32, y as f32, format!("({x}, {y})")));
        }
        if let Some(aim) = self.aim_part(ui, p, need)? {
            return Ok(aim);
        }
        let loc = p.locator(ui)?;
        let first = |ui: &Ui| -> Result<Found, Error> { loc.resolve(ui).first().copied().ok_or_else(|| Error::failed(format!("{loc} finds no element"))) };
        let mut f = first(ui)?;
        if !rf_testkit::is_visible(ui, &f) && rf_testkit::scroll_into_view(ui, &f) {
            let (w, h) = ui.viewport();
            ui.update(w, h);
            f = first(ui)?;
        }
        let (x, y) = rf_testkit::aim(ui, &f, None, need).map_err(|why| Error::failed(format!("{loc}: {why}\n{}", rf_testkit::excerpt(ui, f.node))))?;
        Ok((x, y, ui.describe(f.node)))
    }

    fn info(&self, ui: &Ui) -> Json {
        let (w, h) = ui.viewport();
        Json::obj([
            ("app", self.app.as_str().into()),
            ("pid", std::process::id().into()),
            ("mode", ui.mode().name().into()),
            ("protocolVersion", PROTOCOL_VERSION.into()),
            ("viewport", Json::arr([w, h])),
            ("nodeCount", ui.context().tree().len().into()),
            ("sourcePositions", ui.source_positions().into()),
        ])
    }

    /// The properties set on a node that are not styles: `[name, value, ...]`.
    fn attributes(&self, ui: &Ui, node: NodeId) -> Json {
        let ctx = ui.context();
        let style = ui.style_properties(node);
        let mut out = Vec::new();
        for (atom, value) in ctx.node(node).map_or(&[][..], |n| &n.props) {
            let Some(name) = ctx.atom_name(*atom) else { continue };
            if !style.iter().any(|s| **s == *name) {
                out.push(Json::Str(name.to_string()));
                // (the text of a password field: dots)
                out.push(match value_json(ui, &ui.shown_value(node, *atom, value)) {
                    Json::Str(s) => Json::Str(s),
                    other => Json::Str(other.to_string()),
                });
            }
        }
        Json::Arr(out)
    }

    /// The child nodes of `node` as the DOM methods show them: with parts,
    /// those a part holds are shown under the part instead.
    fn child_nodes(&mut self, ui: &Ui, node: NodeId, with_parts: bool) -> Vec<NodeId> {
        let mut children = ui.context().node(node).map(|n| n.children.clone()).unwrap_or_default();
        if with_parts {
            children.retain(|&c| !self.held(ui, c));
        }
        children
    }

    /// A node as the DOM methods give it, with children down to `depth`
    /// (negative: all of them).
    pub(crate) fn node_json(&mut self, ui: &Ui, node: NodeId, depth: i64, with_parts: bool) -> Json {
        let name = type_name(ui, node);
        let children = self.child_nodes(ui, node, with_parts);
        // the parts of a native widget come after its child nodes
        let parts = if with_parts { self.part_children(ui, node, depth - 1) } else { Vec::new() };
        let mut j = Json::obj([("nodeId", node_id(node)), ("nodeType", 1u32.into()), ("nodeName", name.as_str().into()), ("localName", name.as_str().into()), ("attributes", self.attributes(ui, node)), ("childNodeCount", (children.len() + parts.len()).into())]);
        if ui.has_regions(node) {
            j.set("hasParts", true);
        }
        if let Some(b) = ui.box_model(node) {
            j.set("bounds", rect_json(b.border));
        }
        if let Some(s) = ui.node_source(node) {
            j.set("source", Json::obj([("file", s.file.into()), ("line", s.line.into()), ("column", s.column.into())]));
        }
        if depth != 0 {
            let mut list = Vec::with_capacity(children.len() + parts.len());
            for c in children {
                list.push(self.node_json(ui, c, depth - 1, with_parts));
            }
            list.extend(parts);
            j.set("children", Json::Arr(list));
        }
        j
    }

    /// The nodes `Renderfi.find` found, with role, name, bounds...
    fn found_nodes_json(&self, ui: &Ui, found: &[Found]) -> Vec<Json> {
        let tree = ui.accessibility_tree();
        let mut all = Vec::new();
        if let Some(t) = &tree {
            flatten(t, &mut all);
        }
        found
            .iter()
            .map(|f| {
                let a = all.iter().find(|a| a.node == f.node && a.virtual_id == f.virtual_id);
                let mut j = Json::obj([
                    ("nodeId", node_id(f.node)),
                    ("description", ui.describe(f.node).into()),
                    ("role", a.map_or("", |a| a.role.as_str()).into()),
                    ("name", a.map_or(String::new(), |a| a.name.clone()).into()),
                    ("bounds", rect_json(f.rect)),
                    ("visible", rf_testkit::is_visible(ui, f).into()),
                    ("enabled", (!rf_testkit::is_disabled(ui, f)).into()),
                ]);
                if f.virtual_id != 0 {
                    j.set("virtualId", f.virtual_id);
                }
                j
            })
            .collect()
    }

    /// The reflection data of one property.
    fn property_json(&self, ui: &Ui, pi: &renderfi::PropertyInfo) -> Json {
        let ctx = ui.context();
        let name = |a| ctx.atom_name(a).map(|s| s.to_string()).unwrap_or_default();
        let mut j = Json::obj([("name", name(pi.name).into()), ("kind", pi.kind.name().into()), ("default", value_json(ui, &pi.default)), ("category", name(pi.category).into()), ("doc", (&*pi.doc).into())]);
        if let renderfi::Kind::Enum(values) = &pi.kind {
            j.set("values", Json::arr(values.iter().map(|v| name(*v))));
        }
        let words = [(flags::LAYOUT, "layout"), (flags::PAINT, "paint"), (flags::INHERITED, "inherited"), (flags::ANIMATABLE, "animatable"), (flags::READ_ONLY, "readOnly")];
        j.set("flags", Json::arr(words.iter().filter(|(bit, _)| pi.flags & bit != 0).map(|(_, w)| *w)));
        if let Some(t) = ctx.registry().get(pi.declared_by) {
            j.set("declaredBy", name(t.name));
        }
        j
    }

    /// `Page.captureScreenshot`: the UI drawn by the CPU renderer.
    fn screenshot(&mut self, ui: &mut Ui, p: &Params) -> Reply {
        if let Some(f) = p.opt_str("format").filter(|f| *f != "png") {
            return Err(Error::params(format!("format '{f}': only png is made")));
        }
        let scale = p.num_or("scale", 1.0).clamp(0.25, 4.0);
        let (w, h) = ui.viewport();
        if w < 1.0 || h < 1.0 {
            return Err(Error::failed("the UI has no size yet (no frame was drawn)"));
        }
        let clip = match (p.opt_node(ui)?, p.0.get("clip")) {
            (Some(node), _) => Some(ui.box_model(node).ok_or_else(|| Error::failed("the node is not laid out"))?.border),
            (None, c) if !c.is_null() => {
                let c = Params(c);
                Some(Rect::new(c.num("x")?, c.num("y")?, c.num("width")?, c.num("height")?))
            }
            _ => None,
        };
        let full = cpu_picture(ui, w, h, scale)?;
        // the window did not get this frame: it draws its next one in any case
        ui.request_redraw();
        let shot = match clip {
            Some(c) => rf_testkit::crop(&full, Rect::new(c.x * scale, c.y * scale, c.width * scale, c.height * scale)),
            None => full,
        };
        let png = shot.encode(renderfi::rf_image::ImageFormat::Png).map_err(|e| Error::failed(format!("the PNG could not be made: {e}")))?;
        Ok(Json::obj([("data", rf_util::json::base64(&png).into()), ("width", shot.width().into()), ("height", shot.height().into())]))
    }
}

/// A picture of the whole UI, drawn by the CPU renderer (renderfi's
/// feature `cpu-renderer`, which rf-inspect's feature of the same name
/// turns on). Without it pictures fail with an error that says so.
pub(crate) fn cpu_picture(ui: &mut Ui, w: f32, h: f32, scale: f32) -> Result<renderfi::Surface, Error> {
    #[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
    {
        Ok(ui.render(w.round() as u32, h.round() as u32, scale))
    }
    #[cfg(not(all(feature = "cpu-renderer", not(target_arch = "wasm32"))))]
    {
        let _ = (ui, w, h, scale);
        Err(Error::failed("this build has no CPU renderer to draw pictures (the Cargo feature `cpu-renderer` of rf-inspect or rf-app)"))
    }
}

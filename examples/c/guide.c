/* The C code of docs/guide/c-and-bindings.md. Build and run: scripts/check_guide.sh */
#include <renderfi/renderfi.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* region: c-helpers */
/* Every call returns an RfResult. Negative values are errors. */
#define CHECK(call) do { RfResult r_ = (call); if (r_ < 0) { fprintf(stderr, "%s:%d %s -> %d\n", __FILE__, __LINE__, #call, r_); return 1; } } while (0)

/* Types and properties are named by atoms (interned strings). */
static RfAtom atom(RfContext ctx, const char* s) { return rfIntern(ctx, s, strlen(s)); }

/* RfValue is a tagged struct, not a union. A string value points at your bytes: keep them alive during the call. */
static RfValue string_value(const char* s) {
    RfValue v; memset(&v, 0, sizeof v);
    v.type = RF_VALUE_TYPE_STRING; v.string = s; v.stringLength = strlen(s);
    return v;
}

static int set(RfContext ctx, RfNode node, const char* prop, const char* value) {
    RfValue v = string_value(value);
    return rfSetProperty(ctx, node, atom(ctx, prop), &v);
}

/* A node with its place and looks in one call. parent 0: no parent. NULL: not set. */
static int make(RfContext ctx, RfNode parent, const char* type, const char* classes, const char* css, const char* text, RfNode* out) {
    RfNodeCreateInfo ci; memset(&ci, 0, sizeof ci);
    ci.sType = RF_STRUCTURE_TYPE_NODE_CREATE_INFO;
    ci.typeName = type; ci.typeNameLength = strlen(type);
    ci.parent = parent;
    ci.classes = classes; ci.classesLength = classes ? strlen(classes) : 0;
    ci.style = css; ci.styleLength = css ? strlen(css) : 0;
    ci.text = text; ci.textLength = text ? strlen(text) : 0;
    return rfCreateNode(ctx, &ci, out);
}
/* endregion */

/* region: c-setup */
static const char* MARKUP =
    "<box style='flex-direction: column; gap: 8; padding: 16; background-color: #1d1f23; color: #d8dbe0'>"
    "  <style> .btn { align-self: flex-start; padding: 6 14; border-radius: 4; background-color: #383b42 } </style>"
    "  <text id='title'>{title} ({len(files)} files)</text>"
    "  <repeat each={files} style='flex-direction: column'><text text={item.name}/></repeat>"
    "  <canvas src='plot' style='height: 60; background-color: #111317'/>"
    "</box>";

/* Load markup, style it, fill its data, and add a button made in code. */
static int setup(RfContext ctx, RfNode* root, RfNode* button) {
    CHECK(rfLoadMarkup(ctx, MARKUP, strlen(MARKUP), root)); /* RF_ERROR_PARSE: read the text with rfGetLastError */
    CHECK(rfSetRoot(ctx, *root));

    const char* css = ".btn:hover { background-color: #454953 }";
    CHECK(rfSetStylesheet(ctx, "theme", 5, css, strlen(css))); /* same name again: replace it */

    /* the state is in signals: a value and a list, written as one step.
       The markup reads them in braces; only their readers change. */
    RfField f1[1] = { { "name", 4, string_value("main.c") } };
    RfField f2[1] = { { "name", 4, string_value("renderfi.h") } };
    RfRow rows[2] = { { "a", 1, f1, 1 }, { "b", 1, f2, 1 } };
    RfSignalWrite writes[2] = {
        { .sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE, .op = RF_SIGNAL_OP_SET, .path = "title", .pathLength = 5, .value = string_value("Hello from C") },
        { .sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE, .op = RF_SIGNAL_OP_SET_LIST, .path = "files", .pathLength = 5, .pRows = rows, .rowCount = 2 },
    };
    CHECK(rfWriteSignals(ctx, writes, 2));

    /* markup gives no handles to its nodes: keep the handles of nodes you make yourself */
    CHECK(make(ctx, *root, "box", "btn", NULL, NULL, button));
    CHECK(set(ctx, *button, "on-click", "go"));
    RfNode label;
    CHECK(make(ctx, *button, "text", NULL, NULL, "Go", &label));
    return 0;
}
/* endregion */

/* region: c-signals */
/* Signals are the state by name. A value that follows from other values is a
   computed signal: an expression, with no code and no list of dependencies.
   A watch runs code when a signal changed: for work outside the UI. */
static int saves = 0;
static void on_total(void* user, const RfSignalChange* change) {
    (void)user;
    if (change->value.type != RF_VALUE_TYPE_NULL) saves++; /* here an app saves, or sends a request */
}

static int signals(RfContext ctx) {
    const char* expr = "cart.price * cart.qty";
    RfSignalWrite writes[3] = {
        { .sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE, .op = RF_SIGNAL_OP_SET, .path = "cart.price", .pathLength = 10, .value = { .type = RF_VALUE_TYPE_FLOAT, .number = { 2.5 } } },
        { .sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE, .op = RF_SIGNAL_OP_SET, .path = "cart.qty", .pathLength = 8, .value = { .type = RF_VALUE_TYPE_INT, .integer = 2 } },
        { .sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE, .op = RF_SIGNAL_OP_DEFINE_COMPUTED, .path = "cart.total", .pathLength = 10, .value = string_value(expr) },
    };
    CHECK(rfWriteSignals(ctx, writes, 3)); /* one step: a frame never shows half of it */

    RfWatchInfo info = { .sType = RF_STRUCTURE_TYPE_WATCH_INFO, .kind = RF_WATCH_KIND_PATH, .text = "cart.total", .textLength = 10 };
    RfWatch watch;
    CHECK(rfCreateWatch(ctx, &info, on_total, NULL, &watch));

    RfValue total; memset(&total, 0, sizeof total);
    CHECK(rfGetSignal(ctx, "cart.total", 10, &total)); /* computed now: 5 */
    if (total.integer != 5) { fprintf(stderr, "cart.total is %lld\n", (long long)total.integer); return 1; }

    RfSignalWrite more = { .sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE, .op = RF_SIGNAL_OP_SET, .path = "cart.qty", .pathLength = 8, .value = { .type = RF_VALUE_TYPE_INT, .integer = 4 } };
    CHECK(rfWriteSignals(ctx, &more, 1));
    CHECK(rfUpdate(ctx, 480.0f, 300.0f)); /* the readers follow here, and the watch is called once */
    if (saves != 1) { fprintf(stderr, "the watch ran %d times\n", saves); return 1; }
    CHECK(rfDestroyWatch(ctx, watch));
    return 0;
}
/* endregion */

/* region: c-media */
/* A media signal: media.phone is true while the window is narrow (the web's
   window.matchMedia). The markup reads it; a watch with no callback queues
   one change per change, for rfNextSignalChange. */
static int media(RfContext ctx) {
    RfMediaSignalInfo info = { .sType = RF_STRUCTURE_TYPE_MEDIA_SIGNAL_INFO, .name = "phone", .nameLength = 5, .query = "(width < 600px)", .queryLength = 15 };
    CHECK(rfSetMediaSignal(ctx, &info));
    CHECK(rfUpdate(ctx, 1000.0f, 600.0f));
    RfWatchInfo w = { .sType = RF_STRUCTURE_TYPE_WATCH_INFO, .kind = RF_WATCH_KIND_PATH, .text = "media.phone", .textLength = 11 };
    RfWatch watch;
    CHECK(rfCreateWatch(ctx, &w, NULL, NULL, &watch));
    CHECK(rfUpdate(ctx, 400.0f, 600.0f)); /* narrow: one change */
    CHECK(rfUpdate(ctx, 380.0f, 600.0f)); /* still narrow: none */
    RfSignalChange change;
    int changes = 0;
    while (rfNextSignalChange(ctx, &change) == RF_SUCCESS) changes++;
    if (changes != 1 || change.value.integer != 1) { fprintf(stderr, "media.phone changed %d times\n", changes); return 1; }
    RfBool32 wide = 1;
    CHECK(rfMatchMedia(ctx, "(min-width: 900px)", 18, &wide)); /* a query tested once, now */
    if (wide) { fprintf(stderr, "(min-width: 900px) holds at 380 pixels\n"); return 1; }
    if (rfMatchMedia(ctx, "(widht < 600px)", 15, &wide) != RF_ERROR_PARSE) return 1; /* rfGetLastError says where */
    CHECK(rfDestroyWatch(ctx, watch));
    return 0;
}
/* endregion */

/* region: c-input */
/* Click a node like a user, then read the actions it caused. Returns how many were named `expect`. */
static int click(RfContext ctx, RfNode node, const char* expect, int* found) {
    RfRect r;
    CHECK(rfUpdate(ctx, 480, 300)); /* input needs a layout */
    CHECK(rfGetLayout(ctx, node, &r));

    RfInputEvent e; memset(&e, 0, sizeof e);
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT; /* every struct with an sType must have it set */
    e.x = r.x + r.width / 2; e.y = r.y + r.height / 2;
    e.type = RF_INPUT_POINTER_MOVE; CHECK(rfInput(ctx, &e));
    e.type = RF_INPUT_POINTER_DOWN; e.button = RF_POINTER_BUTTON_PRIMARY; CHECK(rfInput(ctx, &e));
    e.type = RF_INPUT_POINTER_UP; CHECK(rfInput(ctx, &e));

    /* the UI never calls your code: it queues actions, and you read them */
    RfAction a;
    while (rfNextAction(ctx, &a) == RF_SUCCESS) { /* RF_EMPTY when the queue is empty */
        printf("action %.*s (event %d)\n", (int)a.nameLength, a.name, a.event); /* name: valid until the next rfInput or rfUpdate */
        if (a.nameLength == strlen(expect) && memcmp(a.name, expect, a.nameLength) == 0) (*found)++;
    }
    return 0;
}
/* endregion */

/* region: c-drop */
/* A drag from another app (a file manager) onto a node with on-drop. Feed the window's drag events as
   input; after each enter and move, rfAcceptDrop says which MIME type to accept in the window (RF_EMPTY:
   refuse). The drop action's payload is the file paths (one per line), the text, or an image's name. */
static int drop_files(RfContext ctx, RfNode root, int* dropped) {
    RfNode zone;
    CHECK(make(ctx, root, "box", NULL, "height: 40", NULL, &zone));
    CHECK(set(ctx, zone, "on-drop", "open.files"));
    CHECK(set(ctx, zone, "drop-accept", "files"));
    RfRect r;
    CHECK(rfUpdate(ctx, 480, 300));
    CHECK(rfGetLayout(ctx, zone, &r));

    RfInputEvent e; memset(&e, 0, sizeof e);
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
    e.x = r.x + r.width / 2; e.y = r.y + r.height / 2;
    const char* offered = "text/uri-list\ntext/plain"; /* the offered MIME types, one per line */
    e.type = RF_INPUT_DROP_ENTER; e.text = offered; e.textLength = strlen(offered);
    CHECK(rfInput(ctx, &e));
    const char* mime; size_t mimeLength;
    if (rfAcceptDrop(ctx, &mime, &mimeLength) != RF_SUCCESS) return 1; /* tell the window to accept this type */
    printf("accept %.*s\n", (int)mimeLength, mime);

    const char* files = "file:///home/me/notes.txt\r\n"; /* what the window delivers on drop */
    e.type = RF_INPUT_DROP; e.text = "text/uri-list"; e.textLength = 13;
    e.data = files; e.dataLength = strlen(files);
    CHECK(rfInput(ctx, &e));
    RfAction a;
    while (rfNextAction(ctx, &a) == RF_SUCCESS) {
        if (a.event == RF_ACTION_DROP && a.payload.type == RF_VALUE_TYPE_STRING) {
            printf("dropped: %.*s\n", (int)a.payload.stringLength, a.payload.string);
            (*dropped)++;
        }
    }
    return 0;
}
/* endregion */

/* region: c-draw */
/* A canvas takes a list of draw commands. An image takes pixels (premultiplied 0xAARRGGBB). */
static int draw(RfContext ctx) {
    RfDrawCommand cmds[3]; memset(cmds, 0, sizeof cmds);
    cmds[0].verb = RF_DRAW_VERB_MOVE_TO;  cmds[0].v[0] = 0;  cmds[0].v[1] = 50;
    cmds[1].verb = RF_DRAW_VERB_CUBIC_TO; cmds[1].v[0] = 80; cmds[1].v[1] = 50; cmds[1].v[2] = 120; cmds[1].v[3] = 5; cmds[1].v[4] = 300; cmds[1].v[5] = 10;
    cmds[2].verb = RF_DRAW_VERB_STROKE;   cmds[2].color = 0xFF4A8CFF; cmds[2].v[0] = 2;
    CHECK(rfSetDrawing(ctx, "plot", 4, cmds, 3));

    uint32_t pixels[4] = { 0xFFFF0000, 0xFF00FF00, 0xFF0000FF, 0xFFFFFFFF };
    CHECK(rfSetImage(ctx, "dots", 4, 2, 2, pixels, 4));
    return 0;
}
/* endregion */

/* region: c-thread */
typedef struct { RfContext ctx; RfNode parent; } Job;

/* Another thread may call functions marked `any` in the spec. Its changes are queued
   and applied together at the next rfUpdate on the owner thread. */
static void* worker(void* p) {
    Job* job = (Job*)p;
    RfNode text; /* the handle is valid at once */
    RfResult r = make(job->ctx, job->parent, "text", NULL, NULL, "added from a worker thread", &text); /* RF_QUEUED: not applied yet */
    return r == RF_QUEUED ? p : NULL;
}
/* endregion */

/* region: c-more */
/* A render target: a texture that <image src="thumb"/> shows. The node is drawn into it (UI to texture)
   before the next frame. Sizes are in device pixels. */
static int thumbnail(RfContext ctx, RfNode node) {
    CHECK(rfCreateTarget(ctx, "thumb", 5, 160, 100));
    CHECK(rfRenderNodeToTarget(ctx, "thumb", 5, node, 1.0f, 0xFF000000u));
    return 0;
}

/* Decode an image file you have in memory (PNG, JPEG, BMP, ICO, TGA, QOI, PSD, HDR, DDS) and show it in
   <image src="name"/>. RF_ERROR_PARSE on a bad file: rfGetLastError has the reason. */
static int load_image_file(RfContext ctx, const char* name, const char* path) {
    FILE* f = fopen(path, "rb");
    if (!f) return 1;
    static unsigned char buf[1 << 20];
    size_t n = fread(buf, 1, sizeof buf, f);
    fclose(f);
    CHECK(rfLoadImage(ctx, name, strlen(name), buf, n));
    return 0;
}

/* Your own widget type, usable in markup by name: a "knob" with a value property, defaults for the
   base type (size, look, a drag handler) and a role. Its events come back as actions. */
static int register_knob(RfContext ctx) {
    RfPropertyDesc props[1]; memset(props, 0, sizeof props);
    props[0].sType = RF_STRUCTURE_TYPE_PROPERTY_DESC;
    props[0].name = "value"; props[0].nameLength = 5;
    props[0].valueType = RF_VALUE_TYPE_FLOAT;
    props[0].flags = RF_PROPERTY_PAINT_BIT;
    props[0].defaultValue.type = RF_VALUE_TYPE_FLOAT; props[0].defaultValue.number[0] = 0.5;
    props[0].doc = "0 to 1"; props[0].docLength = 6;

    const char* defaults[][2] = { { "width", "24px" }, { "height", "24px" }, { "border-radius", "12" },
                                  { "background-color", "#4a8cff" }, { "on-drag", "knob.turn" }, { "role", "slider" } };
    RfField fields[6];
    for (int i = 0; i < 6; i++) { /* a string default is parsed like CSS text */
        memset(&fields[i], 0, sizeof fields[i]);
        fields[i].name = defaults[i][0]; fields[i].nameLength = strlen(defaults[i][0]);
        fields[i].value = string_value(defaults[i][1]);
    }
    RfTypeCreateInfo info; memset(&info, 0, sizeof info);
    info.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO;
    info.name = "knob"; info.nameLength = 4;
    info.base = "box"; info.baseLength = 3;
    info.doc = "A round knob."; info.docLength = 13;
    info.pProperties = props; info.propertyCount = 1;
    info.pDefaults = fields; info.defaultCount = 6;
    RfTypeId type;
    CHECK(rfRegisterType(ctx, &info, &type));
    return 0;
}
/* endregion */

/* region: c-trace */
/* Profiling: zones time your code, counters record numbers, a frame mark
   ends each frame. Get a name's id once and keep it. While tracing is off
   each call costs one branch. rfTraceSave writes Chrome trace JSON for
   ui.perfetto.dev, or (another file name) a capture the profiler loads. */
static int traced_frames(RfContext ctx, const char* path) {
    static uint32_t frame_work, items;
    if (!frame_work) {
        frame_work = rfTraceName("app.frame", 9);
        items = rfTraceName("app.items", 9);
    }
    rfTraceSetEnabled(1);
    for (int i = 0; i < 3; i++) {
        rfTraceBegin(frame_work);
        rfTraceCounter(items, 10.0 * i);
        CHECK(rfUpdate(ctx, 480, 300)); /* the engine's own zones nest inside */
        rfTraceEnd();
        rfTraceFrameMark();
    }
    CHECK(rfTraceSave(path, strlen(path)));
    rfTraceSetEnabled(0);
    return 0;
}
/* endregion */

/* region: c-tree */
/* Read the tree back: walk it, find nodes by id or CSS selector, hit test, and read boxes,
   computed values and text. A node that is not there is node 0 with RF_EMPTY. */
static int print_tree(RfContext ctx, RfNode node, int depth) {
    RfTypeId type;
    RfTypeInfo info;
    const char* name; size_t nameLength;
    CHECK(rfGetNodeType(ctx, node, &type));
    CHECK(rfGetTypeInfo(ctx, type, &info));
    CHECK(rfGetAtomName(ctx, info.name, &name, &nameLength));
    printf("%*s%.*s\n", depth * 2, "", (int)nameLength, name);
    RfNode child;
    for (RfResult r = rfGetFirstChild(ctx, node, &child); r == RF_SUCCESS; r = rfGetNextSibling(ctx, child, &child))
        if (print_tree(ctx, child, depth + 1)) return 1;
    return 0;
}

static int read_tree(RfContext ctx, RfNode root, uint32_t* rowCount) {
    CHECK(rfUpdate(ctx, 480, 300)); /* boxes, hits and computed values come from the last update */
    if (print_tree(ctx, root, 0)) return 1;

    RfNode rows[8]; uint32_t count = 8;
    const char* selector = "repeat > text";
    CHECK(rfQuerySelectorAll(ctx, 0, selector, strlen(selector), &count, rows)); /* RF_INCOMPLETE: the array was too small */
    for (uint32_t i = 0; i < count; i++) {
        const char* text; size_t length;
        CHECK(rfGetText(ctx, rows[i], &text, &length)); /* valid until the next rfGetText */
        printf("row %u: %.*s\n", (unsigned)i, (int)length, text);
    }
    *rowCount = count;
    if (count == 0) return 1;

    RfNodeBox box; /* output structs come back with sType set */
    CHECK(rfGetNodeBox(ctx, rows[0], &box));
    RfNode hit;
    CHECK(rfHitTest(ctx, box.borderBox.x + 1, box.borderBox.y + 1, &hit));
    RfValue color;
    CHECK(rfGetComputedValue(ctx, rows[0], atom(ctx, "color"), &color)); /* inherited from the root's style */
    printf("row 0 at %.0f,%.0f: hit %s, color %08x\n", box.borderBox.x, box.borderBox.y, hit == rows[0] ? "the row" : "another node", (unsigned)color.integer);
    return 0;
}
/* endregion */

/* region: c-life */
/* A script host keeps one object per node: it stores a pointer as the node's user data and frees it in
   the destroy callback, which gets the destroyed nodes in a batch at the end of rfUpdate. */
static void RF_CALL nodes_destroyed(void* userData, const RfDestroyedNode* nodes, uint32_t count) {
    int* freed = (int*)userData;
    for (uint32_t i = 0; i < count; i++) {
        if (nodes[i].userData) { free(nodes[i].userData); (*freed)++; }
    }
    /* here thread=free functions and the user data functions work; owner calls return RF_ERROR_BUSY */
}

static int life_cycle(RfContext ctx, RfNode parent, int* freed) {
    CHECK(rfSetNodesDestroyedCallback(ctx, nodes_destroyed, freed)); /* one per context */
    RfNode node;
    CHECK(make(ctx, parent, "box", NULL, NULL, NULL, &node));
    CHECK(rfSetNodeUserData(ctx, node, malloc(64))); /* your wrapper object */
    void* wrapper;
    CHECK(rfGetNodeUserData(ctx, node, &wrapper));
    CHECK(rfDestroyNode(ctx, parent)); /* the subtree goes, our node with it */
    CHECK(rfUpdate(ctx, 480, 300)); /* the callback runs here */
    return wrapper ? 0 : 1;
}
/* endregion */

/* region: c-bulk */
/* Bulk set: a node with everything it needs in one call, and many changes of a node in one call.
   Each call is checked first, so a bad part changes nothing. */
static int bulk(RfContext ctx, RfNode parent, RfNode* card) {
    /* properties by atom or by name (when `property` is 0); the value is an RfValue */
    RfPropertyValue props[2]; memset(props, 0, sizeof props);
    for (int i = 0; i < 2; i++) props[i].sType = RF_STRUCTURE_TYPE_PROPERTY_VALUE;
    props[0].name = "on-click"; props[0].nameLength = 8; props[0].value = string_value("open.card");
    props[1].property = atom(ctx, "opacity"); props[1].value = string_value("0.9");

    RfNodeCreateInfo ci; memset(&ci, 0, sizeof ci);
    ci.sType = RF_STRUCTURE_TYPE_NODE_CREATE_INFO;
    ci.typeName = "box"; ci.typeNameLength = 3;
    ci.parent = parent; /* hasInsertIndex = 1 and insertIndex = n: position n instead of the end */
    ci.id = "card"; ci.idLength = 4;
    ci.classes = "panel wide"; ci.classesLength = 10; /* separated by spaces */
    ci.style = "padding: 8px 16px; margin: 0 auto; border-radius: 6px"; ci.styleLength = strlen(ci.style);
    ci.pProperties = props; ci.propertyCount = 2; /* set after the CSS, in order */
    CHECK(rfCreateNode(ctx, &ci, card)); /* on a bad part, no node is made and rfGetLastError names it */

    /* CSS text for a node that exists, like the style attribute of HTML: one parse, shorthands work */
    const char* css = "color: #ffa040; flex: 1";
    CHECK(rfSetStyle(ctx, *card, css, strlen(css)));
    const char* bad = "color: #ff0000; width: wide";
    if (rfSetStyle(ctx, *card, bad, strlen(bad)) != RF_ERROR_INVALID_ARGUMENT) return 1; /* all or nothing: the color stays */

    /* typed values of one node in one call: one transaction */
    props[1].value = string_value("1");
    CHECK(rfSetProperties(ctx, *card, props, 2));
    return 0;
}
/* endregion */

/* region: c-batch */
/* Many changes in one call: an array of commands, applied as one transaction. A command can name a
   node made by an earlier CREATE_NODE command of the batch: nodeRef or otherRef = its index + 1. */
static int add_label(RfContext ctx, RfNode parent, RfNode* label) {
    RfCommand cmds[4]; memset(cmds, 0, sizeof cmds);
    for (int i = 0; i < 4; i++) cmds[i].sType = RF_STRUCTURE_TYPE_COMMAND;
    cmds[0].type = RF_COMMAND_CREATE_NODE; cmds[0].name = atom(ctx, "text");
    cmds[1].type = RF_COMMAND_SET_PROPERTY; cmds[1].nodeRef = 1; cmds[1].name = atom(ctx, "text");
    cmds[1].value = string_value("added in a batch");
    cmds[2].type = RF_COMMAND_SET_STYLE; cmds[2].nodeRef = 1; /* CSS text, like rfSetStyle */
    cmds[2].value = string_value("color: #8ec5ff; font-size: 14");
    cmds[3].type = RF_COMMAND_APPEND_CHILD; cmds[3].node = parent; cmds[3].otherRef = 1;
    RfNode made[4];
    CHECK(rfApplyCommands(ctx, cmds, 4, made)); /* made[0] is the new text node */
    *label = made[0];
    return 0;
}
/* endregion */

int main(void) {
    RfContextCreateInfo ci = { RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, NULL, RF_HEADER_VERSION, 0, 1 };
    RfContext ctx;
    CHECK(rfCreateContext(&ci, &ctx));
    RfNode root, button;
    if (setup(ctx, &root, &button)) return 1;
    if (draw(ctx)) return 1;
    if (signals(ctx)) return 1;
    if (media(ctx)) return 1;
    CHECK(rfUpdate(ctx, 480.0f, 300.0f));
    int found = 0;
    if (click(ctx, button, "go", &found)) return 1;
    if (found != 1) { fprintf(stderr, "the click made no action\n"); return 1; }
    int dropped = 0;
    if (drop_files(ctx, root, &dropped)) return 1;
    if (dropped != 1) { fprintf(stderr, "the drop made no action\n"); return 1; }
    uint32_t rows = 0;
    if (read_tree(ctx, root, &rows)) return 1;
    if (rows != 2) { fprintf(stderr, "expected 2 rows, found %u\n", (unsigned)rows); return 1; }
    RfNode label, panel;
    if (add_label(ctx, root, &label)) return 1;
    RfNode card;
    if (bulk(ctx, root, &card)) return 1;
    CHECK(make(ctx, 0, "box", NULL, NULL, NULL, &panel));
    int freed = 0;
    if (life_cycle(ctx, panel, &freed)) return 1;
    if (freed != 1) { fprintf(stderr, "the destroy callback freed %d wrappers\n", freed); return 1; }

    pthread_t th;
    Job job = { ctx, root };
    pthread_create(&th, NULL, worker, &job);
    void* queued = NULL;
    pthread_join(th, &queued);
    if (!queued) { fprintf(stderr, "the worker was not queued\n"); return 1; }

    const char* out = "out/guide_c.png";
    RfRenderToImageInfo ri = { .sType = RF_STRUCTURE_TYPE_RENDER_TO_IMAGE_INFO, .path = out, .pathLength = strlen(out), .width = 480, .height = 300 };
    CHECK(rfRenderToImage(ctx, &ri, NULL, NULL)); /* updates first: the worker's node is in the picture */
    printf("wrote %s\n", out);
    if (thumbnail(ctx, root)) return 1;
    if (load_image_file(ctx, "snap", out)) return 1; /* the PNG we just wrote */
    if (register_knob(ctx)) return 1;
    if (traced_frames(ctx, "out/guide_c_trace.json")) return 1;
    printf("wrote out/guide_c_trace.json\n");
    const char* knob_markup = "<knob id='gain' value='0.8'/>";
    RfNode knob;
    CHECK(rfLoadMarkup(ctx, knob_markup, strlen(knob_markup), &knob));
    rfDestroyContext(ctx);
    return 0;
}

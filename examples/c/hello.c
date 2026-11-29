/* renderfi from C: reflection, building a tree, a worker thread, headless PNG.
 * Build: scripts/build_c_example.sh */
#include <renderfi/renderfi.h>
#include <pthread.h>
#include <stdio.h>
#include <string.h>

#define CHECK(x) do { RfResult r_ = (x); if (r_ < 0) { fprintf(stderr, "%s:%d %s -> %d\n", __FILE__, __LINE__, #x, r_); return 1; } } while (0)

static RfAtom atom(RfContext ctx, const char* s) { return rfIntern(ctx, s, strlen(s)); }

static RfValue str(const char* s) {
    RfValue v; memset(&v, 0, sizeof v);
    v.type = RF_VALUE_TYPE_STRING; v.string = s; v.stringLength = strlen(s);
    return v;
}

static RfResult set(RfContext ctx, RfNode n, const char* prop, const char* value) {
    RfValue v = str(value);
    return rfSetProperty(ctx, n, atom(ctx, prop), &v);
}

/* One call makes a node with its parent, CSS and text (RfNodeCreateInfo has more: id, classes, properties).
   Everything is checked first: when a part is bad, no node is made. */
static RfResult make(RfContext ctx, RfNode parent, const char* type, const char* css, const char* text, RfNode* out) {
    RfNodeCreateInfo ci; memset(&ci, 0, sizeof ci);
    ci.sType = RF_STRUCTURE_TYPE_NODE_CREATE_INFO;
    ci.typeName = type; ci.typeNameLength = strlen(type);
    ci.parent = parent;
    ci.style = css; ci.styleLength = css ? strlen(css) : 0;
    ci.text = text; ci.textLength = text ? strlen(text) : 0;
    return rfCreateNode(ctx, &ci, out);
}

typedef struct { RfContext ctx; RfNode parent; } Job;

/* Runs on another thread: changes are queued and applied at the next rfUpdate. */
static void* worker(void* p) {
    Job* job = (Job*)p;
    RfNode n;
    RfResult r = make(job->ctx, job->parent, "text", "color: #ffa040", "Added from a worker thread (queued, applied atomically)", &n);
    printf("worker create: %s\n", r == RF_QUEUED ? "RF_QUEUED" : "unexpected");
    return NULL;
}

typedef struct { RfContext ctx; RfNode parent; RfNode made; RfResult known, unknown, reg; } TypeJob;

/* Another thread makes a node of a type registered at runtime: every thread
   sees the types registered so far. Registering is for the owner thread. */
static void* knob_worker(void* p) {
    TypeJob* job = (TypeJob*)p;
    job->known = make(job->ctx, job->parent, "knob", NULL, NULL, &job->made);
    RfNode none;
    job->unknown = make(job->ctx, 0, "no-such-type", NULL, NULL, &none);
    RfTypeCreateInfo tci;
    memset(&tci, 0, sizeof tci);
    tci.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO;
    tci.name = "late"; tci.nameLength = 4;
    job->reg = rfRegisterType(job->ctx, &tci, NULL);
    return NULL;
}

int main(void) {
    RfContextCreateInfo ci = { RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, NULL, RF_HEADER_VERSION, 0, 1 };
    RfContext ctx;
    CHECK(rfCreateContext(&ci, &ctx));
    uint32_t v = rfGetApiVersion();
    printf("renderfi %u.%u.%u\n", RF_VERSION_MAJOR(v), RF_VERSION_MINOR(v), RF_VERSION_PATCH(v));

    /* runtime reflection: list every type and its own property count */
    uint32_t count = 0;
    CHECK(rfEnumerateTypes(ctx, &count, NULL));
    RfTypeId types[16];
    if (count > 16) count = 16;
    CHECK(rfEnumerateTypes(ctx, &count, types));
    for (uint32_t i = 0; i < count; i++) {
        RfTypeInfo ti; memset(&ti, 0, sizeof ti); ti.sType = RF_STRUCTURE_TYPE_TYPE_INFO;
        CHECK(rfGetTypeInfo(ctx, types[i], &ti));
        const char* name; size_t len;
        CHECK(rfGetAtomName(ctx, ti.name, &name, &len));
        printf("type %.*s: %u properties - %s\n", (int)len, name, ti.propertyCount, ti.doc);
    }

    RfNode root, title, body;
    CHECK(make(ctx, 0, "box", "flex-direction: column; padding: 24; gap: 12; background-color: #1d1f23", NULL, &root));
    CHECK(make(ctx, root, "text", "font-size: 28; font-weight: bold", "Hello from C", &title));
    CHECK(make(ctx, root, "text", NULL, "Every declaration this program uses was generated from spec/renderfi.rfspec.", &body));
    CHECK(rfSetRoot(ctx, root));

    /* errors are values, not crashes */
    RfResult bad = set(ctx, root, "flex-direction", "diagonal");
    printf("bad value -> %d (RF_ERROR_TYPE_MISMATCH = %d)\n", bad, RF_ERROR_TYPE_MISMATCH);

    /* markup with a data list: rows are built from the template by key */
    const char* list_markup =
        "<box style=\"flex-direction: column; gap: 4\">"
        "  <repeat each={files} style=\"flex-direction: column\">"
        "    <text text={item.name} color={item.color}/>"
        "  </repeat>"
        "</box>";
    RfNode list;
    CHECK(rfLoadMarkup(ctx, list_markup, strlen(list_markup), &list));
    CHECK(rfAppendChild(ctx, root, list));
    RfField f1[2] = { { "name", 4, str("main.c") }, { "color", 5, str("#8ec5ff") } };
    RfField f2[2] = { { "name", 4, str("renderfi.h") }, { "color", 5, str("#ffa040") } };
    RfRow rows[2] = { { "a", 1, f1, 2 }, { "b", 1, f2, 2 } };
    RfSignalWrite files = { .sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE, .op = RF_SIGNAL_OP_SET_LIST, .path = "files", .pathLength = 5, .pRows = rows, .rowCount = 2 };
    CHECK(rfWriteSignals(ctx, &files, 1));

    /* errors carry readable diagnostics */
    RfNode bad_node;
    if (rfLoadMarkup(ctx, "<box><nope/></box>", 18, &bad_node) == RF_ERROR_PARSE) {
        const char* msg; size_t len;
        rfGetLastError(ctx, &msg, &len);
        printf("markup error: %.*s\n", (int)len, msg);
    }

    pthread_t th;
    Job job = { ctx, root };
    pthread_create(&th, NULL, worker, &job);
    pthread_join(th, NULL);

    CHECK(rfUpdate(ctx, 640, 300));
    RfRect r;
    CHECK(rfGetLayout(ctx, body, &r));
    printf("body text at %.0f,%.0f size %.0fx%.0f\n", r.x, r.y, r.width, r.height);

    RfValue got;
    CHECK(rfGetProperty(ctx, title, atom(ctx, "font-size"), &got));
    printf("title font-size = %.0f\n", got.number[0]);

    /* a render target: a texture that <image src="thumb"/> would show. The
       title is drawn into it (UI to texture) before the next frame. */
    CHECK(rfCreateTarget(ctx, "thumb", 5, 128, 32));
    CHECK(rfResizeTarget(ctx, "thumb", 5, 256, 64));
    CHECK(rfRenderNodeToTarget(ctx, "thumb", 5, title, 2.0f, 0xFF000000u));
    if (rfResizeTarget(ctx, "nope", 4, 8, 8) != RF_ERROR_INVALID_ARGUMENT) return 1;

    const char* out = "out/hello_c.png";
    /* the format comes from the extension; fields left out are 0 (scale 1, quality 90) */
    RfRenderToImageInfo ri = { .sType = RF_STRUCTURE_TYPE_RENDER_TO_IMAGE_INFO, .path = out, .pathLength = strlen(out), .width = 640, .height = 300 };
    CHECK(rfRenderToImage(ctx, &ri, NULL, NULL));
    printf("wrote %s\n", out);
    /* no path: the bytes come back, valid until the next rfRenderToImage */
    RfRenderToImageInfo mem = { .sType = RF_STRUCTURE_TYPE_RENDER_TO_IMAGE_INFO, .format = RF_IMAGE_FORMAT_JPEG, .quality = 80, .width = 640, .height = 300 };
    const uint8_t* bytes = NULL;
    size_t size = 0;
    CHECK(rfRenderToImage(ctx, &mem, &bytes, &size));
    printf("a JPEG of %zu bytes in memory\n", size);
    if (size < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8) {
        fprintf(stderr, "not a JPEG\n");
        return 1;
    }
    CHECK(rfDestroyTarget(ctx, "thumb", 5));

    /* A widget type of our own, usable in markup by name: a "knob" with a
       value property, a default size and style, and a drag handler. */
    RfPropertyDesc knob_props[1] = {{0}};
    knob_props[0].sType = RF_STRUCTURE_TYPE_PROPERTY_DESC;
    knob_props[0].name = "value"; knob_props[0].nameLength = 5;
    knob_props[0].valueType = RF_VALUE_TYPE_FLOAT;
    knob_props[0].flags = RF_PROPERTY_PAINT_BIT;
    knob_props[0].defaultValue.type = RF_VALUE_TYPE_FLOAT;
    knob_props[0].defaultValue.number[0] = 0.5;
    knob_props[0].doc = "0..1"; knob_props[0].docLength = 4;
    const char* knob_defaults[][2] = { { "width", "24px" }, { "height", "24px" }, { "border-radius", "12" },
                                       { "background-color", "#4a8cff" }, { "on-drag", "knob.turn" }, { "role", "slider" } };
    RfField fields[6];
    for (int i = 0; i < 6; i++) {
        fields[i].name = knob_defaults[i][0];
        fields[i].nameLength = strlen(knob_defaults[i][0]);
        memset(&fields[i].value, 0, sizeof fields[i].value);
        fields[i].value.type = RF_VALUE_TYPE_STRING;
        fields[i].value.string = knob_defaults[i][1];
        fields[i].value.stringLength = strlen(knob_defaults[i][1]);
    }
    RfTypeCreateInfo tci;
    memset(&tci, 0, sizeof tci);
    tci.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO;
    tci.name = "knob"; tci.nameLength = 4;
    tci.base = "box"; tci.baseLength = 3;
    tci.doc = "A round knob made in C."; tci.docLength = strlen(tci.doc);
    tci.pProperties = knob_props; tci.propertyCount = 1;
    tci.pDefaults = fields; tci.defaultCount = 6;
    RfTypeId knob_type;
    CHECK(rfRegisterType(ctx, &tci, &knob_type));
    const char* knob_markup = "<knob id=\"gain\" value=\"0.8\"/>";
    RfNode knob;
    CHECK(rfLoadMarkup(ctx, knob_markup, strlen(knob_markup), &knob));
    RfValue kv;
    CHECK(rfGetProperty(ctx, knob, rfIntern(ctx, "value", 5), &kv));
    printf("knob registered from C: value = %.1f\n", kv.number[0]);

    /* a worker thread makes a knob too */
    TypeJob tj = { ctx, root, 0, 0, 0, 0 };
    pthread_create(&th, NULL, knob_worker, &tj);
    pthread_join(th, NULL);
    if (tj.known != RF_QUEUED || tj.unknown != RF_ERROR_UNKNOWN_TYPE || tj.reg != RF_ERROR_WRONG_THREAD) {
        fprintf(stderr, "worker: create %d, unknown type %d, register %d\n", tj.known, tj.unknown, tj.reg);
        return 1;
    }
    CHECK(rfUpdate(ctx, 640, 360));
    RfRect kr;
    CHECK(rfGetLayout(ctx, tj.made, &kr));
    if (kr.width != 24 || kr.height != 24) {
        fprintf(stderr, "the worker's knob is %g x %g\n", kr.width, kr.height);
        return 1;
    }
    printf("knob made on a worker thread: %g x %g\n", kr.width, kr.height);

    rfDestroyContext(ctx);
    return 0;
}

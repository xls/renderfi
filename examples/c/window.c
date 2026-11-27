/* A windowed renderfi app in C: a real window (GPU, or the CPU renderer),
 * rf-widgets (a button and a slider), and the run loop.
 *
 * Build and run: scripts/build_c_example.sh window
 * RF_AUTOCLOSE_MS=2000 closes it after two seconds; RF_RENDERER=cpu forces
 * the CPU renderer; RF_PLATFORM=headless runs it without a screen. */
#include <renderfi/renderfi.h>
#include <stdio.h>
#include <string.h>

#define CHECK(x) do { RfResult r_ = (x); if (r_ < 0) { fprintf(stderr, "%s:%d %s -> %d\n", __FILE__, __LINE__, #x, r_); return 1; } } while (0)

/* region: c-window-app */
static const char* MARKUP =
    "<box style='flex-direction: column; gap: 12; padding: 20; background-color: #1d1f23; color: #d8dbe0'>"
    "  <text id='title' style='font-size: 20'>Hello from C</text>"
    "  <button on-click='add' style='align-self: flex-start; padding: 6 14'><text>Add one</text></button>"
    "  <text id='count'>Clicked 0 times</text>"
    "  <slider id='volume' max='100' value='25' on-change='volume' style='width: 240'/>"
    "  <text id='level'>Volume 25</text>"
    "</box>";

typedef struct { RfContext ctx; int clicks; } App;

static RfAtom atom(RfContext ctx, const char* s) { return rfIntern(ctx, s, strlen(s)); }

static RfNode node(RfContext ctx, const char* id) {
    RfNode n = 0;
    rfGetNodeById(ctx, id, strlen(id), &n);
    return n;
}

static void set_text(RfContext ctx, const char* id, const char* text) {
    RfValue v; memset(&v, 0, sizeof v);
    v.type = RF_VALUE_TYPE_STRING; v.string = text; v.stringLength = strlen(text);
    rfSetProperty(ctx, node(ctx, id), atom(ctx, "text"), &v);
}

/* Called once per turn of rfRun: read the actions, change the UI. */
static RfBool32 frame(void* user, RfApp app) {
    App* a = (App*)user;
    RfAction act;
    while (rfNextAction(a->ctx, &act) == RF_SUCCESS) {
        char text[64];
        if (act.nameLength == 3 && memcmp(act.name, "add", 3) == 0) {
            snprintf(text, sizeof text, "Clicked %d times", ++a->clicks);
            set_text(a->ctx, "count", text);
        } else if (act.nameLength == 6 && memcmp(act.name, "volume", 6) == 0) {
            RfValue v;
            rfGetProperty(a->ctx, act.node, atom(a->ctx, "value"), &v);
            snprintf(text, sizeof text, "Volume %.0f", v.number[0]);
            set_text(a->ctx, "level", text);
        }
    }
    RfAppEvent e;
    while (rfNextAppEvent(app, &e) == RF_SUCCESS) {
        if (e.type == RF_APP_EVENT_RESIZED) printf("window: %ux%u at scale %.2f\n", e.width, e.height, e.scale);
    }
    return 1; /* 0 would end rfRun */
}
/* endregion */

int main(void) {
    /* region: c-window-main */
    RfAppCreateInfo ai; memset(&ai, 0, sizeof ai);
    ai.sType = RF_STRUCTURE_TYPE_APP_CREATE_INFO;
    ai.apiVersion = RF_HEADER_VERSION;
    ai.name = "Hello"; ai.nameLength = 5;
    ai.id = "org.renderfi.hello"; ai.idLength = 18;
    ai.renderer = RF_RENDERER_PREFERENCE_AUTO;
    RfApp app;
    CHECK(rfCreateApp(&ai, &app));

    RfContextCreateInfo ci = { RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, NULL, RF_HEADER_VERSION, 0, 1 };
    RfContext ctx;
    CHECK(rfCreateContext(&ci, &ctx));
    CHECK(rfEnableWidgets(ctx)); /* <button>, <slider>, <select>, <tree-view>, ... */
    RfNode root;
    CHECK(rfLoadMarkup(ctx, MARKUP, strlen(MARKUP), &root));
    CHECK(rfSetRoot(ctx, root));

    RfWindowCreateInfo wi; memset(&wi, 0, sizeof wi);
    wi.sType = RF_STRUCTURE_TYPE_WINDOW_CREATE_INFO;
    wi.context = ctx;
    wi.title = "renderfi from C"; wi.titleLength = strlen(wi.title);
    wi.width = 480; wi.height = 320;
    wi.resizable = 1; wi.decorations = 1;
    wi.quitOnClose = 1; /* the close button ends rfRun */
    RfWindow window;
    CHECK(rfCreateWindow(app, &wi, &window));
    RfWindowState st; memset(&st, 0, sizeof st);
    st.sType = RF_STRUCTURE_TYPE_WINDOW_STATE;
    CHECK(rfGetWindowState(window, &st));
    printf("window open, drawn by the %s\n", st.gpu ? "GPU" : "CPU");

    App a = { ctx, 0 };
    CHECK(rfRun(app, frame, &a)); /* sleeps while nothing changes */

    rfDestroyWindow(window);
    rfDestroyContext(ctx);
    rfDestroyApp(app);
    /* endregion */
    return 0;
}

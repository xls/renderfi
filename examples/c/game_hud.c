/* The game HUD of examples/game_hud, from C, in the game's own loop:
 * rfPollEvents and rfRenderWindow instead of rfRun.
 *
 * Each turn the game reads events and actions, moves its world in fixed
 * ticks of 1/60 s, draws its scene (a spinning star on a <canvas>, under
 * the HUD), copies its state into the HUD and draws the window.
 *
 * Build and run: scripts/build_c_example.sh game_hud
 * It works with the slimmest library too (no widgets, no tools):
 *   cargo build --release -p rf-capi --no-default-features --features default-fonts,animations
 * RF_AUTOCLOSE_MS=3000 closes it; RF_PLATFORM=headless runs it without a screen.
 *
 * The Rust version (examples/game_hud) adds the cooldown dial, a native
 * widget; here the cooldowns are plain bars. */
#include <renderfi/renderfi.h>
#include <math.h>
#include <stdio.h>
#include <string.h>
#include <time.h>

#define CHECK(x) do { RfResult r_ = (x); if (r_ < 0) { fprintf(stderr, "%s:%d %s -> %d\n", __FILE__, __LINE__, #x, r_); return 1; } } while (0)
#define TICK (1.0 / 60.0)

static const char* MARKUP =
    "<box style='width: 100%; height: 100%; color: #e8ecf2'>"
    "  <style>"
    "    .panel { padding: 10; border-radius: 6; background-color: #0b0f16b0; gap: 4 }"
    "    .bar { height: 10; border-radius: 5; background-color: #ffffff18; overflow: hidden }"
    "    .fill { height: 100%; border-radius: 5; background-color: #e5484d; transition: width 0.25s }"
    "    .cool { height: 100%; background-color: #3d7bd9 }"
    "    .btn { padding: 6 12; border-radius: 5; background-color: #ffffff14; cursor: pointer }"
    "    .btn:hover { background-color: #3d7bd9 }"
    "  </style>"
    "  <canvas src='scene' style='position: absolute; left: 0; top: 0; width: 100%; height: 100%'/>"
    "  <box class='panel' style='position: absolute; left: 16; top: 16; width: 240'>"
    "    <text style='font-size: 11; color: #8b95a5'>HEALTH</text>"
    "    <box class='bar'><box id='health' class='fill' style='width: 100%'/></box>"
    "  </box>"
    "  <box class='panel' style='position: absolute; left: 16; bottom: 16; width: 200'>"
    "    <text style='font-size: 11; color: #8b95a5'>ABILITY (click to use)</text>"
    "    <box class='bar' on-click='ability'><box id='cool' class='cool' style='width: 100%'/></box>"
    "  </box>"
    "  <box class='panel' style='position: absolute; right: 16; bottom: 16; flex-direction: row; align-items: baseline; gap: 6'>"
    "    <text id='ammo' style='font-size: 30; font-weight: bold'>30</text><text>/ 90</text>"
    "    <box class='btn' on-click='fire'><text>Fire</text></box>"
    "    <box class='btn' on-click='quit'><text>Quit</text></box>"
    "  </box>"
    "</box>";

typedef struct { double time, health, cooldown, spin; int ammo; unsigned seed; } Game;

static double now_seconds(void) {
    struct timespec t;
    timespec_get(&t, TIME_UTC);
    return (double)t.tv_sec + t.tv_nsec * 1e-9;
}

static double rnd(Game* g) { g->seed = g->seed * 1664525u + 1013904223u; return (g->seed >> 8) / 16777216.0; }

static void tick(Game* g) {
    g->time += TICK;
    g->spin += TICK * 0.9;
    g->cooldown = fmin(1.0, g->cooldown + TICK / 4.0);
    if (rnd(g) < TICK * 0.8) g->health = fmax(5.0, g->health - 6.0 - rnd(g) * 14.0);
    g->health = fmin(100.0, g->health + TICK * 2.5);
}

static RfNode node(RfContext ctx, const char* id) { RfNode n = 0; rfGetNodeById(ctx, id, strlen(id), &n); return n; }
static RfAtom atom(RfContext ctx, const char* s) { return rfIntern(ctx, s, strlen(s)); }

static void set_percent(RfContext ctx, RfNode n, double percent) {
    RfValue v; memset(&v, 0, sizeof v);
    v.type = RF_VALUE_TYPE_LENGTH; v.unit = RF_LENGTH_UNIT_PERCENT; v.number[0] = percent;
    rfSetProperty(ctx, n, atom(ctx, "width"), &v);
}

static void set_text(RfContext ctx, RfNode n, const char* text) {
    RfValue v; memset(&v, 0, sizeof v);
    v.type = RF_VALUE_TYPE_STRING; v.string = text; v.stringLength = strlen(text);
    rfSetProperty(ctx, n, atom(ctx, "text"), &v);
}

/* The game's scene: a dark sky and a spinning star, as canvas commands. */
static void draw_scene(RfContext ctx, float w, float h, double spin) {
    RfDrawCommand c[16]; memset(c, 0, sizeof c);
    int n = 0;
    c[n].verb = RF_DRAW_VERB_FILL_RECT; c[n].color = 0xFF0B1230; c[n].v[2] = w; c[n].v[3] = h; n++;
    float cx = w / 2, cy = h / 2, r = (w < h ? w : h) * 0.22f;
    for (int i = 0; i < 10; i++) {
        double a = spin + i * 3.14159265 / 5;
        float rr = i % 2 ? r * 0.45f : r;
        c[n].verb = i ? RF_DRAW_VERB_LINE_TO : RF_DRAW_VERB_MOVE_TO;
        c[n].v[0] = cx + rr * (float)sin(a); c[n].v[1] = cy - rr * (float)cos(a); n++;
    }
    c[n].verb = RF_DRAW_VERB_CLOSE; n++;
    c[n].verb = RF_DRAW_VERB_FILL; c[n].color = 0xFFF2C14E; n++;
    rfSetDrawing(ctx, "scene", 5, c, (size_t)n);
}

int main(void) {
    /* region: c-features */
    RfFeatureFlags features = 0;
    rfGetFeatures(&features);
    if (!(features & RF_FEATURE_WIDGETS_BIT)) {
        /* a slim library: rfEnableWidgets returns RF_ERROR_FEATURE_NOT_PRESENT */
        printf("built without rf-widgets: the HUD uses plain elements only\n");
    }
    /* endregion */

    RfAppCreateInfo ai; memset(&ai, 0, sizeof ai);
    ai.sType = RF_STRUCTURE_TYPE_APP_CREATE_INFO;
    ai.apiVersion = RF_HEADER_VERSION;
    ai.name = "Game HUD"; ai.nameLength = strlen(ai.name);
    ai.id = "org.renderfi.game-hud"; ai.idLength = strlen(ai.id);
    ai.renderer = RF_RENDERER_PREFERENCE_AUTO;
    RfApp app;
    CHECK(rfCreateApp(&ai, &app));
    RfContextCreateInfo ci = { RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, NULL, RF_HEADER_VERSION, 0, 1 };
    RfContext ctx;
    CHECK(rfCreateContext(&ci, &ctx));
    RfNode root;
    CHECK(rfLoadMarkup(ctx, MARKUP, strlen(MARKUP), &root));
    CHECK(rfSetRoot(ctx, root));

    RfWindowCreateInfo wi; memset(&wi, 0, sizeof wi);
    wi.sType = RF_STRUCTURE_TYPE_WINDOW_CREATE_INFO;
    wi.context = ctx;
    wi.title = "Game HUD (C)"; wi.titleLength = strlen(wi.title);
    wi.width = 960; wi.height = 600;
    wi.resizable = 1; wi.decorations = 1; wi.quitOnClose = 1;
    RfWindow window;
    CHECK(rfCreateWindow(app, &wi, &window));

    Game g = { 0, 100, 1, 0, 30, 12345 };
    RfNode health = node(ctx, "health"), cool = node(ctx, "cool"), ammo = node(ctx, "ammo");
    float w = 960, h = 600;
    double start = now_seconds(), simulated = 0;
    for (;;) {
        /* 1. events: wait at most until the next frame */
        if (rfPollEvents(app, 16000000ull) == RF_EMPTY) break; /* quit, closed, RF_AUTOCLOSE_MS */
        RfAppEvent e;
        while (rfNextAppEvent(app, &e) == RF_SUCCESS)
            if (e.type == RF_APP_EVENT_RESIZED) { w = (float)e.width; h = (float)e.height; }
        RfAction act;
        while (rfNextAction(ctx, &act) == RF_SUCCESS) {
            if (act.nameLength == 4 && memcmp(act.name, "quit", 4) == 0) rfQuit(app);
            if (act.nameLength == 4 && memcmp(act.name, "fire", 4) == 0 && g.ammo > 0) g.ammo--;
            if (act.nameLength == 7 && memcmp(act.name, "ability", 7) == 0 && g.cooldown >= 1.0) g.cooldown = 0;
        }
        /* 2. fixed ticks */
        double elapsed = now_seconds() - start;
        while (simulated + TICK <= elapsed) { tick(&g); simulated += TICK; }
        /* 3. the scene under the HUD, 4. the HUD from the game's state */
        draw_scene(ctx, w, h, g.spin);
        set_percent(ctx, health, g.health);
        set_percent(ctx, cool, g.cooldown * 100.0);
        char text[16];
        snprintf(text, sizeof text, "%d", g.ammo);
        set_text(ctx, ammo, text);
        /* 5. the frame */
        rfRenderWindow(window);
    }
    rfDestroyWindow(window);
    rfDestroyContext(ctx);
    rfDestroyApp(app);
    return 0;
}

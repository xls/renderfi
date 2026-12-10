/* The game HUD of examples/game_hud, from C, in the game's own loop:
 * rfPollEvents and rfRenderWindow instead of rfRun.
 *
 * It loads the same markup and stylesheet as the Rust version
 * (examples/game_hud/src/hud.rfml and hud.css) and registers the same
 * native widget, the cooldown dial, with a paint callback in C. Each turn
 * the game reads keys and actions, moves its world in fixed ticks of
 * 1/60 s, draws its scene (a grid floor on a <canvas> under the HUD),
 * copies its state into the HUD and draws the window.
 *
 * Build and run from the top of the repository (it reads the two files):
 *   scripts/build_c_example.sh game_hud
 * It works with the slimmest library too (no widgets, no tools):
 *   cargo build --release -p rf-capi --no-default-features --features default-fonts,animations
 * RF_AUTOCLOSE_MS=3000 closes it; RF_PLATFORM=headless runs it without a screen;
 * out/game_hud_c --image out/game_hud_c.png saves one picture (any format
 * rfRenderToImage knows: .png, .jpg, .bmp) and ends.
 *
 * This is the HUD over a scripted demo, not the game: the game itself
 * (moving, aiming, enemies, waves, pickups, the inventory, game over) is
 * only in the Rust version (examples/game_hud/src/game.rs).
 *
 * Keys: Escape pauses (Up, Down and Enter work the menu), Q E and Space
 * use the abilities, F fires. To stay short, the C version drives the
 * shield, health, ammo, dials, compass and pause menu. */
#include <renderfi/renderfi.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#define CHECK(x) do { RfResult r_ = (x); if (r_ < 0) { fprintf(stderr, "%s:%d %s -> %d\n", __FILE__, __LINE__, #x, r_); return 1; } } while (0)
#define TICK (1.0 / 60.0)
#define PI 3.14159265f
#define HUD_DIR "examples/game_hud/src/"
#define ACCENT 0xFF5CE1E6u

static const double COOLDOWNS[3] = { 2.0, 5.0, 12.0 };
static const char* MENU[3] = { "resume", "restart", "quit" };

typedef struct {
    double time, health, shield, since_damage, reload, since_used[3], heading;
    int clip, reserve, paused, menu;
    unsigned seed;
} Game;

static void new_game(Game* g) {
    memset(g, 0, sizeof *g);
    g->health = g->shield = 100; g->since_damage = 10;
    g->clip = 30; g->reserve = 120; g->seed = 12345;
    for (int i = 0; i < 3; i++) g->since_used[i] = COOLDOWNS[i];
}

static double now_seconds(void) {
    struct timespec t;
    timespec_get(&t, TIME_UTC);
    return (double)t.tv_sec + t.tv_nsec * 1e-9;
}

static double rnd(Game* g) { g->seed = g->seed * 1664525u + 1013904223u; return (g->seed >> 8) / 16777216.0; }

static void fire(Game* g) {
    if (g->paused || g->reload > 0) return;
    if (--g->clip <= 0) { g->clip = 0; g->reload = 1.4; }
}

static void tick(Game* g) {
    if (g->paused) return;
    g->time += TICK;
    g->heading = fmod(g->time * 12.0, 360.0);
    for (int i = 0; i < 3; i++) g->since_used[i] += TICK;
    if (g->reload > 0 && (g->reload -= TICK) <= 0) {
        int n = 30 - g->clip < g->reserve ? 30 - g->clip : g->reserve;
        g->clip += n; g->reserve -= n; g->reload = 0;
    }
    /* damage now and then: the shield first, then health */
    if (rnd(g) < TICK * 0.7) {
        double amount = 8 + rnd(g) * 22, to_shield = fmin(amount, g->shield);
        g->shield -= to_shield;
        g->health = fmax(1, g->health - (amount - to_shield));
        g->since_damage = 0;
    }
    g->since_damage += TICK;
    if (g->since_damage > 2.5) g->shield = fmin(100, g->shield + TICK * 20);
    g->health = fmin(100, g->health + TICK * 1.5);
    if (rnd(g) < TICK * 2) fire(g);
    if (g->reserve == 0) g->reserve = 120;
}

/* ---- small helpers over the C API ---- */

static RfNode node(RfContext ctx, const char* id) { RfNode n = 0; rfGetNodeById(ctx, id, strlen(id), &n); return n; }
static RfAtom atom(RfContext ctx, const char* s) { return rfIntern(ctx, s, strlen(s)); }

/* Set a property from text, parsed like CSS: "45%", "box tick", "translateX(-30%)". */
static void set_str(RfContext ctx, RfNode n, const char* prop, const char* text) {
    RfValue v; memset(&v, 0, sizeof v);
    v.type = RF_VALUE_TYPE_STRING; v.string = text; v.stringLength = strlen(text);
    rfSetProperty(ctx, n, atom(ctx, prop), &v);
}

static void set_float(RfContext ctx, RfNode n, const char* prop, double x) {
    RfValue v; memset(&v, 0, sizeof v);
    v.type = RF_VALUE_TYPE_FLOAT; v.number[0] = x;
    rfSetProperty(ctx, n, atom(ctx, prop), &v);
}

/* A new node of type `type` with the classes `cls` at the end of `parent`. */
static RfNode child(RfContext ctx, RfNode parent, const char* type, const char* cls) {
    RfNode n = 0;
    RfNodeCreateInfo ci; memset(&ci, 0, sizeof ci);
    ci.sType = RF_STRUCTURE_TYPE_NODE_CREATE_INFO;
    ci.typeName = type; ci.typeNameLength = strlen(type);
    ci.parent = parent;
    ci.classes = cls; ci.classesLength = strlen(cls);
    rfCreateNode(ctx, &ci, &n);
    return n;
}

static char* read_file(const char* path, size_t* len) {
    FILE* f = fopen(path, "rb");
    if (!f) { fprintf(stderr, "cannot open %s (run from the top of the repository)\n", path); return NULL; }
    fseek(f, 0, SEEK_END);
    long size = ftell(f);
    fseek(f, 0, SEEK_SET);
    char* text = malloc((size_t)size + 1);
    *len = fread(text, 1, (size_t)size, f);
    text[*len] = 0;
    fclose(f);
    return text;
}

/* ---- the cooldown dial: the native widget of dial.rs, in C ---- */

static void dial_paint(void* instance, RfWidget widget, RfPainter painter) {
    (void)instance;
    RfWidgetState st; memset(&st, 0, sizeof st);
    st.sType = RF_STRUCTURE_TYPE_WIDGET_STATE;
    rfWidgetGetState(widget, &st);
    RfContext ctx = st.context;
    RfValue p, s;
    rfWidgetGetProperty(widget, atom(ctx, "progress"), &p);
    rfWidgetGetProperty(widget, atom(ctx, "seconds"), &s);
    float x = st.width / 2, y = st.height / 2, r = (st.width < st.height ? st.width : st.height) / 2;
    float w = r * 0.1f > 2 ? r * 0.1f : 2, ring = r - w / 2;
    double progress = p.number[0] < 0 ? 0 : p.number[0] > 1 ? 1 : p.number[0];
    int ready = progress >= 1.0;
    /* the disc, the track, then the sweep: arcs as strokes */
    RfDrawCommand c[72]; memset(c, 0, sizeof c);
    int n = 0;
    c[n].verb = RF_DRAW_VERB_FILL_RECT; c[n].color = ready ? 0xFF0E2A30u : 0xD8070C12u;
    c[n].v[0] = x - r + w; c[n].v[1] = y - r + w; c[n].v[2] = c[n].v[3] = 2 * (r - w); c[n].v[4] = r - w; n++;
    int steps = (int)ceil(64 * (ready ? 1.0 : progress));
    for (int pass = 0; pass < 2; pass++) {
        int count = pass ? steps : 64;
        double turn = pass ? (ready ? 1.0 : progress) : 1.0;
        if (count == 0) break;
        for (int i = 0; i <= count && n < 70; i++) {
            float a = 2 * PI * (float)(turn * i / count) - PI / 2;
            c[n].verb = i ? RF_DRAW_VERB_LINE_TO : RF_DRAW_VERB_MOVE_TO;
            c[n].v[0] = x + ring * cosf(a); c[n].v[1] = y + ring * sinf(a); n++;
        }
        c[n].verb = RF_DRAW_VERB_STROKE; c[n].v[0] = w;
        c[n].color = pass ? (ready ? ACCENT : 0xC05CE1E6u) : 0x1CFFFFFFu; n++;
        rfPaintPath(painter, c, (size_t)n);
        n = 0;
    }
    /* in the middle: a diamond when ready, else the seconds left */
    if (ready) {
        float d = r * 0.26f, pts[4][2] = { { x, y - d }, { x + d, y }, { x, y + d }, { x - d, y } };
        for (int i = 0; i < 4; i++) { c[i].verb = i ? RF_DRAW_VERB_LINE_TO : RF_DRAW_VERB_MOVE_TO; c[i].v[0] = pts[i][0]; c[i].v[1] = pts[i][1]; }
        c[4].verb = RF_DRAW_VERB_CLOSE;
        c[5].verb = RF_DRAW_VERB_FILL; c[5].color = ACCENT;
        rfPaintPath(painter, c, 6);
    } else {
        char text[16];
        if (s.number[0] < 1) snprintf(text, sizeof text, "%.1f", s.number[0]);
        else snprintf(text, sizeof text, "%d", (int)ceil(s.number[0]));
        RfTextStyle ts = { RF_STRUCTURE_TYPE_TEXT_STYLE, NULL, st.color, st.fontSize, st.bold, 0 };
        RfTextLayout layout;
        if (rfWidgetLayoutText(widget, text, strlen(text), &ts, 0, &layout) == RF_SUCCESS) {
            RfTextMetrics m; memset(&m, 0, sizeof m);
            m.sType = RF_STRUCTURE_TYPE_TEXT_METRICS;
            rfTextLayoutGetMetrics(layout, &m);
            rfPaintTextLayout(painter, layout, x - m.width / 2, y - m.height / 2, st.color);
        }
    }
}

static RfResult register_dial(RfContext ctx) {
    RfPropertyDesc props[2]; memset(props, 0, sizeof props);
    const char* names[2] = { "progress", "seconds" };
    for (int i = 0; i < 2; i++) {
        props[i].sType = RF_STRUCTURE_TYPE_PROPERTY_DESC;
        props[i].name = names[i]; props[i].nameLength = strlen(names[i]);
        props[i].valueType = RF_VALUE_TYPE_FLOAT;
        props[i].flags = RF_PROPERTY_PAINT_BIT;
        props[i].defaultValue.type = RF_VALUE_TYPE_FLOAT;
        props[i].defaultValue.number[0] = i == 0 ? 1.0 : 0.0;
    }
    RfNativeWidgetInfo native; memset(&native, 0, sizeof native);
    native.sType = RF_STRUCTURE_TYPE_NATIVE_WIDGET_INFO;
    native.paint = dial_paint;
    RfTypeCreateInfo info; memset(&info, 0, sizeof info);
    info.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO;
    info.pNext = &native;
    info.name = "cooldown-dial"; info.nameLength = strlen(info.name);
    info.base = "box"; info.baseLength = 3;
    info.pProperties = props; info.propertyCount = 2;
    return rfRegisterType(ctx, &info, NULL);
}

/* ---- the scene: a dark sky over a grid floor that moves ---- */

static void draw_scene(RfContext ctx, float w, float h, double time) {
    static RfDrawCommand c[256];
    memset(c, 0, sizeof c);
    int n = 0;
    float horizon = h * 0.56f, depth = h - horizon;
    /* the sky in bands, from dark to a violet glow at the horizon */
    for (int i = 0; i < 32; i++) {
        float t = i / 32.0f;
        uint32_t r = (uint32_t)(4 + t * 26), g = (uint32_t)(6 + t * 20), b = (uint32_t)(13 + t * 60);
        c[n].verb = RF_DRAW_VERB_FILL_RECT; c[n].color = 0xFF000000u | r << 16 | g << 8 | b;
        c[n].v[1] = horizon * t; c[n].v[2] = w; c[n].v[3] = horizon / 32 + 1; n++;
    }
    c[n].verb = RF_DRAW_VERB_FILL_RECT; c[n].color = 0xFF07071Au;
    c[n].v[1] = horizon; c[n].v[2] = w; c[n].v[3] = depth; n++;
    /* lines across the floor come closer; lines to the horizon stay */
    float scroll = (float)fmod(time * 1.6, 1.0);
    for (int i = 0; i < 24 && n < 200; i++) {
        float z = 1 + i - scroll, y = horizon + depth / z;
        if (z < 0.6f || y > h) continue;
        c[n].verb = RF_DRAW_VERB_FILL_RECT; c[n].color = (uint32_t)(0x48 / z + 8) << 24 | 0x5CE1E6;
        c[n].v[1] = y; c[n].v[2] = w; c[n].v[3] = 1; n++;
    }
    for (int i = -14; i <= 14 && n < 250; i++) {
        c[n].verb = RF_DRAW_VERB_MOVE_TO; c[n].v[0] = w / 2; c[n].v[1] = horizon; n++;
        c[n].verb = RF_DRAW_VERB_LINE_TO; c[n].v[0] = w / 2 + i * w * 0.19f; c[n].v[1] = h * 1.3f; n++;
    }
    c[n].verb = RF_DRAW_VERB_STROKE; c[n].color = 0x305CE1E6u; c[n].v[0] = 1; n++;
    rfSetDrawing(ctx, "scene", 5, c, (size_t)n);
}

/* A key of the game. 0: quit. */
static int key(Game* g, RfKey k, uint32_t ch) {
    if (g->paused) {
        if (k == RF_KEY_ESCAPE) g->paused = 0;
        if (k == RF_KEY_UP) g->menu = (g->menu + 2) % 3;
        if (k == RF_KEY_DOWN || k == RF_KEY_TAB) g->menu = (g->menu + 1) % 3;
        if (k == RF_KEY_ENTER) {
            if (g->menu == 2) return 0;
            if (g->menu == 1) new_game(g); else g->paused = 0;
        }
        return 1;
    }
    if (k == RF_KEY_ESCAPE) { g->paused = 1; g->menu = 0; }
    if (k == RF_KEY_CHARACTER && ch == 'f') fire(g);
    const char* keys = "qe ";
    for (int i = 0; i < 3; i++)
        if (k == RF_KEY_CHARACTER && ch == (uint32_t)keys[i] && g->since_used[i] >= COOLDOWNS[i]) g->since_used[i] = 0;
    return 1;
}

/* The nodes the game writes to. */
typedef struct {
    RfNode health_fill, health_chip, health_text, shield_fill, shield_chip, vitals, vignette;
    RfNode card, clip, reserve, fill, compass, heading, pause, dials[3], abilities[3], menu[3];
} Hud;

/* Fill in the parts that repeat (bar ticks, the weapon card, compass
   marks) and find the nodes the game writes to. The Rust version has a
   card for each of its ten weapons; this demo has one weapon, so one
   wide card. */
static void build_hud(RfContext ctx, Hud* hud) {
    const char* bars[2] = { "health-ticks", "shield-ticks" };
    for (int b = 0; b < 2; b++)
        for (int i = 0; i < 9; i++) child(ctx, node(ctx, bars[b]), "box", "tick");
    hud->card = child(ctx, node(ctx, "cards"), "box", "card active");
    child(ctx, hud->card, "box", "card-face");
    child(ctx, hud->card, "box", "card-type kinetic");
    set_str(ctx, child(ctx, hud->card, "text", "card-key"), "text", "1");
    set_str(ctx, child(ctx, hud->card, "text", "card-name"), "text", "VX-9 Carbine");
    RfNode ammo = child(ctx, hud->card, "box", "card-ammo");
    hud->clip = child(ctx, ammo, "text", "card-count");
    hud->reserve = child(ctx, ammo, "text", "card-reserve");
    hud->fill = child(ctx, child(ctx, hud->card, "box", "card-bar"), "box", "card-fill");
    set_str(ctx, child(ctx, hud->card, "text", "card-state"), "text", "Reloading");
    const char* names[8] = { "N", "NE", "E", "SE", "S", "SW", "W", "NW" };
    for (int i = 0; i < 48; i++) {
        int deg = ((i * 15 - 180) % 360 + 360) % 360;
        char label[8];
        const char* cls = deg % 90 == 0 ? (deg == 0 ? "mark cardinal north" : "mark cardinal") : deg % 45 == 0 ? "mark half" : "mark";
        if (deg % 45 == 0) snprintf(label, sizeof label, "%s", names[deg / 45]); else snprintf(label, sizeof label, "%d", deg);
        set_str(ctx, child(ctx, child(ctx, node(ctx, "compass-marks"), "box", cls), "text", "mark-label"), "text", label);
    }
    hud->health_fill = node(ctx, "health-fill"); hud->health_chip = node(ctx, "health-chip"); hud->health_text = node(ctx, "health-text");
    hud->shield_fill = node(ctx, "shield-fill"); hud->shield_chip = node(ctx, "shield-chip"); hud->vitals = node(ctx, "vitals");
    hud->vignette = node(ctx, "vignette");
    hud->compass = node(ctx, "compass-marks"); hud->heading = node(ctx, "compass-heading"); hud->pause = node(ctx, "pause");
    const char* keys[3] = { "q", "e", "space" };
    for (int i = 0; i < 3; i++) {
        char id[32];
        snprintf(id, sizeof id, "dial-%s", keys[i]); hud->dials[i] = node(ctx, id);
        snprintf(id, sizeof id, "ability-%s", keys[i]); hud->abilities[i] = node(ctx, id);
    }
    for (int i = 0; i < 3; i++) { char id[32]; snprintf(id, sizeof id, "menu-%s", MENU[i]); hud->menu[i] = node(ctx, id); }
}

/* Copy the game's state into the HUD. Setting a property to the value it
   has costs nothing, so this simply sets everything. */
static void update_hud(RfContext ctx, const Hud* hud, const Game* g) {
    char text[64];
    int hp = (int)ceil(g->health), sh = (int)ceil(g->shield);
    snprintf(text, sizeof text, "%d%%", hp);
    set_str(ctx, hud->health_fill, "width", text); set_str(ctx, hud->health_chip, "width", text);
    snprintf(text, sizeof text, "%d%%", sh);
    set_str(ctx, hud->shield_fill, "width", text); set_str(ctx, hud->shield_chip, "width", text);
    snprintf(text, sizeof text, "%d", hp);
    set_str(ctx, hud->health_text, "text", text);
    set_str(ctx, hud->vitals, "class", hp < 30 ? "panel vitals low" : "panel vitals");
    set_str(ctx, hud->vignette, "class", hp < 30 ? "vignette on" : "vignette");
    snprintf(text, sizeof text, "%d", g->clip);
    set_str(ctx, hud->clip, "text", text);
    snprintf(text, sizeof text, "%d", g->reserve);
    set_str(ctx, hud->reserve, "text", text);
    snprintf(text, sizeof text, "%d%%", g->clip * 100 / 30);
    set_str(ctx, hud->fill, "width", text);
    set_str(ctx, hud->card, "class", g->reload > 0 ? "card active reloading" : g->clip <= 7 ? "card active low" : "card active");
    for (int i = 0; i < 3; i++) {
        double left = fmax(0, COOLDOWNS[i] - g->since_used[i]);
        set_float(ctx, hud->dials[i], "progress", 1 - left / COOLDOWNS[i]);
        set_float(ctx, hud->dials[i], "seconds", left);
        set_str(ctx, hud->abilities[i], "class", left <= 0 ? "ability ready" : "ability");
    }
    snprintf(text, sizeof text, "translateX(%.3f%%)", -(g->heading + 180) / 720 * 100);
    set_str(ctx, hud->compass, "transform", text);
    snprintf(text, sizeof text, "%03d", (int)g->heading % 360);
    set_str(ctx, hud->heading, "text", text);
    set_str(ctx, hud->pause, "class", g->paused ? "overlay pause" : "overlay pause hidden");
    for (int i = 0; i < 3; i++) set_str(ctx, hud->menu[i], "class", i == g->menu ? "item focused" : "item");
}

int main(int argc, char** argv) {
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

    /* the same markup and stylesheet as the Rust version */
    CHECK(register_dial(ctx));
    size_t css_len, markup_len;
    char* css = read_file(HUD_DIR "hud.css", &css_len);
    char* markup = read_file(HUD_DIR "hud.rfml", &markup_len);
    if (!css || !markup) return 1;
    CHECK(rfSetStylesheet(ctx, "hud", 3, css, css_len));
    RfNode root;
    CHECK(rfLoadMarkup(ctx, markup, markup_len, &root));
    CHECK(rfSetRoot(ctx, root));
    free(css); free(markup);

    /* the scene: a <canvas> in the place of the render target the Rust
       version draws into */
    CHECK(rfDestroyNode(ctx, node(ctx, "scene")));
    RfNode canvas = 0;
    RfNodeCreateInfo ni; memset(&ni, 0, sizeof ni);
    ni.sType = RF_STRUCTURE_TYPE_NODE_CREATE_INFO;
    ni.typeName = "canvas"; ni.typeNameLength = 6;
    ni.parent = root; ni.hasInsertIndex = 1; /* insertIndex 0: the first child */
    ni.id = "scene"; ni.idLength = 5;
    RfPropertyValue src; memset(&src, 0, sizeof src);
    src.sType = RF_STRUCTURE_TYPE_PROPERTY_VALUE;
    src.name = "src"; src.nameLength = 3;
    src.value.type = RF_VALUE_TYPE_STRING; src.value.string = "scene"; src.value.stringLength = 5;
    ni.pProperties = &src; ni.propertyCount = 1;
    CHECK(rfCreateNode(ctx, &ni, &canvas));

    Hud hud;
    build_hud(ctx, &hud);
    /* keys come to the root as actions */
    set_str(ctx, root, "on-key", "key");
    set_str(ctx, root, "focusable", "true");
    CHECK(rfFocus(ctx, root));

    Game g;
    new_game(&g);
    /* `game_hud_c --image FILE`: play 3 seconds on the CPU and save a picture */
    if (argc == 3 && strcmp(argv[1], "--image") == 0) {
        for (int i = 0; i < 180; i++) tick(&g);
        g.since_used[1] = 2.0;
        draw_scene(ctx, 1280, 720, g.time);
        update_hud(ctx, &hud, &g);
        RfRenderToImageInfo ri = { .sType = RF_STRUCTURE_TYPE_RENDER_TO_IMAGE_INFO, .path = argv[2], .pathLength = strlen(argv[2]), .width = 1280, .height = 720 };
        CHECK(rfRenderToImage(ctx, &ri, NULL, NULL));
        rfDestroyContext(ctx);
        rfDestroyApp(app);
        return 0;
    }

    RfWindowCreateInfo wi; memset(&wi, 0, sizeof wi);
    wi.sType = RF_STRUCTURE_TYPE_WINDOW_CREATE_INFO;
    wi.context = ctx;
    wi.title = "Game HUD (C)"; wi.titleLength = strlen(wi.title);
    wi.width = 1280; wi.height = 720;
    wi.resizable = 1; wi.decorations = 1; wi.quitOnClose = 1;
    RfWindow window;
    CHECK(rfCreateWindow(app, &wi, &window));

    float w = 1280, h = 720;
    double start = now_seconds(), simulated = 0;
    int quit = 0;
    while (!quit) {
        /* 1. events: wait at most until the next frame */
        if (rfPollEvents(app, 16000000ull) == RF_EMPTY) break; /* quit, closed, RF_AUTOCLOSE_MS */
        RfAppEvent e;
        while (rfNextAppEvent(app, &e) == RF_SUCCESS)
            if (e.type == RF_APP_EVENT_RESIZED) { w = (float)e.width; h = (float)e.height; }
        RfAction act;
        while (rfNextAction(ctx, &act) == RF_SUCCESS) {
            if (act.event == RF_ACTION_KEY) { if (!key(&g, act.key, act.character)) quit = 1; continue; }
            for (int i = 0; i < 3; i++) {
                if (act.node != hud.menu[i]) continue;
                if (act.event == RF_ACTION_ENTER) g.menu = i;
                if (act.event == RF_ACTION_CLICK) { g.menu = i; if (!key(&g, RF_KEY_ENTER, 0)) quit = 1; }
            }
        }
        if (quit) { rfQuit(app); break; }
        /* 2. fixed ticks */
        double elapsed = now_seconds() - start;
        while (simulated + TICK <= elapsed) { tick(&g); simulated += TICK; }
        /* 3. the scene under the HUD, 4. the HUD from the game's state */
        draw_scene(ctx, w, h, g.time);
        update_hud(ctx, &hud, &g);
        /* 5. the frame */
        rfRenderWindow(window);
    }
    rfDestroyWindow(window);
    rfDestroyContext(ctx);
    rfDestroyApp(app);
    return 0;
}

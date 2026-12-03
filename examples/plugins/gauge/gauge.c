/* The example plugin written in C: a widget, a text provider and two
 * functions. The same source builds two ways (docs/guide/plugins.md):
 *
 *   cc -c gauge.c                         a static library: linked into the app,
 *                                         installed by the app's table of static plugins
 *   cc -shared -fPIC -DRF_PLUGIN_DYNAMIC  a shared library: next to gauge.rfplugin,
 *                                         loaded with rfLoadPlugins, hot reloaded
 *
 * scripts/build_plugin_example.sh builds both and runs the example app.
 *
 * - plugin-gauge: a native widget, a bar that shows its `level` (0 to 1) in
 *   the theme's accent color.
 * - "Gauge Digits": a text provider. Digits drawn as seven segments, from
 *   outlines this code makes; `font-family: Gauge Digits` picks it.
 * - rfGaugeSetLevel, rfGaugeGetLevel: functions of the plugin's spec
 *   (gauge.rfspec). gauge.h has their prototypes and their registration,
 *   so script hosts can call them. */

/* region: includes */
#define RF_PLUGIN_GAUGE_IMPLEMENTATION /* the calls with values and the registration */
#include "renderfi/renderfi_plugin.h" /* in place of renderfi.h */
#include "gauge.h"                    /* generated from gauge.rfspec */
/* endregion */

#include <string.h>

static RfAtom g_level; /* the atom of the property `level` */

static RfValue float_value(double v) {
    RfValue r;
    memset(&r, 0, sizeof r);
    r.type = RF_VALUE_TYPE_FLOAT;
    r.number[0] = v;
    return r;
}

/* ---- the widget ---- */

static void RF_CALL gauge_destroy(void* userData, void* instance) {
    (void)userData;
    (void)instance;
}

static void RF_CALL gauge_paint(void* instance, RfWidget widget, RfPainter painter) {
    RfWidgetState state;
    RfValue level;
    RfRect track, fill;
    const char* accent;
    size_t accentLength;
    uint32_t color = 0xFF4A8CFF;
    double v;
    (void)instance;
    memset(&state, 0, sizeof state);
    state.sType = RF_STRUCTURE_TYPE_WIDGET_STATE;
    if (rfWidgetGetState(widget, &state) < 0) return;
    if (rfWidgetGetProperty(widget, g_level, &level) < 0) return;
    v = level.number[0] < 0 ? 0 : level.number[0] > 1 ? 1 : level.number[0];
    /* the theme's accent, as a native widget reads the look */
    if (rfWidgetGetVariable(widget, "--rf-accent", 8, &accent, &accentLength) == RF_SUCCESS && accentLength == 7 && accent[0] == '#') {
        unsigned long rgb = 0;
        size_t i;
        for (i = 1; i < 7; i++) {
            char c = accent[i];
            rgb = rgb * 16 + (unsigned long)(c >= 'a' ? c - 'a' + 10 : c >= 'A' ? c - 'A' + 10 : c - '0');
        }
        color = 0xFF000000u | (uint32_t)rgb;
    }
    track.x = 0;
    track.y = 0;
    track.width = state.width;
    track.height = state.height;
    fill = track;
    fill.width = (float)(state.width * v);
    rfPaintRect(painter, &track, state.height / 2, 0xFF2A2E35);
    if (fill.width > 0) rfPaintRect(painter, &fill, state.height / 2, color);
}

static RfResult register_widget(RfContext context) {
    RfNativeWidgetInfo native;
    RfTypeCreateInfo info;
    RfPropertyDesc level;
    RfField defaults[2];
    RfTypeId type;
    memset(&native, 0, sizeof native);
    native.sType = RF_STRUCTURE_TYPE_NATIVE_WIDGET_INFO;
    native.destroy = gauge_destroy;
    native.paint = gauge_paint;

    memset(&level, 0, sizeof level);
    level.sType = RF_STRUCTURE_TYPE_PROPERTY_DESC;
    level.name = "level";
    level.nameLength = 5;
    level.valueType = RF_VALUE_TYPE_FLOAT;
    level.flags = RF_PROPERTY_PAINT_BIT;
    level.defaultValue = float_value(0.5);
    level.doc = "How full the gauge is: 0 to 1.";
    level.docLength = strlen(level.doc);

    memset(defaults, 0, sizeof defaults);
    defaults[0].name = "width";
    defaults[0].nameLength = 5;
    defaults[0].value.type = RF_VALUE_TYPE_STRING;
    defaults[0].value.string = "160px";
    defaults[0].value.stringLength = 5;
    defaults[1].name = "height";
    defaults[1].nameLength = 6;
    defaults[1].value.type = RF_VALUE_TYPE_STRING;
    defaults[1].value.string = "14px";
    defaults[1].value.stringLength = 4;

    memset(&info, 0, sizeof info);
    info.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO;
    info.pNext = &native;
    info.name = "plugin-gauge";
    info.nameLength = strlen(info.name);
    info.base = "box";
    info.baseLength = 3;
    info.doc = "A bar that shows a level from 0 to 1 (the gauge plugin).";
    info.docLength = strlen(info.doc);
    info.pProperties = &level;
    info.propertyCount = 1;
    info.pDefaults = defaults;
    info.defaultCount = 2;
    return rfRegisterType(context, &info, &type);
}

/* ---- the text provider: digits of seven segments ---- */

/* glyph 1 to 10: '0' to '9'; 11: '.'; 12: ':' */
static uint32_t RF_CALL digit_glyph(void* userData, uint32_t codepoint) {
    (void)userData;
    if (codepoint >= '0' && codepoint <= '9') return codepoint - '0' + 1;
    if (codepoint == '.') return 11;
    if (codepoint == ':') return 12;
    return 0;
}

static float RF_CALL digit_advance(void* userData, uint32_t glyph) {
    (void)userData;
    return glyph >= 11 ? 300.0f : 600.0f;
}

/* the segments a to g as rectangles (x0, y0, x1, y1), font units, y up */
static const float kSegments[7][4] = {
    {80, 630, 520, 700}, /* a: top */
    {450, 350, 520, 700}, /* b: top right */
    {450, 0, 520, 350},  /* c: bottom right */
    {80, 0, 520, 70},    /* d: bottom */
    {80, 0, 150, 350},   /* e: bottom left */
    {80, 350, 150, 700}, /* f: top left */
    {80, 315, 520, 385}, /* g: middle */
};
/* which segments each digit lights (bit 0 = a) */
static const unsigned char kDigits[10] = {0x3F, 0x06, 0x5B, 0x4F, 0x66, 0x6D, 0x7D, 0x07, 0x7F, 0x6F};

static void add_rect(RfDrawCommand* c, uint32_t* n, float x0, float y0, float x1, float y1) {
    const float xs[4] = {x0, x1, x1, x0}, ys[4] = {y0, y0, y1, y1};
    int i;
    for (i = 0; i < 4; i++) {
        memset(&c[*n], 0, sizeof c[*n]);
        c[*n].verb = i == 0 ? RF_DRAW_VERB_MOVE_TO : RF_DRAW_VERB_LINE_TO;
        c[*n].v[0] = xs[i];
        c[*n].v[1] = ys[i];
        (*n)++;
    }
    memset(&c[*n], 0, sizeof c[*n]);
    c[*n].verb = RF_DRAW_VERB_CLOSE;
    (*n)++;
}

static RfResult RF_CALL digit_outline(void* userData, uint32_t glyph, RfDrawCommand* pCommands, uint32_t* pCount) {
    RfDrawCommand c[7 * 5];
    uint32_t n = 0, i;
    (void)userData;
    if (glyph >= 1 && glyph <= 10) {
        for (i = 0; i < 7; i++)
            if (kDigits[glyph - 1] & (1u << i)) add_rect(c, &n, kSegments[i][0], kSegments[i][1], kSegments[i][2], kSegments[i][3]);
    } else if (glyph == 11) {
        add_rect(c, &n, 100, 0, 200, 100);
    } else if (glyph == 12) {
        add_rect(c, &n, 100, 150, 200, 250);
        add_rect(c, &n, 100, 450, 200, 550);
    } else {
        return RF_EMPTY;
    }
    if (*pCount < n) {
        *pCount = n;
        return RF_INCOMPLETE;
    }
    memcpy(pCommands, c, n * sizeof c[0]);
    *pCount = n;
    return RF_SUCCESS;
}

static RfResult register_digits(RfContext context) {
    RfTextProviderInfo info;
    memset(&info, 0, sizeof info);
    info.sType = RF_STRUCTURE_TYPE_TEXT_PROVIDER_INFO;
    info.family = "Gauge Digits";
    info.familyLength = strlen(info.family);
    info.unitsPerEm = 1000;
    info.ascender = 800;
    info.descender = -200;
    info.glyphCount = 13;
    info.glyph = digit_glyph;
    info.advance = digit_advance;
    info.outline = digit_outline;
    return rfAddTextProvider(context, &info);
}

/* ---- the functions of gauge.rfspec ---- */

RfResult RF_CALL rfGaugeSetLevel(RfContext context, RfNode node, float level) {
    RfValue v = float_value(level < 0 ? 0 : level > 1 ? 1 : level);
    return rfSetProperty(context, node, g_level, &v);
}

RfResult RF_CALL rfGaugeGetLevel(RfContext context, RfNode node, float* pLevel) {
    RfValue v;
    RfResult r = rfGetProperty(context, node, g_level, &v);
    if (r < 0) return r;
    *pLevel = (float)v.number[0];
    return RF_SUCCESS;
}

/* ---- the entry and the exit ---- */

/* region: entry */
RF_PLUGIN_INSTALL(gauge) {
    RfContext context = pContext->context;
    RfResult r;
    g_level = rfIntern(context, "level", 5);
    if ((r = register_widget(context)) < 0) return r;
    if ((r = register_digits(context)) < 0) return r;
    /* rfGaugeSetLevel and rfGaugeGetLevel, for script hosts */
    return rf_plugin_gauge_register_functions(context);
}

RF_PLUGIN_UNINSTALL(gauge) {
    /* the owner takes the widget type, the provider and the functions away;
     * this plugin keeps nothing else */
    (void)pContext;
}
/* endregion */

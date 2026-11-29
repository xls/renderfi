/* The example app of the plugins. One source, two builds
 * (scripts/build_plugin_example.sh makes both and runs them):
 *
 *   out/plugins/plugin_app_static --test       the gauge plugin linked in; the table
 *                                              that rf-gen --static-plugins wrote installs it
 *   out/plugins/plugin_app --test DIR          the plugins of a folder loaded at run time:
 *                                              gauge (C) and meter (Rust)
 *
 * Both run without a window: they load the plugins, use their widgets, their
 * text provider, their image decoder and their functions, hot reload the
 * gauge, unload it, and check what changes. */

#include "renderfi/renderfi.h"
#include "gauge.h" /* the functions of the gauge plugin (generated from gauge.rfspec) */

#include <stdio.h>
#include <string.h>

#define CHECK(call) do { RfResult r_ = (call); if (r_ < 0) { const char* m_; size_t n_; rfGetLastError(NULL, &m_, &n_); fprintf(stderr, "%s:%d %s -> %d: %.*s\n", __FILE__, __LINE__, #call, r_, (int)n_, m_); return 1; } } while (0)
#define EXPECT(cond) do { if (!(cond)) { fprintf(stderr, "%s:%d failed: %s\n", __FILE__, __LINE__, #cond); return 1; } } while (0)

#ifdef RF_STATIC_PLUGINS
/* written by rf-gen --static-plugins examples/plugins/gauge/gauge.rfplugin */
RfResult rf_install_static_plugins(RfContext context);
#endif

static RfNode node(RfContext ctx, const char* id) {
    RfNode n = 0;
    if (rfGetNodeById(ctx, id, strlen(id), &n) != RF_SUCCESS) return 0;
    return n;
}

static float width(RfContext ctx, const char* id) {
    RfRect r;
    memset(&r, 0, sizeof r);
    rfGetLayout(ctx, node(ctx, id), &r);
    return r.width;
}

static int has_plugin(RfContext ctx, const char* name) {
    RfPluginState states[8];
    uint32_t n = 8, i;
    memset(states, 0, sizeof states);
    if (rfEnumeratePlugins(ctx, &n, states) < 0) return 0;
    for (i = 0; i < n; i++) {
        if (states[i].nameLength == strlen(name) && memcmp(states[i].name, name, states[i].nameLength) == 0) return 1;
    }
    return 0;
}

static void print_diagnostics(RfContext ctx) {
    RfDiagnostic d;
    memset(&d, 0, sizeof d);
    while (rfNextDiagnostic(ctx, &d) == RF_SUCCESS) fprintf(stderr, "diagnostic: %.*s\n", (int)d.messageLength, d.message);
}

/* Render the tree into a render target: the native widget paints, and the
 * text provider gives its outlines. */
static RfResult draw(RfContext ctx, RfNode root) {
    RfResult r = rfUpdate(ctx, 320, 200);
    if (r < 0) return r;
    r = rfCreateTarget(ctx, "frame", 5, 320, 200);
    if (r < 0) return r;
    return rfRenderNodeToTarget(ctx, "frame", 5, root, 1.0f, 0);
}

static int run_test(const char* folder) {
    RfContextCreateInfo ci = {RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, NULL, RF_HEADER_VERSION, 1, 1};
    RfContext ctx;
    RfNode root;
    float level = 0, digits;
    int meter;
    CHECK(rfCreateContext(&ci, &ctx));
    CHECK(rfEnableWidgets(ctx));

    /* region: load-plugins */
#ifdef RF_STATIC_PLUGINS
    (void)folder;
    CHECK(rf_install_static_plugins(ctx)); /* the plugins linked into this app */
#else
    RfPluginLoadInfo load;
    uint32_t loaded = 0;
    memset(&load, 0, sizeof load);
    load.sType = RF_STRUCTURE_TYPE_PLUGIN_LOAD_INFO;
    load.path = folder; /* each *.rfplugin in it and in its subfolders */
    load.pathLength = strlen(folder);
    load.flags = RF_PLUGIN_LOAD_COPY_BIT; /* the files can be built again while the app runs */
    CHECK(rfLoadPlugins(ctx, &load, &loaded));
    printf("loaded %u plugins from %s\n", loaded, folder);
#endif
    /* endregion */
    print_diagnostics(ctx);
    EXPECT(has_plugin(ctx, "gauge"));
    meter = has_plugin(ctx, "meter");

    {
        /* the widgets of the plugins are used by name, like built-in ones */
        const char* markup =
            "<box style=\"flex-direction: column; gap: 8px; padding: 8px\">"
            "  <plugin-gauge id=\"g\"/>"
            "  <box style=\"flex-direction: row\"><text id=\"clock\" style=\"font-family: 'Gauge Digits'; font-size: 20px\">12:30</text></box>"
            "</box>";
        const char* meter_markup = "<box style=\"width: 200px\"><plugin-meter id=\"m\"/></box>";
        CHECK(rfLoadMarkup(ctx, markup, strlen(markup), &root));
        if (meter) {
            RfNode box;
            CHECK(rfLoadMarkup(ctx, meter_markup, strlen(meter_markup), &box));
            CHECK(rfAppendChild(ctx, root, box));
        }
        CHECK(rfSetRoot(ctx, root));
    }
    CHECK(draw(ctx, root));

    /* the text provider: four digits of 600 units and a colon of 300, at 20 px per 1000 units */
    digits = width(ctx, "clock");
    printf("12:30 in Gauge Digits: %.1f px\n", digits);
    EXPECT(digits > 53.9f && digits < 54.1f);

    /* region: call-functions */
#ifdef RF_STATIC_PLUGINS
    /* linked in: call the plugin's functions by their names */
    CHECK(rfGaugeSetLevel(ctx, node(ctx, "g"), 0.75f));
    CHECK(rfGaugeGetLevel(ctx, node(ctx, "g"), &level));
#else
    /* loaded at run time: find the typed functions in the registry */
    RfGaugeFunctions gauge;
    memset(&gauge, 0, sizeof gauge);
    CHECK(rf_plugin_gauge_find_functions(ctx, &gauge));
    CHECK(gauge.rfGaugeSetLevel(ctx, node(ctx, "g"), 0.75f));
    CHECK(gauge.rfGaugeGetLevel(ctx, node(ctx, "g"), &level));
#endif
    /* endregion */
    EXPECT(level == 0.75f);

    if (meter) {
        /* any function of any plugin, with values: what a script host does */
        RfFunctionInfo f;
        RfValue args[2], result;
        memset(args, 0, sizeof args);
        memset(&result, 0, sizeof result);
        CHECK(rfFindFunction(ctx, "rfMeterSetPeak", 14, &f));
        args[0].type = RF_VALUE_TYPE_NODE;
        args[0].integer = (int64_t)node(ctx, "m");
        args[1].type = RF_VALUE_TYPE_FLOAT;
        args[1].number[0] = 0.25;
        CHECK(f.call(ctx, args, 2, &result));
        CHECK(rfUpdate(ctx, 320, 200));
        printf("meter at 0.25: %.1f px\n", width(ctx, "m"));
        EXPECT(width(ctx, "m") == 50.0f);
        /* its PGM decoder */
        {
            static const unsigned char pgm[] = "P5\n2 2\n255\n\x00\x40\x80\xff";
            CHECK(rfLoadImage(ctx, "gray", 4, pgm, sizeof pgm - 1));
        }
    }

    /* hot reload: the gauge registers again, its node and its level stay */
    CHECK(rfReloadPlugin(ctx, "gauge", 5));
    CHECK(draw(ctx, root));
    EXPECT(node(ctx, "g") != 0);
    {
        /* the function of the new code, through the registry */
        RfFunctionInfo f;
        RfValue arg, result;
        memset(&arg, 0, sizeof arg);
        memset(&result, 0, sizeof result);
        CHECK(rfFindFunction(ctx, "rfGaugeGetLevel", 15, &f));
        EXPECT(f.paramCount == 1 && f.resultType == RF_VALUE_TYPE_FLOAT);
        arg.type = RF_VALUE_TYPE_NODE;
        arg.integer = (int64_t)node(ctx, "g");
        CHECK(f.call(ctx, &arg, 1, &result));
        EXPECT(result.type == RF_VALUE_TYPE_FLOAT && result.number[0] == 0.75);
    }
    print_diagnostics(ctx);

    /* unload: the gauges go, the digits fall back to the default font */
    CHECK(rfUnloadPlugin(ctx, "gauge", 5));
    CHECK(draw(ctx, root));
    EXPECT(node(ctx, "g") == 0);
    EXPECT(!has_plugin(ctx, "gauge"));
    printf("12:30 without the plugin: %.1f px\n", width(ctx, "clock"));
    EXPECT(width(ctx, "clock") != digits);
    {
        RfFunctionInfo f;
        EXPECT(rfFindFunction(ctx, "rfGaugeSetLevel", 15, &f) == RF_EMPTY);
    }
    rfDestroyContext(ctx);
    printf("plugin example: ok\n");
    return 0;
}

int main(int argc, char** argv) {
    if (argc >= 2 && strcmp(argv[1], "--test") == 0) return run_test(argc >= 3 ? argv[2] : "out/plugins/folder");
    fprintf(stderr, "usage: plugin_app --test [FOLDER]\n");
    return 2;
}

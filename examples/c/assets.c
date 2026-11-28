/* renderfi from C: an app whose files (markup, CSS, language, icons) are
 * packed into the program with rf-bundle, so it is a single binary.
 *
 *   cargo run -p rf-bundle -- pack examples/c/assets -o out/assets.c
 *   cc ... examples/c/assets.c out/assets.c ...
 *
 * Build and run: scripts/build_c_assets_example.sh
 * With a folder as argument the files are read from disk instead. */
#include <renderfi/renderfi.h>
#include <stdio.h>
#include <string.h>

#define CHECK(x) do { RfResult r_ = (x); if (r_ < 0) { fprintf(stderr, "%s:%d %s -> %d\n", __FILE__, __LINE__, #x, r_); return 1; } } while (0)

/* region: c-bundle */
/* written by `rf-bundle pack examples/c/assets -o out/assets.c` */
extern const unsigned char assets[];
extern const unsigned long assets_size;

static RfResult use_assets(RfContext ctx, const char* dir) {
    if (dir) /* development: files from disk, changed files reload at rfUpdate */
        return rfSetAssetDirectory(ctx, dir, strlen(dir));
    return rfSetAssetBundle(ctx, assets, assets_size); /* the bytes are copied */
}
/* endregion */

int main(int argc, char** argv) {
    RfContextCreateInfo ci = { RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, NULL, RF_HEADER_VERSION, 0, 1 };
    RfContext ctx;
    CHECK(rfCreateContext(&ci, &ctx));
    CHECK(use_assets(ctx, argc > 1 ? argv[1] : NULL));

    /* region: c-files */
    RfNode root;
    CHECK(rfLoadLanguageFile(ctx, "en", 2, "en.lang", 7));
    CHECK(rfLoadMarkupFile(ctx, "app.rfml", 8, &root)); /* with its <link> and <include> files */
    CHECK(rfSetRoot(ctx, root));
    CHECK(rfUpdate(ctx, 480, 160));
    uint32_t pending = 0;
    CHECK(rfAssetsPending(ctx, &pending)); /* files still loading (network, decoding) */
    RfAction a;
    while (rfNextAction(ctx, &a) == RF_SUCCESS) {
        if (a.event == RF_ACTION_LOAD)
            printf("loaded: %.*s (%.*s)\n", (int)a.nameLength, a.name, (int)a.payload.stringLength, a.payload.string);
    }
    /* endregion */
    printf("%u files pending\n", pending);

    const char* out = "out/assets_c.png";
    RfRenderToImageInfo ri = { .sType = RF_STRUCTURE_TYPE_RENDER_TO_IMAGE_INFO, .path = out, .pathLength = strlen(out), .width = 480, .height = 160 };
    CHECK(rfRenderToImage(ctx, &ri, NULL, NULL));
    printf("wrote %s\n", out);
    rfDestroyContext(ctx);
    return 0;
}

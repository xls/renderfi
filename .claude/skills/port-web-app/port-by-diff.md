# Port a web app again when it changes

The web app changes often; port only what changed. The guide page has the
whole procedure with the tools' outputs:
[Port a web app again when it changes](../../../docs/guide/howto-port-by-diff.md).

## What the port keeps

- `port-map.txt`: the web folder, the web commit the port follows, the
  folder of the captures, and a line for each web file (or pattern) with
  the port files that follow it and `@name` for the captures it draws.
- `captures/<name>.html`, `.txt`, `.json`: the captures of that commit
  (`node tools/rf-port/capture.mjs <url> captures/<name> --select <root>`).
- The web's CSS files as they are.

## The steps

1. List the web files that changed since the map's commit, the port files that follow each, and the captures to take again:

   ```sh
   cargo run --release -p rf-port -- changes port-map.txt
   ```

2. Take each of those captures again from the new web version into `out/`, with the options of the last one (its `.json`):

   ```sh
   node tools/rf-port/capture.mjs http://127.0.0.1:5173/settings out/settings --select .settings
   ```

3. Compare it with the last ported capture. Each line is an edit of the port's RFML, found by the web's class names: `+` add (with its RFML), `-` remove, `>` move, `~` a class, text or attribute changed.

   ```sh
   cargo run --release -p rf-port -- diff captures/settings.html out/settings.html
   ```

4. Make the edits. For an added part with values, run `rf-port rfml` on the new capture with `--select` and the changed source. Copy the changed CSS files. Port the changed logic (`git diff <commit> -- <file>` in the web app).
5. Compare with the browser again ("Compare without noise" below), and run the tests through the window (the Rules of [SKILL.md](SKILL.md)).
6. Copy the new captures to `captures/` and move the map's commit: `cargo run --release -p rf-port -- changes port-map.txt --to <commit> --write`.

## Compare without noise

Remove the noise on both sides first, or the pictures differ where the port is right ([Compare pictures without noise](../../../docs/guide/howto-port-by-diff.md#compare-pictures-without-noise) has the code):

- **Animations caught in the middle.** The capture runs with `prefers-reduced-motion: reduce` and finishes every animation; the port gets `ui.set_reduced_motion(true)` and the UI clock past the end of its animations. Leave endless ones out.
- **Pictures and fonts not loaded yet.** The capture waits for the network, `img.decode()` and the fonts; the port waits until `ui.images_loading()` and `ui.assets_pending()` are 0.
- **Dates and the clock.** The capture starts the page's clock at a fixed time (`--time`, in `--zone` and `--locale`); the port's code reads the date from a clock it is given, fixed at the same time in the test. A comparison drawn on another day with the real clock differs in every "2d left".
- **Photos and emoji.** Each engine scales pictures with its own filter, and emoji come from other fonts: compare their boxes, not their pixels, and use the same density on both sides.


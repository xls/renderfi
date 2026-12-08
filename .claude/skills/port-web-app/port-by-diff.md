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
5. Compare with the browser again ("Compare without noise" below), and run the screen's tests with `AppDriver` (the Rules of [SKILL.md](SKILL.md)).
6. Copy the new captures to `captures/` and move the map's commit: `cargo run --release -p rf-port -- changes port-map.txt --to <commit> --write`.

## Compare without noise

Compare in the same still state on both sides: [compare.md](compare.md). `capture.mjs` holds the browser's side still by itself: the page's clock starts at the test driver's date (`--time`, 2025-06-02T09:41:00Z, `rf_app::testing::DEFAULT_DATE`), motion is reduced and every animation finished, and it waits for the network, the picture decodes and the fonts. Photos and emoji are scaled by each engine's own filter: compare their boxes, not their pixels.

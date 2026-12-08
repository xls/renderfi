# Compare a port with the browser

Noise makes a comparison slow: an animation caught in the middle, a picture that is not decoded yet, another date. Remove it on both sides, the same way.

1. Pick a device and use the same size on both sides: `Device::iphone()` is 393 x 852 at scale 3. renderfi sizes are logical pixels, like CSS pixels.
2. Take the port's picture with the test driver and one `Still`: a fixed date, the animations finished, every picture and font loaded. No window is needed.

```rust
// from: crates/rf-app/tests/guide_driver.rs#still
    let mut phone = AppDriver::open(Device::iphone(), sign_in);
    // the same date, animations and loads in every run; the browser's shot uses the same date
    let still = Still { date: 1_748_857_260, animations: Animations::Finished, loaded: true };
    let picture = phone.save_still(dir.join("sign-in.png"), &still);
    assert_eq!((picture.width, picture.height), (393 * 3, 852 * 3));
```

3. Take the web app's picture with `node tools/rf-port/capture.mjs <url> captures/<name> --select <root> --size 393x852 --scale 3 --mobile`: it does all of this step by itself, at the driver's date. Or with another headless browser at the same size and scale, in the same state: the same date (Playwright: `page.clock.setFixedTime(new Date(1748857260000))`), every animation at its end (`document.getAnimations().forEach(a => a.finish())`), the pictures and fonts loaded (`networkidle`, then `await document.fonts.ready`).
4. Look at both pictures. Then compare the numbers: `ui.dump_tree()` gives every box, and `getBoundingClientRect()` gives the same on the web.
5. Fix the port's CSS for each difference. When the cause is a feature that renderfi does not have, write a gap.

Common causes of a difference are listed in "What is different from a browser" of [porting-from-the-web.md](../../../docs/guide/porting-from-the-web.md#what-is-different-from-a-browser): the font (`sans`, not a browser's serif), text in text nodes, `z-index` on positioned nodes.

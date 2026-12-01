# Video

`rf-video` plays video in the `video` element. It is an optional crate: an app that does not use it does not carry it, and its `<video>` stays a placeholder that shows the poster.

```toml
[dependencies]
rf-video = { path = "path/to/renderfi/crates/rf-video" }
```

Install the type once per `Ui`, before markup that uses it and before the HTML preset is turned on: `rf_video::install(&mut ui)`.

This is phase 1. It plays pictures without sound: every video plays as if it had `muted`. The table says what plays where.

| platform | what plays | how |
|---|---|---|
| every platform and the web | AVI files with uncompressed RGB frames or Motion JPEG | the built-in decoder (`rf_video::avi`) |
| Linux | what GStreamer plays (MP4/H.264, WebM, ...), from a file or a URL | GStreamer, opened at run time. A machine without it shows the poster and sends `error` |
| Windows | only the built-in format | Media Foundation is designed, not written |
| macOS | only the built-in format | AVFoundation is designed, not written |
| web | only the built-in format | the browser's own video element is designed, not written |

## In markup

The attributes are HTML's.

| attribute | what it does |
|---|---|
| `src` | a file path, `file://`, `http://` or `https://` URL, or the name of bytes the app gave with `Video::add_source`. Without it, the `src` of the first `<source>` child |
| `poster` | a picture that shows until the first frame shows, and when the video cannot play (HTML preset; in RFML write an `img` child) |
| `autoplay` | start as soon as the first frame is there |
| `loop` | start again at the end, without a gap and without `ended` |
| `muted` | kept; phase 1 has no sound either way |
| `controls` | kept; no controls are drawn yet. Build them from buttons and the properties below |
| `preload` | `none`: the file is opened only when it plays |
| `playsinline` | kept (a video is always inline) |

The DOM properties of a video element are node properties. Set them from markup bindings, from code (`ui.set`) or from any language binding.

| property | type | what it is |
|---|---|---|
| `paused` | bool | true: paused. Set it to false to play (`video.play()`), to true to pause |
| `current-time` | number | the position in seconds. The player writes it with each `timeupdate`. Set it to seek |
| `playback-rate` | number | 1 is normal speed, 2 is double, 0.5 is half. 0 holds the picture |
| `duration` | number | the length in seconds, known after `loadedmetadata` (0: not known) |
| `ended` | bool | the video reached its end and does not loop. The last frame stays |
| `video-width`, `video-height` | number | the size of the pictures |
| `ready-state` | number | 0: nothing, 1: the size and length are known, 4: a frame shows |

The picture is placed in the content box with `object-fit` (default `contain`) and `object-position`, like an image. A video that has no frame draws nothing: its background, the poster or the colour behind it shows.

## Events

Each event is a handler property, as for clicks. A named handler sends an action with that event name; a handler in braces runs at once.

| handler | event | when | payload |
|---|---|---|---|
| `on-loadedmetadata` | `loadedmetadata` | the size and the length are known | the length in seconds |
| `on-playing` | `playing` | playback starts: the first frame after `autoplay`, after `paused` went false, or again after `ended` | the position |
| `on-pause` | `pause` | `paused` went true | the position |
| `on-timeupdate` | `timeupdate` | while it plays, at most 4 times a second; also after a seek, a pause and at the end | the position |
| `on-ended` | `ended` | the end was reached and `loop` is off | the position |
| `on-error` | `error` | the source cannot be opened or decoded | the reason, as text |

## What it costs

- A paused or ended video does no work: no timer, no decoding.
- A playing video wakes the app once per video frame (24 times a second for a 24 fps video), not once per display frame.
- A playing video that cannot be seen (scrolled away, `display: none`, a hidden tab) decodes nothing and wakes nothing. Its clock goes on: it shows the right frame when it can be seen again. Only a video that does not loop wakes the app once, for its `ended`.
- A video has one worker thread while it is open, a queue of 3 decoded frames, and 4 or 5 frame buffers that go around.

## Limits

- No sound yet. No controls yet. No subtitles (`<track>`).
- No play of a reverse rate (`playback-rate` below 0).
- The built-in format is for tests, samples and short clips: Motion JPEG files are large. Make one with `ffmpeg -i in.mp4 -an -c:v mjpeg -q:v 4 out.avi`.
- Frames are copied and scaled on the CPU before they go to the GPU. A direct path for YUV frames comes with phase 2.

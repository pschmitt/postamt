# Door display

postamt draws the door display itself: the title, the date stamp, one line
per neighbour with parcels waiting (name on the door, carriers, since when,
how many) and a footer. Parcels without a recipient are grouped as "Weitere
Sendungen". When more neighbours wait than fit, the last line counts the rest.

## Endpoints

| Path | Returns |
| --- | --- |
| `/display.png` | The image. `?depth=1`, `4` or `8` (default) bits of grey. |
| `/display.svg` | The same page as SVG. |
| `/display.json` | `etag`, `width`, `height`, `parcels`, `recipients`. |
| `/display` | A full-screen page with the PNG, reloading every minute, for e-reader browsers. |

The PNG carries an `ETag` and answers `If-None-Match` with 304; `etag` in
`/display.json` is the same value. A poller can fetch the JSON and push a new
image only when it changes. The image also changes at midnight, with the date.

With `display.token_file` set, every display endpoint needs `?token=…` or
`Authorization: Bearer …`. They are never behind the sign-in.

## Settings

| Key | Default | Meaning |
| --- | --- | --- |
| `width`, `height` | `1072`, `1448` | Image size, as the panel expects it (Kindle Paperwhite 4). |
| `rotate` | `0` | Turns the content clockwise: 0, 90, 180 or 270. |
| `language` | `de` | `de` or `en`. |
| `title` | `Postamt` | Big heading and the text in the stamp. |
| `subtitle` | none | Line under the title, such as whose door it is. |
| `footer` | none | Bottom line, such as when to ring. |
| `token_file` | none | File with the display token. |

`postamt render-display door.png` writes the current image without a server,
`render-display door.svg` the SVG.

## Kindle and OpenDisplay

A Kindle with an OpenDisplay receiver
([homeassistant-kindle-opendisplay](https://github.com/pschmitt/homeassistant-kindle-opendisplay))
gets its images from Home Assistant. Have Home Assistant fetch
`/display.png` when `/display.json` reports a new `etag` and send it to the
display. A Kindle with a browser can open `/display` instead.

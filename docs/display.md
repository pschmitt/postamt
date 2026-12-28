# Door display

postamt draws the door display itself: the title, the date stamp, one line
per neighbour with parcels waiting (name on the door, carriers, since when,
how many) and a footer. Parcels without a recipient are grouped as "Weitere
Sendungen". When more neighbours wait than fit, the last line counts the rest.

Landscape panels and small ones (less than 700 pixels wide when upright) have
layouts of their own with larger text, to be read from a few steps away. Their
rows grow when few neighbours are waiting. An 800 x 480 panel shows four rows,
or six in portrait (`rotate = 90` or `270`, depending on how it hangs).

## Endpoints

| Path | Returns |
| --- | --- |
| `/display.png` | The image. `?depth=1`, `4` or `8` (default) bits of grey. |
| `/display.svg` | The same page as SVG. |
| `/display.json` | `etag`, `content`, `width`, `height`, `parcels`, `recipients`. |
| `/display` | A full-screen page with the PNG, reloading every minute, for e-reader browsers. |

The PNG carries an `ETag` and answers `If-None-Match` with 304; `etag` in
`/display.json` is the same value. A poller can fetch the JSON and push a new
image only when it changes. The image also changes at midnight, with the date.
`content` stays the same then: it only changes when the parcels shown do, for
panels that should not refresh for a new date alone.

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

## More panels

Each `[displays.<name>]` adds a panel with its own size, showing the same
page; title, subtitle and footer come from `[display]`. The name uses a-z,
0-9 and `-`. Its images are at `/display/<name>.png`, `.svg` and `.json`,
the page at `/display/<name>`, and the app's door view shows each one.

```toml
[displays.flur]   # OpenDisplay 4.26" mono
width = 800
height = 480
depth = 1         # PNG bits per pixel unless ?depth= says otherwise
# rotate = 0
# language = "en"
# refresh = true  # the webhook's receiver updates it on request (see below)

[displays.flur-portrait]   # the same panel hung upright
width = 800                # the size stays the panel's own
height = 480
rotate = 90                # or 270
depth = 1
```

`postamt render-display flur.png --panel flur` renders one without a server.

## Kindle and OpenDisplay

A Kindle with an OpenDisplay receiver
([homeassistant-kindle-opendisplay](https://github.com/pschmitt/homeassistant-kindle-opendisplay))
gets its images from Home Assistant. Have Home Assistant fetch
`/display.png` when `/display.json` reports a new `etag` and send it to the
display. A Kindle with a browser can open `/display` instead. For an
OpenDisplay panel, give it its own `[displays.<name>]` and fetch
`/display/<name>.png`.

## Home Assistant webhook

Polling `/display.json` finds a change within the poll interval. To update
the display right away, let postamt call Home Assistant
([`webhook.url`](configuration.md#webhook)) and refresh the sensor that
reads `/display.json` there:

```toml
[webhook]
url = "http://homeassistant.example.org:8123/api/webhook/postamt"
```

```yaml
triggers:
  - trigger: webhook
    webhook_id: postamt
    allowed_methods: [POST]
    local_only: true
actions:
  - action: homeassistant.update_entity
    data:
      entity_id: sensor.postamt_display_etag
```

Keep the poll: it catches a missed call and the new date at midnight.

### Update button

With `refresh = true` on a `[displays.<name>]` and a webhook, the app's door
view has an "Update display now" button for that panel. It calls the webhook
with `{ "event": "display.refresh", "panel": "<name>" }`; the automation should
then send the image even if it did not change:

```yaml
variables:
  force: >-
    {{ trigger.platform == 'webhook'
       and trigger.json.event | default('') == 'display.refresh'
       and trigger.json.panel | default('') == 'flur' }}
```

### Fewer refreshes

An e-paper refresh flickers and costs battery. Compare `content` instead of
`etag` to skip the nightly refresh for the date, and keep a minimum time
between two uploads in the automation; the last state wins, so nothing is
lost by waiting.

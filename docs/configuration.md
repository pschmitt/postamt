# Configuration

postamt reads one TOML file, given with `-c` or `POSTAMT_CONFIG`. Every key
is optional. [`examples/config.toml`](../examples/config.toml) lists them all
with their defaults.

## Server

| Key | Default | Meaning |
| --- | --- | --- |
| `listen` | `127.0.0.1:7790` | Address and port. |
| `database` | `postamt.sqlite3` | SQLite file; created with its directory. |
| `timezone` | `Europe/Berlin` | Time zone of the dates on the door display. |

## Tracking and label reading

| Key | Default | Meaning |
| --- | --- | --- |
| `tracking.postcode` | none | Postcode added to DHL tracking links; also finds the recipient's address block on a label. |
| `ocr.enable` | `true` | Read the recipient from a photo of the label. |
| `ocr.engine` | `tesseract` | `tesseract` or `rapidocr`: the RapidOCR service (PaddleOCR models) reads photographed labels better and faster. Tesseract reads when it does not answer. |
| `ocr.rapidocr_url` | `http://127.0.0.1:7791` | The RapidOCR service (`postamt-rapidocr`). |
| `ocr.command` | `tesseract` | The Tesseract binary (the NixOS module sets one with German and English). |
| `ocr.languages` | `deu+eng` | Tesseract languages. |
| `ocr.street` | none | The street all parcels go to; the name above it is the recipient. |
| `ocr.keep_photos` | `0` | Keep the last N label photos and their text in `ocr-photos/` next to the database (mode 0700). |

See [Scanning](scanning.md).

## Door display

See [Door display](display.md) for `[display]` and the panels in
`[displays.<name>]`.

## Webhook

Off by default. With a URL, postamt sends it a `POST` whenever something
changes that can show on the door display, and when someone asks for an
update in the app.

| Key | Default | Meaning |
| --- | --- | --- |
| `webhook.url` | none | The `http://` or `https://` URL to call. |
| `webhook.url_file` | none | File with the URL, when the address is a secret. Set one of the two. |

The body names the change and the id of the parcel or neighbour, nothing
else:

```json
{ "event": "parcel.received", "id": 42 }
```

Events: `parcel.received`, `parcel.updated`, `parcel.handed_out`,
`parcel.taken_back`, `parcel.deleted`, `neighbour.updated` and
`neighbour.archived`. The app's "Update display now" button (panels with
[`refresh = true`](display.md#more-panels)) sends
`{ "event": "display.refresh", "panel": "flur" }` once and says whether the
receiver took it. Any other call that fails is tried twice more within a few
seconds, then dropped, so keep a slow poll as a fallback. See
[Door display](display.md#home-assistant-webhook) for Home Assistant.

## Sign-in

Without `[auth]`, everyone who reaches the app can use it. With it, the app
signs people in with OpenID Connect (authorization code flow with PKCE) and
keeps them signed in with a signed cookie.

| Key | Meaning |
| --- | --- |
| `issuer_url` | The provider's issuer; discovery is read from it. |
| `client_id` | The client's id at the provider. |
| `client_secret_file` | File with the client secret; leave it out for a public client. |
| `allowed_groups` | Groups of which the user needs one; empty lets everyone in. |
| `groups_scope` | Scope that adds the `groups` claim (default `groups`). |
| `allowed_hosts` | Host names the app is served on; the redirect URI is only built for these. |
| `session_key_file` | Signing key for sessions, created if missing (default: next to the database). |
| `session_ttl_hours` | Session lifetime (default 2160, 90 days). |
| `trusted_anonymous_header` | Header that lets a request in without signing in when its value is `1`. |

The redirect URI is `https://<host>/auth/oidc/callback`. `/auth/oidc/logout`
signs out, `/auth/me` says who is signed in.

`trusted_anonymous_header` is for a reverse proxy that sets the header for
some networks, the home LAN for example, and overwrites it for everyone else.
Use it only when postamt listens on loopback behind that proxy:

```nginx
geo $postamt_anonymous {
  default "";
  192.168.1.0/24 1;
}
location / {
  proxy_pass http://127.0.0.1:7790;
  proxy_set_header X-Postamt-Anonymous $postamt_anonymous;
  proxy_buffering off;  # live updates
}
```

Not signed in, pages redirect to the sign-in and the API answers 401 with
`x-postamt-auth: login`. The door display endpoints and the files a browser
needs to install the app stay open.

## NixOS

`services.postamt.settings` takes the same keys as the TOML file.
`services.postamt.nginx.enable` adds a virtual host.

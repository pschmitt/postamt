<p align="center"><img src="web/icons/icon.svg" width="120" alt="Postamt postmark"></p>

<p align="center">
  <a href="https://build.brkn.lol/badge/postamt"><img src="https://build.brkn.lol/badge/postamt.svg" alt="circus"></a>
</p>

<h1 align="center">Postamt</h1>

<p align="center">A parcel counter for the neighbours: scan the parcels you take in,
hand them out, and show what is waiting on an e-ink display at the door.</p>

## Features

- **Barcode scanning** in the browser: the camera reads every code on the
  label and picks the tracking number. Recognises DHL, Hermes, DPD and
  Amazon, plus UPS, GLS and Deutsche Post letters (Dialogpost). See
  [Scanning](docs/scanning.md).
- **Recipient from the label**: a photo taken with the scan is read on the
  server (Tesseract, or RapidOCR with PaddleOCR models), and the name from
  the address block fills the
  recipient field. A name seen before is recognised again; a new one becomes
  a neighbour on its own. See [Scanning](docs/scanning.md).
- **Stock and hand-out**: parcels grouped by neighbour, each with a receipt
  number to write on the box, handed out with one tap and undo, and a link
  to the carrier's tracking page.
- **Ledger** of every parcel handed out, searchable by number, name or note.
- **Door display**: a greyscale PNG (8, 4 or 1 bit) at the panel's size and
  rotation, for a Kindle or an OpenDisplay e-paper panel. See
  [Door display](docs/display.md).
- **Webhook** (optional) on every parcel change, so Home Assistant can update
  the door display right away, and a button in the app to update a panel now.
  See [Configuration](docs/configuration.md#webhook).
- **Installable web app** (PWA) for phones, with live updates between devices
  (server-sent events), German and English.
- **OpenID Connect sign-in** (PKCE), with an optional trusted proxy header so
  the home network needs no sign-in. See [Configuration](docs/configuration.md).
- **One binary** with SQLite and the web app built in, a NixOS module and a
  flake.

## Install

Add the flake input and enable the service:

```nix
{
  inputs.postamt.url = "github:pschmitt/postamt";

  # in your NixOS configuration
  imports = [ inputs.postamt.nixosModules.default ];
  services.postamt.enable = true;
}
```

Other setups: see [Configuration](docs/configuration.md).

## Quick start

```sh
nix run github:pschmitt/postamt -- serve                  # http://127.0.0.1:7790
nix run github:pschmitt/postamt -- render-display door.png # the door display as PNG
```

Open the app on a phone (camera access needs HTTPS or localhost) and
scan the first parcel.

## Documentation

| Topic | Description |
| --- | --- |
| [Configuration](docs/configuration.md) | Every config key, the webhook, sign-in and the reverse proxy. |
| [Scanning](docs/scanning.md) | How codes are read and tracking numbers recognised. |
| [Door display](docs/display.md) | Image endpoints, Kindle and OpenDisplay, Home Assistant. |

## License

This project is licensed under [GPL-3.0-only](LICENSE). The bundled Barlow
fonts are under the [SIL Open Font License](assets/fonts/OFL.txt); the barcode
reader in `web/vendor/barcode-detector` keeps its MIT license.

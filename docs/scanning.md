# Scanning

The scanner uses the browser's `BarcodeDetector` where it reads Code 128
(Chrome on Android) and the bundled ZXing WebAssembly reader elsewhere
(Firefox, Safari). Camera access needs HTTPS or localhost.

A shipping label carries several codes: routing codes, the tracking number,
2D codes. For a moment after the first read, the scanner collects every code
it sees and sends them all to `POST /api/classify`. The server scores each one
and suggests the best; the others show up as alternatives on the scan sheet.

## Recognised formats

| Carrier | Format | Certainty |
| --- | --- | --- |
| DPD | Label barcode `%` + postcode (7) + parcel number (14) + service + country | sure |
| Amazon | `TBA` + 12 digits | sure |
| Amazon | `DE` + 10 digits (Amazon Logistics Germany) | sure |
| Amazon | `ST…_001_v` package code (the DataMatrix at the bottom) | likely |
| UPS | `1Z` + 16 letters and digits | sure |
| DHL | `JJD…`, `JVGL…`, SSCC `00340434…` | sure |
| Hermes | `H` + 19 or 20 digits | sure |
| Deutsche Post | UPU S10, `AB123456789DE` | likely |
| DHL | 12 digits (Identcode), 20 digits | likely |
| Hermes, DPD, GLS | 14 digits | a guess |
| GLS | 11 digits | a guess |

A guess preselects a carrier; change it on the scan sheet. Numbers keep only
letters and digits, upper-cased. A tracking number can be in stock only once;
scanning it again shows the parcel that is already there.

## Recipient from the label

When the codes are read, the app also takes a still photo at the camera's
full resolution (the video frame where the browser cannot) and sends it to
`POST /api/recognise`. The server reads its text (`[ocr]` in the
configuration) and finds the address block. With `ocr.street` set, the
name is the line above that street. Otherwise, or if the street is not
found, it is the line above the street above the postcode line; with
`[tracking] postcode` set, the block with that postcode (one digit may be
misread) wins, so the sender's address is not taken. "c/o" lines, "An:",
"Herrn", "Frau" and OCR noise are skipped.

When the label photo gives no name, the camera button next to "Für" opens
the phone's camera app: a close, focused photo of just the name. The server
then takes the address block's name if the photo shows one, else the first
line that reads as a name (`POST /api/recognise?name=1`). Carrier and
product words ("DHL", "Kleinpaket") and our own street are never names.

The name fills the recipient field; whatever is typed there by hand wins.
On saving, a name seen before (every word found in the other, folding
umlauts and allowing small reading errors) goes to that neighbour, and a new
name creates one. Without a name in the address block, the names of known
neighbours are looked for anywhere on the label. The photo is not stored;
the log records only the number of words read and whether a name was found.
To see why labels are not read, set `ocr.keep_photos`: the newest photos and
their text are then kept next to the database.

### Engines

`ocr.engine` picks what reads the text:

- `tesseract` (the default) runs Tesseract for each photo. It needs a sharp,
  straight photo and reads in about a second.
- `rapidocr` sends the photo to `postamt-rapidocr`, a small service that
  runs RapidOCR: PaddleOCR's text detector and recogniser on ONNX Runtime.
  It finds text lines at an angle and in poor light and reads them in about
  half a second on a fast CPU (about 1.5 s on a busy laptop CPU). On 20 real label photos it read the address on 19, where
  Tesseract managed 13. In NixOS, `services.postamt.ocr.engine = "rapidocr"`
  starts the service; elsewhere run `ocr/rapidocr-server.py` (`rapidocr` and
  `onnxruntime` from PyPI). When it does not answer, Tesseract reads.

## Letters

Deutsche Post letters (Dialogpost, Frankit, Internetmarke) carry a binary
DataMatrix that starts with `DEA`; it is kept as `DP` and the hex of its
bytes. The franking ID printed under it (`06 2FE1 25A0 08 5000 0228`) can be
typed in instead. Both are stored as Post letters without a tracking link.

## Tracking links

Every parcel with a known carrier links to the carrier's tracking page. With
`tracking.postcode` set, the DHL link carries the recipients' postcode, and
DHL's page shows the full status.

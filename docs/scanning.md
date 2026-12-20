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

When the codes are read, the app also takes one frame from the camera and
sends it to `POST /api/recognise`. The server reads its text with Tesseract
(`[ocr]` in the configuration) and finds the address block: the line with a
postcode and town, the street above it, and the name above that (skipping
"c/o" lines and "An:", "Herrn", "Frau"). With `[tracking] postcode` set, the
block with that postcode wins, so the sender's address is not taken.

The name fills the recipient field; whatever is typed there by hand wins.
On saving, a name seen before (every word found in the other, folding
umlauts and allowing small reading errors) goes to that neighbour, and a new
name creates one. Without a name in the address block, the names of known
neighbours are looked for anywhere on the label. The photo is not stored;
the log records only the number of words read and whether a name was found.

## Letters

Deutsche Post letters (Dialogpost, Frankit, Internetmarke) carry a binary
DataMatrix that starts with `DEA`; it is kept as `DP` and the hex of its
bytes. The franking ID printed under it (`06 2FE1 25A0 08 5000 0228`) can be
typed in instead. Both are stored as Post letters without a tracking link.

## Tracking links

Every parcel with a known carrier links to the carrier's tracking page. With
`tracking.postcode` set, the DHL link carries the recipients' postcode, and
DHL's page shows the full status.

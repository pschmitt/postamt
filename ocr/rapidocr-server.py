"""postamt's label reader: RapidOCR (PaddleOCR models on ONNX Runtime)
as a small HTTP service for postamt on the same host.

POST /read with an image (JPEG or PNG) answers
{"lines": [{"text": ..., "box": [x0, y0, x1, y1], "score": ...}]}, one
entry per text line found. GET /healthz answers "ok". Nothing is stored
and nothing is logged about the text read.
"""

import argparse
import json
import logging
from http.server import BaseHTTPRequestHandler, HTTPServer

from rapidocr import RapidOCR

# A phone photo of a label, generously: anything bigger is refused.
MAX_BYTES = 30 * 1024 * 1024


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--listen", default="127.0.0.1:7791", help="host:port")
    parser.add_argument(
        "--threads",
        type=int,
        default=4,
        help="ONNX Runtime threads (all cores is slower than a few)",
    )
    parser.add_argument(
        "--max-side",
        type=int,
        default=1024,
        help="photos are scaled to this many pixels on their long side",
    )
    args = parser.parse_args()
    logging.basicConfig(level=logging.INFO, format="%(levelname)s %(message)s")

    engine = RapidOCR(
        params={
            # Labels are photographed upright: no text-direction pass.
            "Global.use_cls": False,
            "Global.max_side_len": args.max_side,
            "EngineConfig.onnxruntime.intra_op_num_threads": args.threads,
            "EngineConfig.onnxruntime.inter_op_num_threads": 1,
        }
    )

    class Handler(BaseHTTPRequestHandler):
        def reply(self, status, body, content_type="application/json"):
            data = body.encode() if isinstance(body, str) else body
            self.send_response(status)
            self.send_header("content-type", content_type)
            self.send_header("content-length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_GET(self):
            if self.path == "/healthz":
                self.reply(200, "ok\n", "text/plain")
            else:
                self.reply(404, '{"error": "not found"}')

        def do_POST(self):
            if self.path != "/read":
                self.reply(404, '{"error": "not found"}')
                return
            size = int(self.headers.get("content-length") or 0)
            if size <= 0 or size > MAX_BYTES:
                self.reply(400, '{"error": "no image or too big"}')
                return
            image = self.rfile.read(size)
            try:
                result = engine(image)
            except Exception as err:  # noqa: BLE001 - a broken image, say so
                logging.warning("reading failed: %s", type(err).__name__)
                self.reply(422, '{"error": "unreadable image"}')
                return
            boxes = result.boxes if result.boxes is not None else []
            lines = []
            for text, box, score in zip(result.txts or (), boxes, result.scores or ()):
                xs = [float(p[0]) for p in box]
                ys = [float(p[1]) for p in box]
                lines.append(
                    {
                        "text": text,
                        "box": [min(xs), min(ys), max(xs), max(ys)],
                        "score": float(score),
                    }
                )
            self.reply(200, json.dumps({"lines": lines}))

        def log_message(self, format, *args):
            # No access log: postamt logs what it needs.
            pass

    host, port = args.listen.rsplit(":", 1)
    server = HTTPServer((host, int(port)), Handler)
    logging.info("listening on %s", args.listen)
    server.serve_forever()


if __name__ == "__main__":
    main()

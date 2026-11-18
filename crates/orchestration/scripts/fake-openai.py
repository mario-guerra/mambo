#!/usr/bin/env python3
import json
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

RESPONSES = [
    "```verdict\nREPORT\n```",
    "```verdict\nHOLD\n```\nDEFECT: revise this plan",
    "```verdict\nREPORT\n```",
    "```verdict\nGO\n```\nDEFECT: final critique diagnosis",
    "```verdict\nGO\n```",
    "```verdict\nREPORT\n```",
]
lock = threading.Lock()
counter = 0

class Handler(BaseHTTPRequestHandler):
    def do_POST(self):
        global counter
        length = int(self.headers.get("content-length", "0"))
        body = json.loads(self.rfile.read(length))
        with lock:
            content = RESPONSES[counter % len(RESPONSES)]
            payload = json.dumps({
                "choices": [{"message": {"content": content}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 100, "completion_tokens": 20,
                          "prompt_tokens_details": {"cached_tokens": 10}},
                "model": body.get("model", "fixture")
            }).encode()
            time.sleep(0.5)
            self.send_response(200)
            self.send_header("content-type", "application/json")
            self.send_header("content-length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
            counter += 1
    def log_message(self, *_):
        pass

ThreadingHTTPServer(("127.0.0.1", 18080), Handler).serve_forever()

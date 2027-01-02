"""Stands in for a language model in the tests: answers like one, but only knows the words of
page.html, in the languages of page.tsv. words.py PORT; as a program (codex) it reads the
question from its input."""
import json, os, re, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

plain = lambda t: re.sub(r"\W+", "", re.sub("⟦[0-9]+⟧", "", t)).lower()
rows = [l.rstrip("\n").split("\t") for l in open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "page.tsv"), encoding="utf8")]
known = {(to, plain(r[0])): r[i] for i, to in enumerate(rows[0]) for r in rows[1:]}


def lines(asked):
    """Each piece as a line of JSON."""
    q = json.loads(asked)
    for p in q["pieces"]:
        if (q["to"], plain(p["text"])) not in known:
            print("UNKNOWN", p["text"].encode("ascii", "replace").decode(), file=sys.stderr, flush=True)
        yield json.dumps({"id": p["id"], "text": known.get((q["to"], plain(p["text"])), p["text"])}, ensure_ascii=False) + "\n"


class Service(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def answer(self, status, body, kind="application/json"):
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        self.answer(200, json.dumps({"data": [{"id": "small-flash"}, {"id": "large"}]}).encode())

    def do_POST(self):
        q = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        print("ASKED", self.path, q["model"], "with a key" if self.headers.get("Authorization") else "without a key", flush=True)
        said = q["messages"][-1]["content"]
        if isinstance(said, list):
            print("PICTURE", len(said[0]["image_url"]["url"]), flush=True)
            said = said[-1]["text"]
        part = lambda l: "data: " + json.dumps({"choices": [{"delta": {"content": l}}]}) + "\n\n"
        self.answer(200, "".join(map(part, lines(said))).encode(), "text/event-stream")


if __name__ == "__main__":
    if len(sys.argv) == 2 and sys.argv[1].isdigit():
        ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Service).serve_forever()
    sys.stdin.reconfigure(encoding="utf8")
    sys.stdout.reconfigure(encoding="utf8")
    text = sys.stdin.read()
    print("with", sys.argv[1:], "in", os.listdir("."), file=sys.stderr)
    sys.stdout.writelines(lines(text[text.rindex('{"to"'):]))

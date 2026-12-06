#!/usr/bin/env python3
"""Runs JavaScript in a debug build of the GlideSend app and prints what it returns.

Start the app with GLIDESEND_DEV_PAGE_DIR=<dir> (debug builds only, see
crates/glidesend-app/src/devpage.rs), then:

    python3 scripts/dev/page.py <dir> 'return document.title'
    python3 scripts/dev/page.py <dir> --snapshot out.html assets/main.css

--snapshot saves the page as a standalone HTML file with the stylesheet inlined, to look at in
any browser at any window size.
"""
import json
import os
import sys
import time


def run(folder, js, timeout=10.0):
    result = os.path.join(folder, "result.json")
    if os.path.exists(result):
        os.remove(result)
    tmp = os.path.join(folder, "run.js.tmp")
    with open(tmp, "w", encoding="utf-8") as f:
        f.write(js)
    os.replace(tmp, os.path.join(folder, "run.js"))
    deadline = time.time() + timeout
    while time.time() < deadline:
        if os.path.exists(result):
            with open(result, encoding="utf-8") as f:
                return json.load(f)
        time.sleep(0.1)
    raise SystemExit("no answer from the app (is it a debug build started with GLIDESEND_DEV_PAGE_DIR?)")


def main():
    if len(sys.argv) < 3:
        raise SystemExit(__doc__)
    folder = sys.argv[1]
    if sys.argv[2] == "--snapshot":
        out, css = sys.argv[3], sys.argv[4]
        answer = run(folder, "return document.documentElement.outerHTML")
        html = answer.get("ok") or ""
        with open(css, encoding="utf-8") as f:
            style = f.read()
        # The page's own stylesheet link points into the app; the copy carries it inline.
        html = html.replace(
            "</head>", '<meta charset="utf-8"><style>' + style + "</style></head>", 1
        )
        with open(out, "w", encoding="utf-8") as f:
            f.write("<!DOCTYPE html>" + html)
        print(out)
        return
    print(json.dumps(run(folder, sys.argv[2]), ensure_ascii=False, indent=1))


if __name__ == "__main__":
    main()

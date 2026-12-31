"""Opens the built Photal as a user would and works in it: python tools/window_check.py <photal> <photal-cli> <out folder>

The window is driven through its own control channel (docs/control-protocol.md) with a settings folder of its own, so nothing
of the user's is touched. It checks that the window opens and draws, in English and in Arabic; that Help holds Support above
About; that an AI tool asks before its model is downloaded; and that after the download the tool works. A picture of every
step is kept in <out folder>. Standard library only.
"""
from __future__ import annotations

import base64
import json
import os
import re
import socket
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

PORT = 7878
HERE = Path(__file__).resolve().parent.parent
PHOTO = HERE / "examples" / "pictures" / "vase.jpg"


class Window:
    def __init__(self, program: Path, home: Path, models: Path):
        self.token = home / "token.txt"
        env = os.environ | {"PHOTAL_CONFIG_DIR": str(home / "settings"), "PHOTAL_MODELS_DIR": str(models)}
        self.log = open(home / "window.log", "w", encoding="utf-8")
        self.app = subprocess.Popen([str(program), "--control", str(PORT), "--control-token-file", str(self.token),
                                     "--automation-read-root", str(HERE.anchor), "--automation-write-root", str(home)],
                                    env=env, stdout=self.log, stderr=self.log)
        end = time.time() + 120
        while True:
            try:
                self.sock = socket.create_connection(("127.0.0.1", PORT), timeout=90)
                break
            except OSError:
                if self.app.poll() is not None or time.time() > end:
                    raise SystemExit("the window did not open: " + (home / "window.log").read_text("utf-8", "replace")[-3000:])
                time.sleep(1)
        self.lines, self.n = self.sock.makefile("rb"), 0
        self.ask("auth", token=self.token.read_text("utf-8").strip())

    def ask(self, method: str, **params):
        self.n += 1
        self.sock.sendall((json.dumps({"id": self.n, "method": method, "params": params}) + "\n").encode())
        answer = json.loads(self.lines.readline())
        if not answer.get("ok"):
            raise SystemExit(f"{method} {params}: {answer.get('error')}")
        return answer.get("result")

    def menu(self, item: str, **params):
        return self.ask("ui.menu.invoke", id=item, **({"params": params} if params else {}))

    def do(self, command: str, **params):
        return self.ask("engine.execute", command=command, params=params)

    def keep_cpu(self):
        """A machine without a graphics card is told so once, over the window: its Keep Using CPU button is pressed."""
        time.sleep(3)
        state = self.ask("ui.inspect")
        if not state.get("gpuFallbackNotice"):
            return
        x = 0 if sys.platform == "darwin" else -128
        self.ask("ui.click", x=state["window"]["width"] / 2 + x, y=state["window"]["height"] / 2 + 84)
        time.sleep(2)
        if self.ask("ui.inspect").get("gpuFallbackNotice"):
            raise SystemExit("the graphics notice did not close")

    def shot(self, file: Path) -> bytes:
        time.sleep(1.5)
        answer = self.ask("ui.screenshot")
        text = json.dumps(answer)
        data = base64.b64decode(max(re.findall(r'"([A-Za-z0-9+/=]{1000,})"', text), key=len))
        file.write_bytes(data)
        print(f"{file.name}: {len(data)} bytes", flush=True)
        if len(data) < 20_000:
            raise SystemExit(f"{file.name} is nearly empty: the window draws nothing")
        return data

    def close(self):
        self.sock.close()
        self.app.terminate()
        self.app.wait(30)


def cli(program: Path, *args, **env) -> dict:
    done = subprocess.run([str(program), *map(str, args)], capture_output=True, text=True, encoding="utf-8", env=os.environ | env)
    if done.returncode:
        raise SystemExit(f"photal-cli {args}: {done.stdout[-800:]}{done.stderr[-2000:]}")
    lines = [line for line in done.stdout.splitlines() if line.startswith("{")]
    return json.loads(lines[-1]) if lines else {}


def main(program: Path, command: Path, out: Path) -> None:
    out.mkdir(parents=True, exist_ok=True)
    home, models = out / "home", out / "models"
    home.mkdir(exist_ok=True)
    poster, poster_ar = home / "poster.psd", home / "poster-ar.psd"
    cli(command, "design", "--template", "event-poster", "--lang", "en", "--out", home / "poster.png", "--save", poster)
    cli(command, "design", "--template", "event-poster", "--lang", "ar", "--out", home / "poster-ar.png", "--save", poster_ar)
    # Every ready design in both languages: one asks for a texture or an icon that only the installed folder can bring.
    ready = [t["name"] for t in cli(command, "design", "--list", "templates")["templates"]]
    with ThreadPoolExecutor(4) as pool:
        list(pool.map(lambda t: cli(command, "design", "--template", t[0], "--lang", t[1], "--out", home / f"{t[0]}-{t[1]}.png"), [(n, lang) for n in ready for lang in ("en", "ar")]))
    print(f"{len(ready)} ready designs", flush=True)

    w = Window(program, home, models)
    try:
        w.ask("ui.resize", width=1600, height=1000)
        w.do("prefs.set", path="interface.language", value="en")
        w.keep_cpu()
        w.shot(out / "01-start.png")
        titles = json.dumps(w.ask("ui.menu.list"))
        order = [titles.find(f'"{i}"') for i in ("help.reportIssue", "help.checkForUpdates", "help.support", "help.about")]
        if -1 in order or order != sorted(order):
            raise SystemExit(f"the Help menu is not in order: {order}")
        w.ask("app.open", path=str(poster))
        w.shot(out / "02-poster.png")
        about = w.menu("help.about")
        w.shot(out / "03-about.png")
        w.ask("ui.dialog.cancel", dialog=about["dialog"])
        w.do("prefs.set", path="interface.language", value="ar")
        w.ask("app.open", path=str(poster_ar))
        w.shot(out / "04-arabic.png")
        w.do("prefs.set", path="interface.language", value="en")
        w.ask("app.open", path=str(PHOTO))
        w.shot(out / "05-photo.png")

        w.menu("ai.removeBackground")
        w.shot(out / "06-asks-first.png")
        if any(models.glob("*")):
            raise SystemExit("a model came before the user said yes")
        w.ask("ui.key", key="Escape")
        for model in ("cutout", "select", "fill", "upscale"):
            cli(command, "models", "get", model, PHOTAL_MODELS_DIR=str(models))
            print(f"downloaded {model}", flush=True)
        w.menu("ai.removeBackground")
        for _ in range(120):
            time.sleep(2)
            state = w.do("ai.status")
            if not state["running"]:
                break
        print(json.dumps(state)[:600], flush=True)
        if state["running"] or "error" in (state.get("finished") or {}):
            raise SystemExit("removing the background did not work")
        w.shot(out / "07-background-removed.png")
    finally:
        w.close()

    # The same models from the command tool, on the files a user has.
    local = {"PHOTAL_MODELS_DIR": str(models)}
    cli(command, "cutout", PHOTO, "--out", out / "cutout.png", **local)
    cli(command, "select", PHOTO, "--point", "525,700", "--out", out / "select.png", **local)
    cli(command, "erase", PHOTO, "--region", out / "select.png", "--grow", "12", "--out", out / "erase.png", **local)
    cli(command, "upscale", out / "select.png", "--scale", "2", "--out", out / "upscale.png", **local)
    print("OK", flush=True)


if __name__ == "__main__":
    main(*(Path(a).resolve() for a in sys.argv[1:4]))

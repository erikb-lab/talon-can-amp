"""Drives gui.py --demo over HTTP: no hardware, no sound."""
import http.client
import json
import os
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
PORT = 8799
def start(port):
    q = subprocess.Popen([sys.executable, os.path.join(HERE, "../gui.py"), "--demo", "--no-browser", "--port", str(port)],
                         stdout=subprocess.PIPE, text=True)
    q.stdout.readline()
    return q


old = start(PORT + 1)               # a window that is still closing while the next one opens
p = start(PORT)
old.terminate()
old.wait()


def call(method, path, body=None, headers=None):
    c = http.client.HTTPConnection("127.0.0.1", PORT, timeout=20)
    c.request(method, path, body, {"X-Talon": "1"} if headers is None else headers)
    r = c.getresponse()
    return r.status, r.read()


def snap():
    c = http.client.HTTPConnection("127.0.0.1", PORT, timeout=5)
    c.request("GET", "/events")
    line = c.getresponse().readline()
    c.close()
    return json.loads(line[6:])


def until(what, cond, seconds=5):
    end = time.monotonic() + seconds
    while not cond(s := snap()):
        assert time.monotonic() < end, (what, s)
        time.sleep(0.05)
    return s


try:
    assert call("GET", "/")[0] == 200
    until("amp answers", lambda s: s["talon"])
    assert snap()["watts"] == 0.1 and snap()["mode"] == "idle"

    # Other web pages must not be able to use it.
    assert call("POST", "/api/tone?hz=200", headers={})[0] == 403
    assert call("GET", "/events", headers={"Host": "evil.example"})[0] == 403
    assert call("POST", "/api/tone?hz=200", headers={"Host": "evil.example", "X-Talon": "1"})[0] == 403
    assert snap()["mode"] == "idle"
    print("ok starts silent at 0.1 W, refuses other web pages")

    assert snap()["size"] == "small"
    for ask, got in ((500, 5), (-3, 0.05), (2, 2)):
        assert call("POST", f"/api/volume?watts={ask}")[0] == 200 and snap()["watts"] == got
    assert call("POST", "/api/volume?watts=nan")[0] == 400 and snap()["watts"] == 2
    call("POST", "/api/size?size=big"); call("POST", "/api/volume?watts=500")
    assert snap()["watts"] == 60 and snap()["max"] == 60
    call("POST", "/api/size?size=medium")
    assert snap()["watts"] == 20                        # a smaller speaker turns it down at once
    assert call("POST", "/api/size?size=huge")[0] == 400
    assert call("POST", "/api/tone?hz=25")[0] == 400        # deep bass only for a sub
    call("POST", "/api/size?size=sub")
    s = snap()
    assert s["watts"] == 0.1 and s["ohms"] is None and s["max"] == 60
    assert call("POST", "/api/tone?hz=25")[0] == 200 and call("POST", "/api/tone?hz=1000")[0] == 400
    until("sub tone", lambda s: s["mode"] == "playing" and s["what"] == 25)
    call("POST", "/api/size?size=small")                    # never leave 25 Hz on a small speaker
    until("sub tone stops", lambda s: s["mode"] == "idle", 2)
    call("POST", "/api/volume?watts=2")
    call("POST", "/api/volume?watts=4"); call("POST", "/api/size?size=full")
    s = snap()
    assert s["watts"] == 0.1 and s["max"] == 60
    assert call("POST", "/api/tone?hz=25")[0] == 200 and call("POST", "/api/tone?hz=10000")[0] == 200
    call("POST", "/api/size?size=small"); until("full range tone stops", lambda s: s["mode"] == "idle", 2)
    call("POST", "/api/volume?watts=2")
    print("ok full range: starts at 0.1 W, all tones")
    print("ok sub mode: starts at 0.1 W, deep tones only there")
    print("ok volume stays within the speaker size")

    call("POST", "/api/check")
    until("checks", lambda s: s["mode"] == "checking")
    s = until("finds the speaker", lambda s: s["mode"] == "idle" and s["ohms"])
    assert 3 < s["ohms"] < 4 and s["found"] and s["errorId"] == 0, s
    call("POST", "/api/check"); until("checks again", lambda s: s["mode"] == "checking")
    call("POST", "/api/stop"); until("check can be stopped", lambda s: s["mode"] == "idle", 2)
    print("ok speaker check")

    wav = os.path.join(tempfile.mkdtemp(), "a.wav")
    subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "sine=frequency=300:duration=3", wav], check=True)
    data = open(wav, "rb").read()
    for name in ("one.wav", "two.wav"):
        assert call("POST", f"/api/add?name={name}", data)[0] == 200
    status, body = call("POST", "/api/add?name=notes.txt", b"hello")
    assert status == 400 and b"no sound" in body
    a, b = snap()["tracks"]
    assert (a["title"], b["title"]) == ("one", "two") and abs(a["dur"] - 3) < 0.1 and "path" not in a
    call("POST", f"/api/play?id={a['id']}")
    until("plays", lambda s: s["mode"] == "playing" and s["pos"] > 0.5 and s["level"] > 0.05)
    call("POST", "/api/pause")
    s = until("pauses", lambda s: s["mode"] == "paused" and s["talon"]["state"] == 0)
    assert 0.5 < s["pos"] < 1.5, s
    call("POST", f"/api/play?id={a['id']}&start={s['pos']}")
    s2 = until("resumes", lambda s: s["mode"] == "playing")
    assert s2["pos"] >= s["pos"]
    until("goes on to the next track", lambda s: s["what"] == b["id"] and s["mode"] == "playing", 6)
    call("POST", f"/api/play?id={b['id']}&start=2.5")
    until("ends", lambda s: s["mode"] == "idle" and s["talon"]["state"] == 0, 5)
    print("ok add, play, pause, resume, next, seek, end")

    call("POST", "/api/tone?hz=200")
    until("tone", lambda s: s["mode"] == "playing" and s["kind"] == "tone" and s["talon"]["state"] == 1)
    for _ in range(5):
        call("POST", f"/api/play?id={a['id']}"); call("POST", "/api/tone?hz=440")
    until("quick switching", lambda s: s["mode"] == "playing" and s["what"] == 440)
    call("POST", "/api/stop")
    s = until("stops", lambda s: s["mode"] == "idle" and s["talon"]["state"] == 0, 1.5)
    call("POST", f"/api/play?id={a['id']}"); time.sleep(0.4)
    call("POST", f"/api/remove?id={a['id']}")
    s = until("removing what plays stops it", lambda s: s["mode"] == "idle" and len(s["tracks"]) == 1)
    assert s["errorId"] == 0, s["error"]
    print("ok tone, quick switching, stop, remove")
    call("POST", f"/api/play?id={b['id']}")
    until("plays at 18 kHz", lambda s: s["mode"] == "playing" and s["khz"] == 18 and s["pos"] > 0.6)
    call("POST", "/api/range?khz=15")
    s = until("range changes in place", lambda s: s["mode"] == "playing" and s["khz"] == 15 and s["level"] > 0.05)
    assert 0.5 < s["pos"] < 2, s
    assert call("POST", "/api/range?khz=40")[0] == 400
    call("POST", "/api/stop")
    print("ok pitch range can be switched while playing")

    # The PC output: sound sent to it reaches the player, and nothing else does.
    sinks = lambda: subprocess.run(["pactl", "list", "short", "sinks"], capture_output=True, text=True).stdout
    default = lambda: subprocess.run(["pactl", "get-default-sink"], capture_output=True, text=True).stdout.strip()
    assert "talon_amp_demo" in sinks() and default() != "talon_amp_demo"
    call("POST", "/api/live")
    until("live", lambda s: s["mode"] == "playing" and s["kind"] == "live" and s["talon"]["state"] == 1)
    time.sleep(1.5)
    assert snap()["level"] == 0 and snap()["mode"] == "playing", snap()     # silence keeps it running
    play = subprocess.Popen(["paplay", "--device=talon_amp_demo", wav])
    s = until("hears it", lambda s: s["level"] > 0.05)
    play.wait()
    until("silent again", lambda s: s["level"] == 0 and s["mode"] == "playing")
    call("POST", "/api/stop")
    until("live stops", lambda s: s["mode"] == "idle")
    print("ok Talon Amp output: carries sound, waits through silence")
finally:
    p.terminate()
    p.wait()
assert "talon_amp_demo" not in sinks(), "output left behind"
print("ok output is removed on exit")

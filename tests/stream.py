"""How smooth a watched stream is: nyxr's own receiving and drawing, over a real LiveKit server.

    python3 -m venv v && v/bin/pip install livekit numpy
    v/bin/python tests/stream.py LIVEKIT_SERVER TEST_PROGRAM [NAME...]

Each case runs in a network of its own, made with unshare and tc, so that it can lose and delay
packets without touching this computer's. Nothing leaves it. The test program is nyxr's, built with
CARGO_PROFILE_TEST_OPT_LEVEL=3 cargo test --no-run. Linux only, and not part of CI."""
import asyncio, base64, hashlib, hmac, json, os, subprocess, sys, tempfile, time
import numpy as np

KEY, SECRET = "devkey", "a-secret-only-for-this-test-0123456789"
CODECS = ["vp8", "h264", "av1", "vp9", "h265"]
# Name: codec, width, height, frames a second, bits a second, what happens on the way to the viewer.
CASES = {
    "clean30": ("h264", 1920, 1080, 30, 4_500_000, "delay 10ms"),
    "clean60": ("vp8", 1920, 1080, 60, 6_000_000, "delay 10ms"),
    "jitter30": ("h264", 1920, 1080, 30, 4_500_000, "delay 25ms 10ms 25%"),
    "jitter60": ("vp8", 1920, 1080, 60, 6_000_000, "delay 25ms 10ms 25%"),
    "loss30": ("h264", 1920, 1080, 30, 4_500_000, "delay 25ms loss 2%"),
    "loss60": ("vp8", 1920, 1080, 60, 6_000_000, "delay 25ms loss 2%"),
    "bursts60": ("vp8", 1920, 1080, 60, 6_000_000, "delay 25ms loss gemodel 0.5% 20%"),
    "far60": ("vp8", 1920, 1080, 60, 6_000_000, "delay 75ms 5ms loss 1%"),
    "narrow60": ("vp8", 1920, 1080, 60, 6_000_000, "delay 20ms rate 8mbit limit 200"),
    "h264_60": ("h264", 1920, 1080, 60, 6_000_000, "delay 25ms loss 2%"),
    "small60": ("vp8", 1280, 720, 60, 4_500_000, "delay 25ms 5ms loss 1%"),
    "vp9": ("vp9", 1920, 1080, 30, 4_500_000, "delay 25ms 5ms loss 1%"),
    "av1": ("av1", 1920, 1080, 30, 4_500_000, "delay 25ms 5ms loss 1%"),
    "h265": ("h265", 1920, 1080, 30, 4_500_000, "delay 25ms 5ms loss 1%"),
}
SECONDS, WARM = 16, 4
# How many share the same at once: STREAMS=10.
CONNS = ["a" + str(i or "") for i in range(int(os.environ.get("STREAMS", 1)))]


def token(who, room):
    b = lambda x: base64.urlsafe_b64encode(x).rstrip(b"=")
    now = int(time.time())
    grant = {"room": room, "roomJoin": True, "canPublish": True, "canSubscribe": True}
    body = {"iss": KEY, "sub": who, "nbf": now - 9, "exp": now + 600, "video": grant}
    head = b(b'{"alg":"HS256","typ":"JWT"}') + b"." + b(json.dumps(body).encode())
    return (head + b"." + b(hmac.new(SECRET.encode(), head, hashlib.sha256).digest())).decode()


class Game:
    """A large scene that moves, easy enough that OpenH264 leaves out no pictures at these rates."""

    def __init__(self, w, h):
        self.w, self.h = w, h
        rng = np.random.default_rng(1)
        big = np.zeros((h + 512, w + 1024), np.float32)
        for step, strong in ((64, 60), (16, 14)):
            n = rng.random((big.shape[0] // step + 1, big.shape[1] // step + 1), np.float32) - .5
            big += np.kron(n, np.ones((step, step), np.float32))[:big.shape[0], :big.shape[1]] * 2 * strong
        self.y = np.clip(big + 120, 20, 230).astype(np.uint8)
        self.u = (self.y[::2, ::2] // 4 + 100).astype(np.uint8)
        self.v = (150 - self.y[::2, ::2] // 5).astype(np.uint8)
        # What changes from one picture to the next, so that a stream has as many packets as a real one.
        self.fresh = [np.kron(rng.integers(-14, 15, (h // 3 // 8, w // 2 // 8)), np.ones((8, 8), int)).astype(np.int16) for _ in range(16)]

    def picture(self, n, stamp):
        w, h = self.w, self.h
        x = int(256 + 250 * np.sin(n / 90)) * 2
        y = int(128 + 120 * np.cos(n / 120)) * 2
        luma = self.y[y:y + h, x:x + w].copy()
        new = self.fresh[n * 7 % 16]
        part = luma[h // 3:h // 3 + new.shape[0], w // 4:w // 4 + new.shape[1]]
        part[:] = np.clip(part + new, 16, 235)
        for i in range(32):
            luma[:32, i * 32:i * 32 + 32] = 220 if stamp >> (31 - i) & 1 else 30
        u, v = (p[y // 2:y // 2 + h // 2, x // 2:x // 2 + w // 2] for p in (self.u, self.v))
        return luma.tobytes() + u.tobytes() + v.tobytes()


async def send(url, codec, w, h, fps, bits, secret, seconds, log):
    from livekit import rtc
    e2ee = None
    if secret != "-":
        opt = rtc.KeyProviderOptions(shared_key=secret.encode(), ratchet_window_size=0)
        e2ee = rtc.E2EEOptions(key_provider_options=opt)
    src = rtc.VideoSource(w, h, is_screencast=True)
    opt = rtc.TrackPublishOptions(source=rtc.TrackSource.SOURCE_SCREENSHARE, video_codec=CODECS.index(codec), simulcast=False,
                                  video_encoding=rtc.VideoEncoding(max_bitrate=bits, max_framerate=fps),
                                  video_encoder=rtc.VideoEncoderBackend.ENCODER_BACKEND_SOFTWARE)
    # Everyone shares the same.
    rooms = []
    for conn in CONNS:
        lk = rtc.Room()
        await lk.connect(url, token("user_77_" + conn, "r"), rtc.RoomOptions(e2ee=e2ee, auto_subscribe=False))
        t = rtc.LocalVideoTrack.create_video_track("screen", src)
        await lk.local_participant.publish_track(t, opt)
        rooms.append(lk)
    game, sent, began = Game(w, h), [], time.monotonic()
    n = 0
    while time.monotonic() < began + seconds:
        await asyncio.sleep(max(began + n / fps - time.monotonic(), 0))
        stamp = int(time.monotonic() * 1000) & 0xffffffff
        data = await asyncio.to_thread(game.picture, n, stamp)
        src.capture_frame(rtc.VideoFrame(w, h, rtc.VideoBufferType.I420, data))
        sent.append(stamp)
        n += 1
        if n % (5 * fps) == 0:
            for r in await t.get_stats():
                if r.HasField("outbound_rtp"):
                    o = r.outbound_rtp.outbound
                    print(f"sender: {o.frames_encoded} encoded of {n}, {o.frames_per_second} fps, target {o.target_bitrate / 1e6:.1f} Mbit/s, "
                          f"sent {r.outbound_rtp.sent.bytes_sent * 8e-6 * fps / n:.1f}, {o.encoder_implementation}, encoding {o.total_encode_time / max(o.frames_encoded, 1) * 1000:.1f} ms", flush=True)
    json.dump(sent, open(log, "w"))
    for lk in rooms:
        await lk.disconnect()


def numbers(sent, seen, fps, there):
    """What the viewer saw between WARM and the end. `there` is when it began and stopped looking."""
    begin = max(sent[0], there[0]) + WARM * 1000
    end = min(sent[-1], there[1]) - 1500
    sent = [s for s in sent if begin <= s <= end]
    known = set(sent)
    rows, last = [], None
    for l in seen:
        us, stamp = int(l[0]), int(l[1])
        if stamp in known and stamp != last:
            rows.append((us / 1000, stamp))
            last = stamp
    if len(rows) < 10:
        return {"shown": 0.0, "of": fps}
    at, stamps = np.array(rows, float).T
    gaps, steps = np.diff(at), np.diff(stamps)
    late = at - stamps
    usual = 1000 / fps
    frozen = gaps[gaps > max(3 * usual, usual + 150)]
    span = (sent[-1] - sent[0]) / 1000
    return {"shown": round(len(set(stamps)) / span, 1), "of": round(len(sent) / span, 1), "missing%": round(100 * (1 - len(set(stamps)) / len(sent)), 1),
            "uneven_p95_ms": round(float(np.percentile(np.abs(gaps - steps), 95)), 1),
            "uneven_mean_ms": round(float(np.abs(gaps - steps).mean()), 1),
            "longest_gap_ms": round(float(gaps.max())), "freezes": len(frozen), "frozen_ms": round(float(frozen.sum())),
            "delay_p50_ms": round(float(np.median(late))), "delay_p95_ms": round(float(np.percentile(late, 95)))}


# Inside the network: the server and the sender are here, the viewer is behind the bad link.
INSIDE = r"""
set -e
ip link set lo up
unshare -n sleep 60 & P=$!
sleep 0.3
ip link add name veths type veth peer name vethc netns $P
ip addr add 10.9.0.1/24 dev veths; ip link set veths up
nsenter -t $P -n sh -c 'ip addr add 10.9.0.2/24 dev vethc; ip link set vethc up; ip link set lo up'
tc qdisc add dev veths root netem ${LINK/limit/ limit}
"$SERVER" --config-body "$CONF" --node-ip 10.9.0.1 > $DIR/server.log 2>&1 & S=$!
for i in $(seq 50); do (exec 3<>/dev/tcp/10.9.0.1/7880) 2>/dev/null && break; sleep 0.1; done
"$PY" ${SENDER:-"$ME" --send} ws://10.9.0.1:7880 $SEND $DIR/sent > $DIR/sender.log 2>&1 & X=$!
sleep ${LEAD:-1.5}
nsenter -t $P -n "$VIEWER" --ignored --nocapture --exact voice::tests::watch_someone > $DIR/viewer.log 2>&1 || true
wait $X || true
kill $S $P 2>/dev/null || true
"""


def busy():
    """How much of this computer is busy, from 0 to 1."""
    at = lambda: [int(x) for x in open("/proc/stat").readline().split()[1:9]]
    a = at()
    time.sleep(1)
    d = [y - x for x, y in zip(a, at())]
    return 1 - (d[3] + d[4]) / sum(d)


def quiet():
    """Waits for other work on this computer to end: it would be measured too."""
    for _ in range(100):
        if busy() < .12 and busy() < .12:
            return
    print("this computer stays busy, so don't trust these numbers", file=sys.stderr)


def run(server, viewer, name, secret="-", window=(2560, 1440), keep=None):
    codec, w, h, fps, bits, link = CASES[name]
    d = keep or tempfile.mkdtemp(prefix="stream-")
    os.makedirs(d, exist_ok=True)
    conf = {"port": 7880, "bind_addresses": ["0.0.0.0"], "keys": {KEY: SECRET}, "logging": {"level": "info"},
            "room": {"enabled_codecs": [{"mime": m} for m in ("audio/opus", "video/vp8", "video/h264", "video/vp9", "video/av1", "video/h265")]},
            "rtc": {"tcp_port": 7881, "udp_port": 7882, "node_ip": "10.9.0.1", "use_external_ip": False}}
    if " limit " not in link:
        link += " limit 5000"
    env = {**os.environ, "SERVER": server, "VIEWER": viewer, "PY": sys.executable, "ME": os.path.abspath(__file__), "DIR": d, "LINK": link,
           "CONF": json.dumps(conf), "SEND": f"{codec} {w} {h} {fps} {bits} {secret} {SECONDS + 1}",
           "NYXR_WATCH": f"ws://10.9.0.1:7880 {token('user_55_b', 'r')} {secret} {",".join(CONNS)} {SECONDS} {window[0]} {window[1]} {d}/seen"}
    subprocess.run(["unshare", "-Urn", "bash", "-c", INSIDE], env=env, timeout=70, check=False)
    try:
        sent, seen = json.load(open(d + "/sent")), [l.split() for l in open(d + "/seen")]
        # Not from the first to the last picture, or a stream that stops for good would look smooth.
        looked = [l.split()[1:] for l in open(d + "/viewer.log") if l.startswith("looked: ")]
        if not looked:
            raise ValueError("the viewer did not get to its end")
        there = [int(v) / 1000 for v in looked[0]]
        all = [numbers(sent, [l for l in seen if l[5] == str(n)], fps, there) for n in range(len(CONNS))]
        # Of several, the one that was shown worst.
        got = min(all, key=lambda r: r["shown"])
        if len(all) > 1:
            got = {**got, "all_shown": [r["shown"] for r in all], "all_freezes": sum(r.get("freezes", 0) for r in all)}
        used = [l[6:].strip() for l in open(d + "/viewer.log") if l.startswith("used: ")]
        got["used"] = used[0] if used else ""
    except (OSError, ValueError) as e:
        got = {"failed": str(e)}
    # When the sender leaves out pictures itself, the rest says nothing about nyxr.
    lines = [l.split() for l in open(d + "/sender.log") if l.startswith("sender: ")]
    encoded = round(100 * int(lines[-1][1]) / int(lines[-1][4].strip(","))) if lines else 0
    return {"case": name, "codec": codec, "encoded%": encoded, **got, "logs": d}


def main():
    if sys.argv[1] == "--send":
        url, codec, w, h, fps, bits, secret, seconds, log = sys.argv[2:]
        return asyncio.run(send(url, codec, int(w), int(h), int(fps), int(bits), secret, float(seconds), log))
    from concurrent.futures import ThreadPoolExecutor
    names = [a for a in sys.argv[3:] if not a.startswith("-")] or list(CASES)
    secret = "s" if "--locked" in sys.argv else "-"
    jobs = int(os.environ.get("JOBS", 2))
    with ThreadPoolExecutor(jobs) as pool:
        for i in range(0, len(names), jobs):
            quiet()
            for again in range(3):
                work = pool.map(lambda n: run(sys.argv[1], sys.argv[2], n, secret), names[i:i + jobs])
                time.sleep(3)
                # Two streams take about a third of 16 processors.
                loads = [busy() for _ in range(SECONDS - 4)]
                got = list(work)
                if max(loads) < .6:
                    break
                quiet()
            for r in got:
                print(json.dumps({**r, "busy%": round(100 * max(loads))}), flush=True)


if __name__ == "__main__":
    main()

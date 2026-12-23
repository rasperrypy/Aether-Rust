#!/usr/bin/env python3
"""Mesure les stats de performance d'Aether Server dans plusieurs situations.

Situations mesurees :
  1. Demarrage (temps jusqu'au port ouvert, RAM/CPU)
  2. Repos (inactif)
  3. Monde default avec 1, 5 et 10 joueurs (login hors-ligne complet)
  4. Monde flat avec 5 joueurs
  5. Monde default, distance de vue 8, 5 joueurs

Chiffres TPS/MSpt : commande console `metrics`.
RAM/CPU : PowerShell Get-Process (WorkingSet64, CPU total).
"""

import json
import socket
import struct
import subprocess
import sys
import time
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BIN = ROOT / "target" / "release" / "aether-server.exe"
OUT = Path(__file__).resolve().with_name("perf_results.json")
PROTOCOL = 777


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def varint(n):
    n &= 0xFFFFFFFF
    out = b""
    while True:
        b = n & 0x7F
        n >>= 7
        if n:
            out += bytes([b | 0x80])
        else:
            out += bytes([b])
            return out


def read_varint_buf(b, i=0):
    num = 0
    shift = 0
    while True:
        c = b[i]
        i += 1
        num |= (c & 0x7F) << shift
        if not c & 0x80:
            return num, i
        shift += 7


def mc_string(s):
    b = s.encode()
    return varint(len(b)) + b


class Frame:
    def __init__(self, sock, threshold=-1):
        self.s = sock
        self.threshold = threshold

    def recv_exact(self, n):
        data = b""
        while len(data) < n:
            chunk = self.s.recv(n - len(data))
            if not chunk:
                raise EOFError("closed")
            data += chunk
        return data

    def read_varint(self):
        num = 0
        shift = 0
        while True:
            c = self.recv_exact(1)[0]
            num |= (c & 0x7F) << shift
            if not c & 0x80:
                return num
            shift += 7

    def read_packet(self):
        length = self.read_varint()
        body = self.recv_exact(length)
        if self.threshold >= 0:
            dlen, i = read_varint_buf(body)
            if dlen == 0:
                body = body[i:]
            else:
                body = zlib.decompress(body[i:])
        pid, i = read_varint_buf(body)
        return pid, body[i:]

    def send(self, pid, payload=b""):
        body = varint(pid) + payload
        if self.threshold >= 0:
            if len(body) >= self.threshold:
                c = zlib.compress(body)
                inner = varint(len(body)) + c
            else:
                inner = varint(0) + body
        else:
            inner = body
        self.s.sendall(varint(len(inner)) + inner)


def connect(port, timeout=5):
    s = socket.create_connection(("127.0.0.1", port), timeout=timeout)
    s.settimeout(timeout)
    return s


def status_ping(port):
    with connect(port) as s:
        f = Frame(s)
        f.send(0x00, varint(PROTOCOL) + mc_string("localhost") + struct.pack(">H", port) + varint(1))
        f.send(0x00)
        pid, payload = f.read_packet()
        # status_response: string json
        ln, i = read_varint_buf(payload)
        return json.loads(payload[i:i + ln].decode())


def login(port, name, timeout=20):
    """Connexion hors-ligne complete : login -> config -> play."""
    s = connect(port, timeout)
    f = Frame(s)
    f.send(0x00, varint(PROTOCOL) + mc_string("localhost") + struct.pack(">H", port) + varint(2))
    f.send(0x00, mc_string(name) + b"\x00" * 16)

    # login: attendre LOGIN_FINISHED (2), gerer la compression (3)
    while True:
        pid, _ = f.read_packet()
        if pid == 3:
            threshold, _ = read_varint_buf(_)
            f.threshold = threshold
        elif pid == 2:
            break
        elif pid == 0:
            raise RuntimeError("login disconnect")
    f.send(0x03)

    # configuration
    while True:
        pid, payload = f.read_packet()
        if pid == 15:  # SELECT_KNOWN_PACKS -> repondre liste vide
            f.send(0x07, varint(0))
        elif pid == 3:  # FINISH_CONFIGURATION
            f.send(0x03)
            break
        elif pid == 2:
            raise RuntimeError("config disconnect")

    # play : lire les paquets jusqu'au batch de chunks
    s.settimeout(timeout)
    while True:
        pid, _ = f.read_packet()
        if pid == 11:  # CHUNK_BATCH_FINISHED
            break
    s.settimeout(1.0)
    return s


def cpu_ram(pid):
    ps = (
        "$p = Get-Process -Id %d -ErrorAction SilentlyContinue; "
        "if ($p) { Write-Output \"$($p.WorkingSet64) $($p.CPU)\" }" % pid
    )
    r = subprocess.run(["powershell.exe", "-NoProfile", "-Command", ps],
                       capture_output=True, text=True, timeout=30)
    parts = r.stdout.strip().split()
    if len(parts) != 2:
        return None, None
    return int(parts[0]) / (1024 * 1024), float(parts[1])


def kill_tree(proc):
    subprocess.run(["taskkill", "/PID", str(proc.pid), "/T", "/F"],
                   capture_output=True, timeout=20)


def parse_metrics(lines):
    """Extrait tps, mspt_avg, mspt_p95, online, chunks_sent, packets_out."""
    out = {}
    for line in lines:
        if "MetricsSnapshot" in line:
            for key in ("tps", "mspt_avg", "mspt_p95", "online", "chunks_sent", "packets_out", "logins_total"):
                i = line.find(key + ":")
                if i >= 0:
                    rest = line[i + len(key) + 1:].strip()
                    if rest.startswith("{"):
                        continue
                    val = rest.split(",")[0].split(" ")[0]
                    try:
                        out[key] = float(val)
                    except ValueError:
                        pass
    return out


def run_case(name, level_type="default", players=0, view=4, rest=12):
    port = free_port()
    work = ROOT / "world" if level_type == "default" else ROOT / "world"
    work.mkdir(parents=True, exist_ok=True)
    # monde neuf pour chaque cas
    for child in work.rglob("*"):
        if child.is_file():
            try:
                child.unlink()
            except OSError:
                pass
    conf = ROOT / f".perf_{name}.toml"
    conf.write_text(
        f'bind = "127.0.0.1:{port}"\n'
        f'motd = "perf"\n'
        f'max_players = 20\n'
        f'view_distance = {view}\n'
        f'simulation_distance = {view}\n'
        f'online_mode = false\n'
        f'compression_threshold = 256\n'
        f'world_dir = "{work.as_posix()}"\n'
        f'level_name = "perf"\n'
        f'seed = 0\n'
        f'level_type = "{level_type}"\n'
        f'difficulty = "easy"\n'
        f'gamemode = "survival"\n'
        f'ops = []\n'
        f'whitelist_enabled = false\n'
        f'autosave_seconds = 0\n'
        f'keepalive_timeout_seconds = 30\n'
        f'spawn_passive_mobs = false\n',
        encoding="utf-8",
    )

    start = time.time()
    proc = subprocess.Popen(
        [str(BIN), "--config", str(conf)],
        cwd=str(ROOT),
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )

    def send(line):
        if proc.stdin:
            proc.stdin.write(line + "\n")
            proc.stdin.flush()

    while time.time() - start < 30:
        try:
            socket.create_connection(("127.0.0.1", port), timeout=0.3).close()
            break
        except OSError:
            time.sleep(0.1)
    boot = time.time() - start

    time.sleep(rest)
    ram_idle, cpu0 = cpu_ram(proc.pid)
    time.sleep(5)
    ram_idle2, cpu1 = cpu_ram(proc.pid)
    cpu_idle_pct = (cpu1 - cpu0) / 5.0 * 100.0 if cpu1 is not None else None

    pings = 0
    for _ in range(10):
        try:
            status_ping(port)
            pings += 1
        except Exception:
            pass
        time.sleep(0.1)

    conns = []
    for i in range(players):
        try:
            conns.append(login(port, f"Perf{i:02d}"))
        except Exception as exc:
            print("  login echec", i, repr(exc), flush=True)

    t_join = time.time()
    time.sleep(rest)
    send("metrics")
    time.sleep(0.7)
    send("list")
    time.sleep(0.5)
    ram_load, cpu2 = cpu_ram(proc.pid)
    cpu_load_pct = (cpu2 - cpu1) / max(time.time() - t_join, 1) * 100.0 if cpu2 is not None else None
    send("metrics")
    time.sleep(0.6)

    send("stop")
    try:
        out, _ = proc.communicate(timeout=15)
    except Exception:
        kill_tree(proc)
        out, _ = proc.communicate(timeout=5)

    for c in conns:
        try:
            c.close()
        except Exception:
            pass
    try:
        conf.unlink()
    except OSError:
        pass

    lines = out.splitlines()
    metrics = parse_metrics(lines)
    res = {
        "name": name,
        "level_type": level_type,
        "players": players,
        "view_distance": view,
        "boot_seconds": round(boot, 2),
        "ram_idle_mb": round(ram_idle, 1) if ram_idle else None,
        "ram_load_mb": round(ram_load, 1) if ram_load else None,
        "cpu_idle_pct": round(cpu_idle_pct, 2) if cpu_idle_pct is not None else None,
        "cpu_load_pct": round(cpu_load_pct, 2) if cpu_load_pct is not None else None,
        "pings_ok": pings,
        "metrics": metrics,
    }
    print(json.dumps(res, ensure_ascii=False), flush=True)
    return res


def main():
    results = []
    cases = [
        ("idle", dict(level_type="default", players=0, rest=12)),
        ("1p_default", dict(level_type="default", players=1, rest=12)),
        ("5p_default", dict(level_type="default", players=5, rest=12)),
        ("10p_default", dict(level_type="default", players=10, rest=15)),
        ("5p_flat", dict(level_type="flat", players=5, rest=12)),
        ("5p_view8", dict(level_type="default", players=5, view=8, rest=15)),
    ]
    for name, kw in cases:
        try:
            results.append(run_case(name, **kw))
        except Exception as exc:
            print("ERREUR %s: %r" % (name, exc), flush=True)
            results.append({"name": name, "error": repr(exc)})
    OUT.write_text(json.dumps(results, indent=2, ensure_ascii=False), encoding="utf-8")
    print("ecrit", OUT)


if __name__ == "__main__":
    main()

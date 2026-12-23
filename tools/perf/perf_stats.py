#!/usr/bin/env python3
"""Mesure les stats de performance d'Aether Server dans plusieurs situations.

Situations mesurees :
  1. Demarrage (temps jusqu'au port ouvert, RAM/CPU apres 5 s)
  2. Repos (inactif 15 s)
  3. Monde default avec 1 joueur puis 5 joueurs (ping status + login hors-ligne)
  4. Monde flat avec 5 joueurs

Les chiffres TPS/MSpt viennent de la commande console `metrics`.
La RAM/CPU viennent de la commande PowerShell Get-Process.
"""

import json
import os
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
DIFFICULTIES = ["peaceful", "easy", "normal", "hard"]
PROTOCOL = 777


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def varint(n):
    out = b""
    while True:
        b = n & 0x7F
        n >>= 7
        if n:
            out += bytes([b | 0x80])
        else:
            out += bytes([b])
            return out


def read_varint(sock):
    num = 0
    shift = 0
    while True:
        b = sock.recv(1)
        if not b:
            raise EOFError("closed")
        num |= (b[0] & 0x7F) << shift
        if not b[0] & 0x80:
            return num
        shift += 7


def packet(pid, payload):
    body = varint(pid) + payload
    return varint(len(body)) + body


def read_frame(sock):
    length = read_varint(sock)
    data = b""
    while len(data) < length:
        chunk = sock.recv(length - len(data))
        if not chunk:
            raise EOFError("closed")
        data += chunk
    rest = data
    # decode varint id
    num = 0
    shift = 0
    i = 0
    while True:
        b = rest[i]
        num |= (b & 0x7F) << shift
        i += 1
        if not b & 0x80:
            break
        shift += 7
    return num, rest[i:]


def mc_string(s):
    b = s.encode()
    return varint(len(b)) + b


def status_ping(port):
    with socket.create_connection(("127.0.0.1", port), timeout=5) as s:
        s.sendall(packet(0x00, varint(PROTOCOL) + mc_string("127.0.0.1") + struct.pack(">H", port) + varint(1)))
        s.sendall(packet(0x00))
        _, payload = read_frame(s)
        return json.loads(payload[varint_length(payload):].decode())


def varint_length(b):
    i = 0
    while b[i] & 0x80:
        i += 1
    return i + 1


def login(port, name, timeout=10):
    """Handshake + login hors-ligne. Retourne le socket connecte (drain en arriere-plan)."""
    s = socket.create_connection(("127.0.0.1", port), timeout=timeout)
    s.sendall(packet(0x00, varint(PROTOCOL) + mc_string("127.0.0.1") + struct.pack(">H", port) + varint(2)))
    s.sendall(packet(0x00, mc_string(name)))
    s.sendall(packet(0x03, mc_string(name) + b"\x00" * 16))
    s.settimeout(0.5)
    # drain in background would need thread; keep simple: read until timeout
    return s


def cpu_ram(pid):
    """RAM (MB) et CPU total (secondes) du processus via PowerShell."""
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


def run_case(name, level_type="default", players=0, view=4, rest=15, world_name=None):
    port = free_port()
    work = ROOT / "world" if world_name is None else ROOT / world_name
    work.mkdir(parents=True, exist_ok=True)
    # clean world to measure fresh generation
    for child in work.glob("*"):
        if child.is_file():
            child.unlink()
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

    # attendre que le port soit ouvert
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

    # ping status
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
        except Exception:
            pass
    time.sleep(rest)

    # demander les metriques console
    send("metrics")
    time.sleep(0.6)
    send("list")
    time.sleep(0.4)
    ram_load, cpu2 = cpu_ram(proc.pid)
    cpu_load_pct = (cpu2 - cpu1) / max(rest, 1) * 100.0 if cpu2 is not None else None

    send("metrics")
    time.sleep(0.5)

    # arreter proprement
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

    # parse des lignes metrics
    metrics = []
    for line in out.splitlines():
        if "metrics:" in line:
            metrics.append(line.split("metrics:", 1)[1].strip())

    res = {
        "name": name,
        "level_type": level_type,
        "players": players,
        "view_distance": view,
        "boot_seconds": round(boot, 2),
        "ram_idle_mb": round(ram_idle, 1) if ram_idle else None,
        "ram_idle_after_mb": round(ram_idle2, 1) if ram_idle2 else None,
        "ram_load_mb": round(ram_load, 1) if ram_load else None,
        "cpu_idle_pct": round(cpu_idle_pct, 1) if cpu_idle_pct is not None else None,
        "cpu_load_pct": round(cpu_load_pct, 1) if cpu_load_pct is not None else None,
        "pings_ok": pings,
        "metrics": metrics,
    }
    print(json.dumps(res, ensure_ascii=False), flush=True)
    return res


def main():
    results = []
    cases = [
        ("idle_default", dict(level_type="default", players=0, rest=15)),
        ("1player_default", dict(level_type="default", players=1, rest=15)),
        ("5players_default", dict(level_type="default", players=5, rest=15)),
        ("5players_flat", dict(level_type="flat", players=5, rest=15)),
        ("5players_view8", dict(level_type="default", players=5, view=8, rest=20)),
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

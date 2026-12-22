#!/usr/bin/env python3
"""Surveille le dossier et pousse chaque changement sur GitHub.

- Fait un commit apres un cooldown de 60 secondes (configurable via COOLDOWN).
- Pousse via git avec le token stocke, sans demander de confirmation.
- Les fichiers ignores par .gitignore (build, cibles, caches) ne partent pas.
"""

import os
import stat
import subprocess
import sys
import time

ROOT = os.path.dirname(os.path.abspath(__file__))
COOLDOWN = float(os.environ.get("COOLDOWN", "60"))
BRANCH = "main"
USER = "rasperrypy"
TOKEN_FILE = os.path.join(ROOT, ".freebuff", "gh_token")
GIT = "git"


def run(args, timeout=120):
    return subprocess.run(
        [GIT] + args,
        cwd=ROOT,
        capture_output=True,
        text=True,
        timeout=timeout,
    )


def log(msg):
    print(time.strftime("%H:%M:%S"), msg, flush=True)


def token_from_gcm():
    """Demande le token une seule fois a Git Credential Manager."""
    data = "protocol=https\nhost=github.com\nusername=%s\n\n" % USER
    try:
        r = subprocess.run(
            [GIT, "credential", "fill"],
            cwd=ROOT,
            input=data,
            capture_output=True,
            text=True,
            timeout=30,
        )
    except Exception:  # noqa: BLE001
        return None
    for line in r.stdout.splitlines():
        if line.startswith("password="):
            return line.split("=", 1)[1].strip() or None
    return None


def find_token():
    env_token = os.environ.get("GITHUB_TOKEN") or os.environ.get("GH_TOKEN")
    if env_token:
        return env_token.strip()
    if os.path.isfile(TOKEN_FILE):
        with open(TOKEN_FILE, "r", encoding="utf-8") as f:
            token = f.read().strip()
        if token:
            return token
    token = token_from_gcm()
    if token:
        os.makedirs(os.path.dirname(TOKEN_FILE), exist_ok=True)
        with open(TOKEN_FILE, "w", encoding="utf-8", newline="\n") as f:
            f.write(token)
    return token


def git_askpass(token):
    """Cree un script askpass temporaire pour fournir le token a git."""
    path = os.path.join(os.environ.get("TEMP", "/tmp"), ".freebuff-askpass.sh")
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write("#!/bin/sh\n")
        f.write('case "$1" in\n')
        f.write("  *Username*) echo x-access-token ;;\n")
        f.write("  *) echo '%s' ;;\n" % token.replace("'", "'\\''").replace("%", "%%"))
        f.write("esac\n")
    try:
        os.chmod(path, os.stat(path).st_mode | stat.S_IEXEC)
    except OSError:
        pass
    return path


def push(token):
    env = os.environ.copy()
    env["GIT_ASKPASS"] = git_askpass(token)
    env["GIT_TERMINAL_PROMPT"] = "0"
    try:
        r = subprocess.run(
            [GIT, "-c", "credential.helper=", "push", "origin", BRANCH],
            cwd=ROOT,
            capture_output=True,
            text=True,
            env=env,
            timeout=180,
        )
    except Exception as exc:  # noqa: BLE001
        log("push exception: %r" % (exc,))
        return False
    if r.returncode != 0:
        log("push echec: " + (r.stderr or r.stdout).strip()[:300])
        return False
    return True


def pending_files():
    r = run(["status", "--porcelain"])
    return [line for line in r.stdout.splitlines() if line.strip()]


def has_unpushed():
    r = run(["rev-list", "--count", "origin/%s..HEAD" % BRANCH])
    try:
        return int(r.stdout.strip() or "0") > 0
    except ValueError:
        return True


def main():
    token = find_token()
    if not token:
        log("Aucun token GitHub trouve. Definir GITHUB_TOKEN et relancer.")
        sys.exit(1)

    log("Watcher demarre dans %s (cooldown %ss)" % (ROOT, int(COOLDOWN)))
    last_change = None

    while True:
        time.sleep(3)
        try:
            files = pending_files()
            if files:
                if last_change is None:
                    last_change = time.time()
                    log(
                        "Changement detecte (%d fichier(s)), commit dans %ss"
                        % (len(files), int(COOLDOWN))
                    )
                elif time.time() - last_change < COOLDOWN:
                    continue

                run(["add", "-A"])
                staged = run(["diff", "--cached", "--quiet"])
                if staged.returncode == 1:
                    run(
                        [
                            "-c",
                            "user.name=" + USER,
                            "-c",
                            "user.email=%s@users.noreply.github.com" % USER,
                            "commit",
                            "--no-verify",
                            "-q",
                            "-m",
                            "Modification automatique",
                        ]
                    )
                    log("Commit cree")
                last_change = None

            if has_unpushed():
                if push(token):
                    log("Pousse sur GitHub")
        except Exception as exc:  # noqa: BLE001 - le watcher ne doit pas mourir
            log("erreur: %r" % (exc,))
            last_change = None
            time.sleep(5)


if __name__ == "__main__":
    main()

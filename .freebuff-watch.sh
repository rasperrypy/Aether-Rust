#!/bin/sh
# Surveille le dossier et crée un commit pour chaque modification.
# Le hook post-index-change envoie ensuite ce commit sur GitHub.
# Les fichiers ignorés par .gitignore (build, cibles, caches) ne sont pas pris.
cd "$(dirname "$0")" || exit 1
while true; do
  git add -A >/dev/null 2>&1
  git diff --cached --quiet >/dev/null 2>&1
  if [ $? -eq 1 ]; then
    git commit --no-verify -q -m "Modification automatique" >/dev/null 2>&1
  fi
  sleep 3
done

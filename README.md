# Aether Server

> Un serveur Minecraft: Java Edition 26.3 natif en Rust, sans Java à l'exécution.

[![Rust](https://img.shields.io/badge/Rust-1.85%2B-orange?logo=rust&logoColor=white)](rust-toolchain.toml)
[![Minecraft](https://img.shields.io/badge/Minecraft-Java%2026.3-3c8527?logo=minecraft&logoColor=white)](https://www.minecraft.net)
[![Protocol](https://img.shields.io/badge/protocol-777-6c5ce7)](https://wiki.vg/Protocol)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue)](LICENSE)
[![Last commit](https://img.shields.io/github/last-commit/rasperrypy/freebuff-local-project)](.)
[![Repo size](https://img.shields.io/github/repo-size/rasperrypy/freebuff-local-project)](.)

> Projet indépendant, non affilié à Mojang Studios ni à Microsoft.

## 📊 Performance (mesurée)

![Perf](https://quickchart.io/chart?w=680&h=360&c=%7B%22type%22%3A%20%22bar%22%2C%20%22data%22%3A%20%7B%22labels%22%3A%20%5B%22Repos%20%280%20joueur%29%22%2C%20%221%20joueur%22%2C%20%225%20joueurs%22%2C%20%225%20joueurs%2C%20vue%208%22%5D%2C%20%22datasets%22%3A%20%5B%7B%22label%22%3A%20%22RAM%20%28MB%29%22%2C%20%22data%22%3A%20%5B17.0%2C%2033.4%2C%2034.4%2C%2075.4%5D%2C%20%22backgroundColor%22%3A%20%22%23dea584%22%2C%20%22yAxisID%22%3A%20%22y%22%7D%2C%20%7B%22label%22%3A%20%22CPU%20%28%25%29%22%2C%20%22data%22%3A%20%5B0.0%2C%201.82%2C%206.49%2C%2017.94%5D%2C%20%22backgroundColor%22%3A%20%22%236c5ce7%22%2C%20%22yAxisID%22%3A%20%22y1%22%7D%5D%7D%2C%20%22options%22%3A%20%7B%22title%22%3A%20%7B%22display%22%3A%20true%2C%20%22text%22%3A%20%22Aether%20Server%3A%20RAM%20et%20CPU%20selon%20la%20situation%22%7D%2C%20%22scales%22%3A%20%7B%22yAxes%22%3A%20%5B%7B%22id%22%3A%20%22y%22%2C%20%22position%22%3A%20%22left%22%2C%20%22ticks%22%3A%20%7B%22beginAtZero%22%3A%20true%7D%2C%20%22scaleLabel%22%3A%20%7B%22display%22%3A%20true%2C%20%22labelString%22%3A%20%22RAM%20%28MB%29%22%7D%7D%2C%20%7B%22id%22%3A%20%22y1%22%2C%20%22position%22%3A%20%22right%22%2C%20%22ticks%22%3A%20%7B%22beginAtZero%22%3A%20true%7D%2C%20%22gridLines%22%3A%20%7B%22drawOnChartArea%22%3A%20false%7D%2C%20%22scaleLabel%22%3A%20%7B%22display%22%3A%20true%2C%20%22labelString%22%3A%20%22CPU%20%28%25%29%22%7D%7D%5D%7D%7D%7D)

| Situation | RAM | CPU | TPS | MSPT moyen | Chunks envoyés |
| :--- | ---: | ---: | ---: | ---: | ---: |
| Repos (0 joueur) | 17,0 Mo | 0,0 % | 20,0 | 0,006 ms | 0 |
| 1 joueur (monde `default`) | 33,4 Mo | 1,8 % | 20,0 | 0,009 ms | 81 |
| 5 joueurs (monde `default`) | 34,4 Mo | 6,5 % | 20,0 | 0,010 ms | 405 |
| 5 joueurs (monde `flat`) | 34,3 Mo | 4,1 % | 20,0 | 0,009 ms | 405 |
| 5 joueurs, vue 8 | 75,4 Mo | 17,9 % | 20,0 | 0,010 ms | 1 445 |

Mesuré le 23/12/2026 avec le binaire release, sur Windows x64 (machine de développement). Démarrage : 0,43 s. TPS et MSPT lus par la commande console `metrics` ; RAM (WorkingSet) et CPU par PowerShell. Script et résultats bruts : `tools/perf/perf_stats.py`, `tools/perf/perf_results.json`.

## ✨ Features

* **Protocole 26.3 natif :** ping, login hors-ligne, compression zlib, 32 registres identiques à vanilla.
* **Entrée en jeu complète :** chunks, lumière, météo, bordure, 44 biomes et superflat.
* **Gameplay :** pose et casse de blocs, gravité du sable, eau et lave simplifiées, lumière dynamique (ciel et blocs), coffres, fourneaux et artisanat 2×2/3×3 avec recettes officielles 26.3, créatures passives et hostiles (zombie, squelette, creeper, araignée), survie, PvP, redstone simplifiée (fils, levier, torche, bloc, lampe).
* **Persistance :** Anvil (blocs, entités de bloc, créatures et objets au sol), `level.dat`, données joueur et `access.json`.
* **27 commandes** en jeu, console, plusieurs joueurs, complétion tabulaire.

## 🚀 Quick Start

### Prerequisites

* Rust stable >= 1.85 (Java non requis)

### Installation

```bash
git clone https://github.com/rasperrypy/freebuff-local-project.git
cd freebuff-local-project
cargo build --release
```

## 💻 Usage

```bash
cp aether.example.toml aether.toml
./target/release/aether-server --config aether.toml
```

Le serveur écoute sur `127.0.0.1:25565` en mode hors-ligne, monde dans `./world`.

*Pour les détails et les limites, voir [IMPLEMENTATION_STATUS.md](IMPLEMENTATION_STATUS.md) et [KNOWN_LIMITATIONS.md](KNOWN_LIMITATIONS.md).*

## ⚙️ Configuration

| Variable | Description | Default |
| :--- | :--- | :--- |
| `online_mode` | Mode en ligne (Mojang) | `false` |
| `level_type` | Générateur de terrain | `default` |
| `view_distance` | Distance de vue | `4` |
| `spawn_passive_mobs` | Animaux passifs près des joueurs | `true` |

*Guide complet : [docs/fr/GUIDE_FR.md](docs/fr/GUIDE_FR.md).*

## 📄 License

Distribué sous licence MIT. Voir [LICENSE](LICENSE).

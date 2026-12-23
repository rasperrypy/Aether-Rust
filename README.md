# Aether Server

> Un serveur Minecraft: Java Edition 26.3 natif en Rust, sans Java à l'exécution.

[![Rust](https://img.shields.io/badge/Rust%20vs%20Java-f74c00%20%7C%205382a1?logo=rust&logoColor=white)](rust-toolchain.toml)
[![Java](https://img.shields.io/badge/Java-non%20requis-5382a1?logo=openjdk&logoColor=white)](aether.example.toml)
[![Minecraft](https://img.shields.io/badge/Minecraft-Java%2026.3-3c8527?logo=minecraft&logoColor=white)](https://www.minecraft.net)
[![Protocol](https://img.shields.io/badge/protocol-777-6c5ce7)](https://wiki.vg/Protocol)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue)](LICENSE)
[![Last commit](https://img.shields.io/github/last-commit/rasperrypy/freebuff-local-project)](.)
[![Repo size](https://img.shields.io/github/repo-size/rasperrypy/freebuff-local-project)](.)

> Projet indépendant, non affilié à Mojang Studios ni à Microsoft.

## 📊 Rust vs Java

![Rust vs Java](https://quickchart.io/chart?w=460&h=230&devicePixelRatio=2&c=%7B%22type%22%3A%20%22horizontalBar%22%2C%20%22data%22%3A%20%7B%22labels%22%3A%20%5B%22Aether%20Server%20%28Rust%29%22%2C%20%22Java%20/%20JVM%22%5D%2C%20%22datasets%22%3A%20%5B%7B%22label%22%3A%20%22Lignes%20de%20code%22%2C%20%22data%22%3A%20%5B19199%2C%200%5D%2C%20%22backgroundColor%22%3A%20%5B%22%23f74c00%22%2C%20%22%235382a1%22%5D%2C%20%22borderColor%22%3A%20%5B%22%23b83a00%22%2C%20%22%233a5f78%22%5D%2C%20%22borderWidth%22%3A%201%2C%20%22borderRadius%22%3A%206%2C%20%22maxBarThickness%22%3A%2034%7D%5D%7D%2C%20%22options%22%3A%20%7B%22responsive%22%3A%20false%2C%20%22animation%22%3A%20false%2C%20%22legend%22%3A%20%7B%22display%22%3A%20false%7D%2C%20%22layout%22%3A%20%7B%22padding%22%3A%20%7B%22top%22%3A%2010%2C%20%22right%22%3A%2074%2C%20%22bottom%22%3A%208%2C%20%22left%22%3A%2010%7D%7D%2C%20%22title%22%3A%20%7B%22display%22%3A%20true%2C%20%22text%22%3A%20%22Aether%20Server%20%3A%20Rust%20vs%20Java%22%2C%20%22fontSize%22%3A%2015%2C%20%22fontColor%22%3A%20%22%232d3436%22%2C%20%22padding%22%3A%206%7D%2C%20%22scales%22%3A%20%7B%22xAxes%22%3A%20%5B%7B%22ticks%22%3A%20%7B%22beginAtZero%22%3A%20true%2C%20%22fontColor%22%3A%20%22%23636e72%22%7D%2C%20%22gridLines%22%3A%20%7B%22color%22%3A%20%22%23e8e8e8%22%7D%7D%5D%2C%20%22yAxes%22%3A%20%5B%7B%22ticks%22%3A%20%7B%22fontColor%22%3A%20%22%232d3436%22%7D%7D%5D%7D%2C%20%22plugins%22%3A%20%7B%22datalabels%22%3A%20%7B%22display%22%3A%20true%2C%20%22color%22%3A%20%22%232d3436%22%2C%20%22anchor%22%3A%20%22end%22%2C%20%22align%22%3A%20%22right%22%2C%20%22offset%22%3A%206%2C%20%22font%22%3A%20%7B%22weight%22%3A%20%22bold%22%2C%20%22size%22%3A%2012%7D%7D%7D%7D%7D)

| | Rust | Java |
| :--- | ---: | ---: |
| Lignes de code | **19 199** | 0 |
| Fichiers sources | **38** | 0 |
| Crates / paquets | **14** | 0 |
| Java à l'exécution | **non** | oui |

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

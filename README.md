<div align="center">

# Aether Server

**Un serveur natif en Rust pour Minecraft: Java Edition 26.3**  
Protocole **777** · Data version **5023** · Sans Java à l'exécution

[![License](https://img.shields.io/badge/license-MIT-blue?style=for-the-badge)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-1.85%2B-orange?style=for-the-badge&logo=rust&logoColor=white)](rust-toolchain.toml)
[![Minecraft](https://img.shields.io/badge/Minecraft-Java%2026.3-3c8527?style=for-the-badge&logo=minecraft&logoColor=white)](https://www.minecraft.net)
[![Protocol](https://img.shields.io/badge/protocol-777-lightgrey?style=for-the-badge)](#)
[![Data version](https://img.shields.io/badge/data%20version-5023-lightgrey?style=for-the-badge)](#)

<br>

[![Lines of code](https://img.shields.io/badge/lines%20of%20code-18%20894-blue?style=flat-square)](#stats-du-projet)
[![Rust files](https://img.shields.io/badge/Rust%20files-38-blue?style=flat-square)](#stats-du-projet)
[![Crates](https://img.shields.io/badge/workspace%20crates-14-blue?style=flat-square)](#stats-du-projet)
[![Packages](https://img.shields.io/badge/workspace%20packages-19-blue?style=flat-square)](#stats-du-projet)
[![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-0078d7?style=flat-square)](#)
[![Status](https://img.shields.io/badge/status-en%20d%C3%A9veloppement-yellow?style=flat-square)](#)

</div>

<br>

> Aether Server est un projet indépendant. Il n'est ni affilié, ni approuvé, ni associé à Mojang Studios ou Microsoft.

Aether Server parle le protocole vanilla directement : aucun Java à l'exécution, et aucun serveur
Paper, Spigot, Fabric ou vanilla derrière lui.

---

## Sommaire

- [État actuel](#état-actuel)
- [Démarrage rapide](#démarrage-rapide)
- [Commandes](#commandes)
- [Stats du projet](#stats-du-projet)
- [Structure du workspace](#structure-du-workspace)
- [Tests et benchmarks](#tests-et-benchmarks)
- [Documentation](#documentation)
- [Licence](#licence)

---

## État actuel

Résumé honnête de ce qui fonctionne, ce qui est partiel et ce qui manque.

| Zone | État |
| --- | --- |
| Ping de liste des serveurs, ping legacy 0xFE, vérification de version de protocole | ✅ Fonctionne, couvert par tests d'intégration |
| Connexion hors-ligne (`OfflinePlayer:<name>`, UUID v3) | ✅ Fonctionne, couvert par tests d'intégration |
| Chemin crypto du mode en ligne (RSA-1024, AES-128/CFB8, `hasJoined`) | ⚠️ Implémenté et testé unitairement ; pas vérifié de bout en bout contre le serveur de session Mojang ni un client officiel |
| Compression (zlib, seuil depuis la config) | ✅ Fonctionne |
| Rejeu de l'état de configuration (32 registres, tags, recettes, advancements, commandes) | ✅ Fonctionne ; 32 payloads de registre identiques octet pour octet aux données officielles 26.3 |
| Séquence d'entrée en jeu (login, position, abilities, attributs, temps, météo, bordure, chunks, lumière) | ✅ Fonctionne ; les paquets de chunks plats sont identiques octet pour octet aux captures vanilla 26.3 |
| Générateurs : superflat et `default` multi-biomes (44 biomes, océans/rivières/plages, montagnes et sommets, couches de surface par biome, deepslate, grottes avec lave, bandes de minerais, arbres et plantes par biome, glace) | ✅ Fonctionne (règles de style vanilla ; pas le noise router de Mojang, donc graines différentes de vanilla ; voir limites) |
| Pose et casse de blocs, drops, blocs de gravité, écoulement d'eau simplifié, support des plantes | ✅ Fonctionne (simplifié, voir limites) |
| Créatures passives : vache, cochon, mouton, poule, lapin (apparition naturelle, errance, combat au corps à corps, butin) | ✅ Fonctionne (simplifié ; pas sauvegardé sur disque) |
| Mécaniques de survie : chute, vide, faim, régénération naturelle, mort, réapparition, entités d'objets au sol ramassables, mêlée du joueur, règle PvP | ✅ Fonctionne (simplifié, voir limites) |
| État persistant : régions Anvil, `level.dat` (temps, spawn, règles de jeu, état et minuteur de météo), `.dat` du joueur, `access.json` (ops, whitelist, bans) | ✅ Fonctionne ; vérifié par tests d'intégration, chargement de `access.json` par test unitaire |
| Commandes (27), console (`stop`, `save`, `list`, `metrics`, `say`), complétion tabulaire contextuelle | ✅ Sous-ensemble fonctionnel |
| Plusieurs joueurs (visibilité, tab list, chat, `/say`) | ✅ Fonctionne |
| Créatures hostiles, reproduction, nether/end, structures, ravines, aquifères complets, graines identiques à vanilla, redstone, écoulement de lave, block entities, fenêtres d'inventaire, crafting, mises à jour de lumière | ❌ **Non implémenté** |

**Important :** le client vanilla 26.3 officiel n'a **pas** été lancé contre ce serveur dans
l'environnement de build. La compatibilité repose sur (a) les rapports officiels du data generator
26.3, (b) des comparaisons octet pour octet avec des paquets et chunks capturés sur un serveur
vanilla 26.3 en marche, et (c) un client de test Python indépendant et un client de test Rust qui
parlent le format réseau 26.3. Merci de vérifier dans le vrai client et de signaler les différences.

Voir [IMPLEMENTATION_STATUS.md](IMPLEMENTATION_STATUS.md), [KNOWN_LIMITATIONS.md](KNOWN_LIMITATIONS.md)
et [ROADMAP.md](ROADMAP.md) pour les détails.

---

## Démarrage rapide

Prérequis : Rust stable (1.85 ou plus récent). **Java n'est pas requis** pour compiler ou lancer Aether Server.
Seul l'outil optionnel de recherche `tools/data-extractor` mentionne Java ; il ne fait pas partie du build
ni du runtime.

```sh
cargo build --release
cp aether.example.toml aether.toml   # à adapter au besoin
./target/release/aether-server --config aether.toml
```

Sur Windows le binaire est `target\release\aether-server.exe`. Si le fichier de configuration n'existe
pas, un `aether.toml` par défaut est créé à côté du chemin donné. Avec la configuration par défaut,
le serveur écoute sur `127.0.0.1:25565` en mode hors-ligne, utilise le générateur `default` et stocke
le monde dans `./world`. Les animaux passifs apparaissent près des joueurs par défaut ; mettez
`spawn_passive_mobs = false` dans `aether.toml` ou utilisez `/gamerule doMobSpawning false` pour les couper.

Les réglages par défaut sont sûrs pour des tests locaux : adresse loopback, mode hors-ligne, distance de vue 4.
Passez `online_mode = true` seulement quand vous pouvez joindre le serveur de session Mojang.

---

## Commandes

### Console

Le serveur lit l'entrée standard. Commandes console : `stop` (ou `end`), `save`, `list`, `metrics`,
`say <message>`. `Ctrl+C` déclenche aussi une sauvegarde et un arrêt propre.

### En jeu

`/help`, `/list`, `/say <message>`, `/seed`, `/time query|set|add <value>`,
`/tp <player> | <target> | <x> <y> <z> | <player> <x> <y> <z>`,
`/gamemode <mode> [player]`, `/give <item> [count] [player]`, `/difficulty <level>`, `/save`,
`/stop`, `/op <player>`, `/deop <player>`, `/ban <player> [reason]`, `/pardon <player>`,
`/banlist`, `/whitelist add|remove <player>|list|on|off`,
`/setblock <x> <y> <z> <block>`, `/fill <x1> <y1> <z1> <x2> <y2> <z2> <block>`,
`/summon <entity> [<x> <y> <z>]`,
`/gamerule [<rule> [true|false]]`,
`/kill [target]`, `/clear [target]`, `/msg|/tell|/w <player> <message>`,
`/weather clear|rain|thunder [seconds]`.

Les commandes d'administration exigent un nom d'opérateur depuis `ops` dans `aether.toml` (ou ajouté avec `/op`).
Les coordonnées acceptent les nombres absolus et les décalages relatifs `~`/`~N`. `/kill` et `/clear` acceptent
des noms de joueurs et les sélecteurs `@s`, `@p`, `@a` et `@r`. `/summon` supporte les créatures passives
`cow`, `pig`, `sheep`, `chicken` et `rabbit`. Règles de jeu : `doDaylightCycle`, `doMobSpawning`,
`doWeatherCycle`, `keepInventory`, `naturalRegeneration`, `pvp`.

---

## Stats du projet

<div align="center">

![Repo size](https://img.shields.io/github/repo-size/rasperrypy/freebuff-local-project?style=for-the-badge)
![Last commit](https://img.shields.io/github/last-commit/rasperrypy/freebuff-local-project?style=for-the-badge)
![Commit activity](https://img.shields.io/github/commit-activity/m/rasperrypy/freebuff-local-project?style=for-the-badge)
![Languages](https://img.shields.io/badge/languages-Rust%20%7C%20Markdown%20%7C%20TSV%20%7C%20JSON-0078d7?style=for-the-badge)

</div>

| Statistique | Valeur |
| --- | --- |
| Lignes de code Rust | **18 894** |
| Fichiers `.rs` | **38** |
| Crates dans `crates/` | **14** |
| Paquets du workspace | **19** |
| Outils dans `tools/` | **4** |
| Version Rust minimale | 1.85 (`edition = 2021`) |
| Licence | MIT |
| Protocole | 777 |
| Data version | 5023 |

---

## Structure du workspace

| Chemin | Contenu |
| --- | --- |
| `crates/util` | Helpers UUID, temps et hex (aucune dépendance) |
| `crates/nbt` | Modèle NBT, codec disque et réseau avec limites de profondeur/taille |
| `crates/compression` | Compression zlib et décompression bornée |
| `crates/crypto` | Échange de clé RSA-1024, chiffrement AES-128/CFB8, hash serveur SHA-1 Minecraft |
| `crates/protocol` | Types primitifs 26.3, ids de paquets générés (`ids.rs`), paquets typés |
| `crates/data` | Registres 26.3 embarqués, recettes, advancements, tags, tables de correspondance |
| `crates/auth` | UUID hors-ligne, construction de profil, vérification `hasJoined` (rustls) |
| `crates/config` | Parsing, validation et défauts de `aether.toml` |
| `crates/metrics` | Percentiles de temps de tick, estimation TPS et compteurs |
| `crates/tick` | Minuteur 20 TPS |
| `crates/network` | Encodage/décodage de trames, couche de compression, chiffrement, ping legacy |
| `crates/storage` | NBT gzip, lecteur/écrivain de régions Anvil, `level.dat`, chemins des données joueur |
| `crates/world` | Générateurs flat et multi-biomes (`worldgen.rs`), helpers de colonnes de biomes, encodeur réseau chunks/lumière, NBT de chunk |
| `crates/server` | Tâches de connexion, boucle centrale autoritaire, commandes, définitions des créatures passives, boucle d'événements, binaire |
| `tools/protocol-generator` | Régénère `crates/protocol/src/ids.rs` depuis `packets.json` |
| `tools/registry-generator` | Régénère les tables TSV depuis `registries.json` |
| `tools/data-extractor` | Aide de recherche qui relance le data generator vanilla 26.3 (nécessite un jar serveur fourni par l'utilisateur et Java) ; jamais utilisé par le build ou le serveur |
| `tools/benchmark` | Micro-benchmarks release pour l'encodage de chunks, les paquets et AES |
| `data/minecraft-26.3` | Rapports officiels, payloads de configuration, paquets de jeu de référence, TSV générés |
| `crates/server/tests/protocol_integration.rs` | Tests de protocole bout en bout qui lancent le vrai binaire du serveur |

---

## Tests et benchmarks

```sh
cargo test --workspace          # tests unitaires + 4 tests d'intégration bout en bout
cargo run --release -p aether-benchmark
```

Les tests d'intégration démarrent `aether-server` sur des ports loopback libres avec un monde
temporaire et le pilotent avec un client de test implémenté sur `aether-network` et `aether-protocol`.
Ils couvrent le ping moderne et legacy, le refus de mauvaise version de protocole, le login hors-ligne,
le rejeu de configuration comparé octet pour octet aux payloads officiels embarqués, le décodage de
chunks (dont les compteurs de fluides), le chat, les commandes, les permissions, la complétion tabulaire,
la pose/casse de blocs, `/stop`, la persistance des blocs et de l'inventaire après un redémarrage,
les chunks de terrain avec graine, `/setblock`, `/fill`, `/kill`, `/msg`, le ramassage d'objets au sol,
la réapparition, le déchargement de chunks (`ForgetLevelChunk`), les chunks multi-biomes (ids de biomes
et compteurs de fluides valides), l'apparition naturelle de créatures passives, `/summon`, le combat et
le butin des créatures, la diffusion et la synchronisation de la météo à la connexion, l'arrêt temporisé
de la météo, les règles de jeu, `keepInventory`, les sélecteurs, `/tp` avec coordonnées relatives, le
contenu du fichier access-list, les règles et la météo restaurées après redémarrage, la gravité du sable
(y compris en descendant dans l'eau) et la propagation de l'eau.

---

## Documentation

| Document | Sujet |
| --- | --- |
| [ARCHITECTURE.md](ARCHITECTURE.md) | Notes de conception |
| [IMPLEMENTATION_STATUS.md](IMPLEMENTATION_STATUS.md) | État détaillé des fonctionnalités |
| [KNOWN_LIMITATIONS.md](KNOWN_LIMITATIONS.md) | Limites connues |
| [ROADMAP.md](ROADMAP.md) | Feuille de route |
| [BENCHMARKS.md](BENCHMARKS.md) | Résultats et méthodologie des benchmarks |
| [SOURCES.md](SOURCES.md) | Sources de données et méthodologie de vérification |
| [docs/fr/GUIDE_FR.md](docs/fr/GUIDE_FR.md) | Guide de démarrage rapide en français |

---

## Licence

MIT, comme déclaré dans `Cargo.toml` ; voir [LICENSE](LICENSE).

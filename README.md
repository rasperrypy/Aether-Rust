<div align="center">

# Aether Server

**Un serveur natif en Rust pour Minecraft: Java Edition 26.3**  
Protocole **777** · Data version **5023** · Sans Java à l'exécution

<br>

[![License](https://img.shields.io/badge/license-MIT-blue?style=for-the-badge)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-1.85%2B-orange?style=for-the-badge&logo=rust&logoColor=white)](rust-toolchain.toml)
[![Minecraft](https://img.shields.io/badge/Minecraft-Java%2026.3-3c8527?style=for-the-badge&logo=minecraft&logoColor=white)](https://www.minecraft.net)
[![Protocol](https://img.shields.io/badge/protocol-777-6c5ce7?style=for-the-badge)](https://wiki.vg/Protocol)
[![Data version](https://img.shields.io/badge/data%20version-5023-6c5ce7?style=for-the-badge)](#)
[![Lines](https://img.shields.io/badge/lines-18%20894-0984e3?style=for-the-badge)]()

[![Repo size](https://img.shields.io/github/repo-size/rasperrypy/freebuff-local-project?style=for-the-badge&color=636e72)](.)
[![Last commit](https://img.shields.io/github/last-commit/rasperrypy/freebuff-local-project?style=for-the-badge&color=00b894)](.)
[![Commit activity](https://img.shields.io/github/commit-activity/m/rasperrypy/freebuff-local-project?style=for-the-badge&color=00b894)](.)
[![Stars](https://img.shields.io/github/stars/rasperrypy/freebuff-local-project?style=for-the-badge&color=fdcb6e)](.)
[![Forks](https://img.shields.io/github/forks/rasperrypy/freebuff-local-project?style=for-the-badge&color=fdcb6e)](.)
[![Issues](https://img.shields.io/github/issues/rasperrypy/freebuff-local-project?style=for-the-badge&color=e17055)](.)
[![Contributors](https://img.shields.io/github/contributors/rasperrypy/freebuff-local-project?style=for-the-badge&color=a29bfe)](.)
[![Watchers](https://img.shields.io/github/watchers/rasperrypy/freebuff-local-project?style=for-the-badge&color=a29bfe)](.)

</div>

<br>

> Aether Server est un projet indépendant. Il n'est ni affilié, ni approuvé, ni associé à Mojang Studios ou Microsoft.

Aether Server parle le protocole vanilla directement : aucun Java à l'exécution, et aucun serveur
Paper, Spigot, Fabric ou vanilla derrière lui.

---

## Sommaire

- [Stats](#stats)
- [État actuel](#état-actuel)
- [Démarrage rapide](#démarrage-rapide)
- [Commandes](#commandes)
- [Structure du workspace](#structure-du-workspace)
- [Tests et benchmarks](#tests-et-benchmarks)
- [Documentation](#documentation)
- [Licence](#licence)

---

## Stats

<div align="center">

[![GitHub stats](https://github-readme-stats.vercel.app/api?username=rasperrypy&repo=freebuff-local-project&show_icons=true&hide_title=true&hide=issues&theme=tokyonight)](.) [![Top langages](https://github-readme-stats.vercel.app/api/top-langs/?username=rasperrypy&repo=freebuff-local-project&layout=compact&hide_title=true&theme=tokyonight)](.)

[![Streak](https://streak-stats.demolab.com?user=rasperrypy&theme=tokyonight&hide_border=true)](.) [![Activity](https://github-profile-summary-cards.vercel.app/api/cards/profile-details?username=rasperrypy&theme=tokyonight)](.)

</div>

<div align="center">

![Workspace crates](https://img.shields.io/badge/workspace%20crates-14-00b894?style=flat-square)
![Packages](https://img.shields.io/badge/workspace%20packages-19-00b894?style=flat-square)
![Rust files](https://img.shields.io/badge/Rust%20files-38-00b894?style=flat-square)
![Tools](https://img.shields.io/badge/tools-4-00b894?style=flat-square)
![Rust edition](https://img.shields.io/badge/edition-2021-0984e3?style=flat-square)
![MSRV](https://img.shields.io/badge/MSRV-1.85-0984e3?style=flat-square)
![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-0984e3?style=flat-square)
![Status](https://img.shields.io/badge/status-en%20d%C3%A9veloppement-fdcb6e?style=flat-square)
![Java](https://img.shields.io/badge/Java-not%20required-e17055?style=flat-square)
![PRs](https://img.shields.io/github/issues-pr/rasperrypy/freebuff-local-project?style=flat-square)

</div>

---

## État actuel

Résumé honnête : ce qui fonctionne, ce qui est partiel, ce qui manque.

### ✅ Fonctionne

![Ping](https://img.shields.io/badge/%E2%9C%85%20ping%20moderne%20%2B%20legacy%200xFE-tested-00b894?style=flat-square)
![Version](https://img.shields.io/badge/%E2%9C%85%20v%C3%A9rification%20de%20version-tested-00b894?style=flat-square)
![Offline](https://img.shields.io/badge/%E2%9C%85%20login%20hors--ligne-tested-00b894?style=flat-square)
![Compression](https://img.shields.io/badge/%E2%9C%85%20compression%20zlib-working-00b894?style=flat-square)
![Config](https://img.shields.io/badge/%E2%9C%85%2032%20registres%20identiques%20%C3%A0%20vanilla-byte--identical-00b894?style=flat-square)
![Play](https://img.shields.io/badge/%E2%9C%85%20entr%C3%A9e%20en%20jeu-byte--identical-00b894?style=flat-square)
![Terrain](https://img.shields.io/badge/%E2%9C%85%2044%20biomes%20%2B%20superflat-working-00b894?style=flat-square)
![Blocs](https://img.shields.io/badge/%E2%9C%85%20pose%20%2F%20casse%20de%20blocs-working-00b894?style=flat-square)
![Mobs](https://img.shields.io/badge/%E2%9C%85%20cr%C3%A9atures%20passives-working-00b894?style=flat-square)
![Survie](https://img.shields.io/badge/%E2%9C%85%20survie%20%2B%20PvP-working-00b894?style=flat-square)
![Persistance](https://img.shields.io/badge/%E2%9C%85%20persistance%20Anvil%20%2B%20level.dat-working-00b894?style=flat-square)
![Commandes](https://img.shields.io/badge/%E2%9C%85%2027%20commandes%20%2B%20console-working-00b894?style=flat-square)
![Multi](https://img.shields.io/badge/%E2%9C%85%20plusieurs%20joueurs-working-00b894?style=flat-square)

### ⚠️ Implémenté mais non vérifié de bout en bout

![Online](https://img.shields.io/badge/%E2%9A%A0%EF%B8%8F%20mode%20en%20ligne%20RSA%20%2B%20AES%20%2B%20hasJoined-unit--tested%20only-fdcb6e?style=flat-square)

### ❌ Non implémenté

![Hostiles](https://img.shields.io/badge/%E2%9C%97%20cr%C3%A9atures%20hostiles-not%20implemented-e17055?style=flat-square)
![Reproduction](https://img.shields.io/badge/%E2%9C%97%20reproduction-not%20implemented-e17055?style=flat-square)
![Nether](https://img.shields.io/badge/%E2%9C%97%20nether%20%2F%20end-not%20implemented-e17055?style=flat-square)
![Structures](https://img.shields.io/badge/%E2%9C%97%20structures%20%2F%20ravines-not%20implemented-e17055?style=flat-square)
![Aquifers](https://img.shields.io/badge/%E2%9C%97%20aquif%C3%A8res%20complets-not%20implemented-e17055?style=flat-square)
![Seeds](https://img.shields.io/badge/%E2%9C%97%20graines%20identiques%20%C3%A0%20vanilla-not%20implemented-e17055?style=flat-square)
![Redstone](https://img.shields.io/badge/%E2%9C%97%20redstone-not%20implemented-e17055?style=flat-square)
![Lava](https://img.shields.io/badge/%E2%9C%97%20%C3%A9coulement%20de%20lave-not%20implemented-e17055?style=flat-square)
![Block entities](https://img.shields.io/badge/%E2%9C%97%20block%20entities-not%20implemented-e17055?style=flat-square)
![Inventaire](https://img.shields.io/badge/%E2%9C%97%20fen%C3%AAtres%20d%27inventaire-not%20implemented-e17055?style=flat-square)
![Crafting](https://img.shields.io/badge/%E2%9C%97%20crafting-not%20implemented-e17055?style=flat-square)
![Lumière](https://img.shields.io/badge/%E2%9C%97%20mises%20%C3%A0%20jour%20de%20lumi%C3%A8re-not%20implemented-e17055?style=flat-square)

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

## Structure du workspace

<div align="center">

![util](https://img.shields.io/badge/util-UUID%20%C2%B7%20temps%20%C2%B7%20hex-636e72?style=flat-square)
![nbt](https://img.shields.io/badge/nbt-codec%20disque%20%2B%20r%C3%A9seau-636e72?style=flat-square)
![compression](https://img.shields.io/badge/compression-zlib%20born%C3%A9-636e72?style=flat-square)
![crypto](https://img.shields.io/badge/crypto-RSA--1024%20%2B%20AES--128%2FCFB8-636e72?style=flat-square)
![protocol](https://img.shields.io/badge/protocol-26.3%20%2B%20ids%20g%C3%A9n%C3%A9r%C3%A9s-636e72?style=flat-square)
![data](https://img.shields.io/badge/data-registres%20%26%20tags%20embarqu%C3%A9s-636e72?style=flat-square)
![auth](https://img.shields.io/badge/auth-UUID%20hors--ligne%20%2B%20hasJoined-636e72?style=flat-square)
![config](https://img.shields.io/badge/config-aether.toml-636e72?style=flat-square)
![metrics](https://img.shields.io/badge/metrics-percentiles%20%2B%20TPS-636e72?style=flat-square)
![tick](https://img.shields.io/badge/tick-minuteur%2020%20TPS-636e72?style=flat-square)
![network](https://img.shields.io/badge/network-trames%20%2B%20chiffrement-636e72?style=flat-square)
![storage](https://img.shields.io/badge/storage-Anvil%20%2B%20level.dat-636e72?style=flat-square)
![world](https://img.shields.io/badge/world-g%C3%A9n%C3%A9rateurs%20%2B%20chunks-636e72?style=flat-square)
![server](https://img.shields.io/badge/server-boucle%20centrale%20%2B%20binaire-636e72?style=flat-square)

</div>

<div align="center">

![protocol-gen](https://img.shields.io/badge/tools%2Fprotocol--generator-ids.rs%20depuis%20packets.json-6c5ce7?style=flat-square)
![registry-gen](https://img.shields.io/badge/tools%2Fregistry--generator-TSV%20depuis%20registries.json-6c5ce7?style=flat-square)
![data-extractor](https://img.shields.io/badge/tools%2Fdata--extractor-recherche%20%2C%20Java%20requis-e17055?style=flat-square)
![benchmark](https://img.shields.io/badge/tools%2Fbenchmark-micro--benchmarks%20release-6c5ce7?style=flat-square)
![data-26.3](https://img.shields.io/badge/data%2Fminecraft--26.3-rapports%20%2B%20payloads%20officiels-6c5ce7?style=flat-square)
![integration](https://img.shields.io/badge/server%2Ftests%2Fprotocol__integration.rs-4%20tests%20bout%20en%20bout-00b894?style=flat-square)

</div>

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

<div align="center">

[![ARCHITECTURE](https://img.shields.io/badge/ARCHITECTURE-design-6c5ce7?style=for-the-badge)](ARCHITECTURE.md)
[![STATUS](https://img.shields.io/badge/IMPLEMENTATION_STATUS-%C3%A9tat-00b894?style=for-the-badge)](IMPLEMENTATION_STATUS.md)
[![LIMITS](https://img.shields.io/badge/KNOWN_LIMITATIONS-limites-e17055?style=for-the-badge)](KNOWN_LIMITATIONS.md)
[![ROADMAP](https://img.shields.io/badge/ROADMAP-feuille%20de%20route-fdcb6e?style=for-the-badge)](ROADMAP.md)
[![BENCHMARKS](https://img.shields.io/badge/BENCHMARKS-mesures-0984e3?style=for-the-badge)](BENCHMARKS.md)
[![SOURCES](https://img.shields.io/badge/SOURCES-sources%20%26%20m%C3%A9thode-636e72?style=for-the-badge)](SOURCES.md)
[![GUIDE FR](https://img.shields.io/badge/GUIDE_FR-d%C3%A9marrage%20rapide-0984e3?style=for-the-badge)](docs/fr/GUIDE_FR.md)

</div>

---

## Licence

MIT, comme déclaré dans `Cargo.toml` ; voir [LICENSE](LICENSE).

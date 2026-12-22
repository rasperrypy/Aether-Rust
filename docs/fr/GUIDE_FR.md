# Aether Server — guide rapide (français)

Aether Server est un serveur **Minecraft: Java Edition 26.3** (protocole **777**, data version
**5023**) écrit entièrement en **Rust**. Il n'utilise ni Java à l'exécution, ni serveur vanilla,
Paper, Spigot ou Fabric.

> Projet indépendant, non affilié à Mojang Studios ni à Microsoft.

## État actuel (résumé honnête)

- **Fonctionne et est testé** : ping de liste des serveurs (moderne et legacy 0xFE), refus des
  mauvaises versions de protocole, connexion hors-ligne (`OfflinePlayer:<pseudo>`), compression
  zlib, rejeu complet de la configuration 26.3 (32 registres officiels, tags, recettes,
  advancements, arbre de commandes), entrée en jeu, monde superflat ou monde multi-biomes
  (`level_type = "default"` : 44 biomes selon des champs climatiques, océans, plages, rivières,
  montagnes, surfaces par biome, deepslate sous y = 0, grottes et lave, minerais par bandes,
  arbres et plantes par biome, glace), placement et casse de blocs, chute des blocs de gravité (sable, gravier,
  béton en poudre), écoulement d'eau simplifié, 27 commandes, plusieurs joueurs, créatures
  passives (vache, cochon, mouton, poule, lapin : apparition naturelle, errance, combat au corps
  à corps, butin), météo (pluie/orage temporisés), règles de jeu (`doDaylightCycle`,
  `doMobSpawning`, `doWeatherCycle`, `keepInventory`, `naturalRegeneration`, `pvp`), sauvegarde
  Anvil, `level.dat` (règles et météo incluses), données joueur `.dat`, `access.json` (ops,
  whitelist, bannissements persistants), sauvegarde automatique, arrêt propre (`/stop`, console,
  Ctrl+C), persistance après redémarrage et déchargement des chunks. Mécaniques de survie
  simplifiées : chute, vide, faim, régénération, mort, réapparition, objets au sol ramassables,
  attaque au corps à corps.
- **Implémenté mais non vérifié de bout en bout** : le mode en ligne (RSA-1024, AES-128/CFB8,
  vérification `hasJoined` via HTTPS). Testé uniquement par tests unitaires.
- **Non implémenté** : créatures hostiles, reproduction/apprivoisement, nether/end, structures,
  ravines, aquifères complets, génération identique à la vanilla pour une même graine, lumière
  dynamique, blocs fonctionnels et entités de bloc (coffres, fourneaux,
  panneaux…), physique et collisions complètes des joueurs, armure/effets/knockback, fenêtres
  d'inventaire et artisanat, redstone, écoulement de la lave, mise à jour de lumière, ticks de
  blocs autres que gravité/eau/plantes, sauvegarde des créatures et objets au sol, chat signé,
  RCON, permissions avancées.
- **Important** : le client officiel vanilla 26.3 n'a **pas** été lancé contre ce serveur dans
  l'environnement de développement. La compatibilité repose sur les rapports officiels du
  générateur de données 26.3, sur des captures de paquets d'un serveur vanilla 26.3 (les paquets de
  chunk superflat sont identiques octet pour octet) et sur deux clients de test (Rust et Python).

Voir `IMPLEMENTATION_STATUS.md`, `KNOWN_LIMITATIONS.md` et `ROADMAP.md` pour le détail.

## Démarrage rapide

Prérequis : Rust stable (1.85 ou plus). Java n'est pas nécessaire.

```sh
cargo build --release
cp aether.example.toml aether.toml
./target/release/aether-server --config aether.toml
```

Sous Windows, le binaire est `target\release\aether-server.exe`. Si le fichier de configuration
n'existe pas, un `aether.toml` par défaut est créé. Par défaut le serveur écoute sur
`127.0.0.1:25565` en mode hors-ligne et écrit le monde dans `./world`. Pour un test local, gardez
`bind = "127.0.0.1:25565"` et `online_mode = false`. Les créatures passives apparaissent près
des joueurs par défaut ; mettez `spawn_passive_mobs = false` dans `aether.toml` ou utilisez
`/gamerule doMobSpawning false` pour désactiver ces apparitions.

Connectez ensuite un client 26.3 sur `127.0.0.1:25565`.

## Commandes

Console (entrée standard) : `stop`, `save`, `list`, `metrics`, `say <message>`.

En jeu (27) : `/help`, `/list`, `/say <message>`, `/seed`, `/time query|set|add <valeur>`,
`/tp <joueur> | <cible> | <x> <y> <z> | <joueur> <x> <y> <z>`, `/gamemode <mode> [joueur]`,
`/give <objet> [nombre] [joueur]`, `/difficulty <niveau>`, `/save`, `/stop`, `/op <joueur>`,
`/deop <joueur>`, `/ban <joueur> [raison]`, `/pardon <joueur>`, `/banlist`,
`/whitelist add|remove <joueur>|list|on|off`, `/setblock <x> <y> <z> <bloc>`,
`/fill <x1> <y1> <z1> <x2> <y2> <z2> <bloc>`, `/summon <entité> [<x> <y> <z>]`,
`/gamerule [<règle> [true|false]]`, `/kill [cible]`, `/clear [cible]`,
`/msg|/tell|/w <joueur> <message>`, `/weather clear|rain|thunder [secondes]`.

Les commandes d'administration exigent un nom présent dans `ops` (ou ajouté avec `/op`). Les
coordonnées acceptent les nombres absolus et les préfixes relatifs `~`/`~N`. `/kill` et `/clear`
acceptent les pseudos et les sélecteurs `@s`, `@p`, `@a`, `@r`. `/summon` ne crée que les cinq
créatures passives (`cow`, `pig`, `sheep`, `chicken`, `rabbit`). Règles de jeu disponibles :
`doDaylightCycle`, `doMobSpawning`, `doWeatherCycle`, `keepInventory`, `naturalRegeneration`,
`pvp`.

Les listes d'ops, de whitelist et de bannissements sont sauvegardées dans `world/access.json` à
chaque modification et à la sauvegarde. Si ce fichier existe, il remplace `ops`, `whitelist` et
`whitelist_enabled` de `aether.toml` au démarrage ; le fichier de configuration ne sert qu'à
initialiser un nouveau monde.

## Tests et benchmarks

```sh
cargo test --workspace
cargo run --release -p aether-benchmark
```

Les tests d'intégration (`crates/server/tests/protocol_integration.rs`) lancent le vrai binaire
serveur sur un port local libre et vérifient tout le parcours : statut, legacy ping, mauvaise
version, connexion, configuration identique aux données officielles, décodage des chunks, chat,
commandes, permissions, complétion, placement/casse de blocs, `/stop` puis redémarrage avec
vérification de la persistance du bloc et de l'inventaire, terrain multi-biomes, `/setblock`,
`/fill`, `/kill`, `/msg`, ramassage d'objets, réapparition, déchargement des chunks, apparition
naturelle de créatures passives, `/summon`, combat et butin, météo et synchronisation à la
connexion, règles de jeu, `keepInventory`, sélecteurs, `/tp` avec coordonnées relatives,
écriture d'`access.json`, rechargement des règles et de la météo (avec sa minuterie) après
redémarrage, gravité du sable (y compris à travers l'eau) et écoulement de l'eau.

## Limites principales

- Deux générateurs (`flat` ou `default`). `default` est un Overworld à 44 biomes inspiré de la
  vanilla 26.3 (climats, océans, plages, rivières, montagnes, surfaces par biome, deepslate sous
  y = 0, grottes avec lave, minerais par bandes, arbres et plantes par biome). Ce n'est pas le
  noise router de Mojang : une même graine ne donne pas le même monde que la vanilla. Pas de
  structures, de ravines, d'aquifères complets ni de nether/end ; arbres et plantes sont limités
  à leur chunk.
- Lumière statique calculée à l'envoi du chunk ; pas de lumière de bloc, pas de mise à jour lors
  du placement/casse, pas de blocs fonctionnels.
- Casse de bloc instantanée ; en survie le bloc lâche un objet ramassable selon une table de
  butin simplifiée (pas d'outils, de fortune ni de soie). Les modes aventure et spectateur ne
  peuvent ni casser ni poser de blocs.
- Écoulement d'eau simplifié : une source s'étend jusqu'à 7 blocs et l'eau tombante descend à
  l'infini ; l'eau ne s'assèche pas, les niveaux ne sont pas recalculés et la lave ne coule pas.
  Les blocs de gravité tombent d'un bloc toutes les deux ticks, sans entité.
- Créatures passives uniquement (vache, cochon, mouton, poule, lapin), IA d'errance simple, pas
  de variantes, de reproduction ni de sauvegarde sur disque ; les créatures hostiles, projectiles
  et orbes d'expérience n'existent pas.
- Inventaire simplifié (identifiant + quantité, 46 cases), pas de recettes, de fenêtres de
  conteneur ni de composants d'objet. Pas d'armure, d'effets, de nourriture consommable ni
  d'outils.
- Les joueurs ne subissent aucune collision ; les déplacements des autres joueurs et des
  créatures sont transmis sous forme d'instantanés (`TeleportEntity`) aux joueurs proches, sans
  interpolation.
- Seuls les chunks modifiés sont sauvegardés ; les chunks non modifiés sont régénérés. Les
  créatures et objets au sol ne sont pas sauvegardés. Les chunks hors de la vue des joueurs sont
  déchargés de la mémoire après sauvegarde.
- Météo : état et minuterie (sauvegardés dans `level.dat`) seulement, sans particules, sons,
  éclairs ni cycle naturel.
- Listes d'accès persistantes dans `world/access.json` (prioritaires sur `aether.toml`) ; le
  reste de la configuration n'est pas rechargeable à chaud.
- `/tp` accepte un joueur, deux joueurs ou des coordonnées (absolues ou relatives `~`), sans
  angle de rotation ; les sélecteurs ne sont gérés que par `/kill` et `/clear`. Pas de
  `/execute`.
- Pas de RCON, pas d'API HTTP, pas de tests de charge.
- Mode en ligne non testé contre les serveurs de session Mojang.
- Le client vanilla 26.3 officiel reste à valider ; testé sur Windows x64 uniquement.

## Licence

MIT (voir `LICENSE`).

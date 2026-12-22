//! Command tree (the `commands` packet) and command/player-name suggestions.
//!
//! Aether sends a Brigadier tree describing the commands it implements,
//! following the 26.3 wire format: each node has a flags byte (bits 0-1:
//! 0=root, 1=literal, 2=argument; bit 2 = executable), a list of child node
//! indices, an optional redirect, the literal name or argument name, parser id
//! and parser properties, and an optional suggestions identifier. The last
//! value of the packet is the root node index.

use aether_data as data;
use aether_protocol::Writer;

/// Names of the commands implemented by Aether, sorted alphabetically.
pub const COMMAND_NAMES: &[&str] = &[
    "ban",
    "banlist",
    "clear",
    "deop",
    "difficulty",
    "fill",
    "gamerule",
    "gamemode",
    "give",
    "help",
    "kill",
    "list",
    "msg",
    "op",
    "pardon",
    "save",
    "say",
    "seed",
    "setblock",
    "stop",
    "summon",
    "tell",
    "time",
    "tp",
    "w",
    "weather",
    "whitelist",
];

/// Game rules Aether understands (all boolean).
pub const GAME_RULES: &[&str] = &[
    "doDaylightCycle",
    "doMobSpawning",
    "doWeatherCycle",
    "keepInventory",
    "naturalRegeneration",
    "pvp",
];

const FLAG_LITERAL: u8 = 0x01;
const FLAG_ARGUMENT: u8 = 0x02;
const FLAG_EXECUTABLE: u8 = 0x04;

struct Node {
    flags: u8,
    children: Vec<usize>,
    name: String,
    parser: Option<i32>,
    props: Vec<u8>,
}

struct Tree {
    nodes: Vec<Node>,
}

impl Tree {
    fn new() -> Self {
        Tree {
            nodes: vec![Node { flags: 0, children: Vec::new(), name: String::new(), parser: None, props: Vec::new() }],
        }
    }

    fn literal(&mut self, parent: usize, name: &str) -> usize {
        let idx = self.nodes.len();
        self.nodes.push(Node {
            flags: FLAG_LITERAL,
            children: Vec::new(),
            name: name.to_string(),
            parser: None,
            props: Vec::new(),
        });
        self.nodes[parent].children.push(idx);
        idx
    }

    fn argument(&mut self, parent: usize, name: &str, parser: &str, props: Vec<u8>) -> usize {
        let parser_id = data::command_argument_id(parser)
            .unwrap_or_else(|| panic!("missing command argument type {}", parser));
        let idx = self.nodes.len();
        self.nodes.push(Node {
            flags: FLAG_ARGUMENT,
            children: Vec::new(),
            name: name.to_string(),
            parser: Some(parser_id),
            props,
        });
        self.nodes[parent].children.push(idx);
        idx
    }

    fn executable(&mut self, node: usize) -> usize {
        self.nodes[node].flags |= FLAG_EXECUTABLE;
        node
    }

    fn build(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.write_varint(self.nodes.len() as i32);
        for node in &self.nodes {
            w.write_u8(node.flags);
            w.write_varint(node.children.len() as i32);
            for &child in &node.children {
                w.write_varint(child as i32);
            }
            if node.flags & 0x03 != 0 {
                w.write_string(&node.name);
            }
            if let Some(parser) = node.parser {
                w.write_varint(parser);
                w.write_raw(&node.props);
            }
        }
        w.write_varint(0); // root node index
        w.into_inner().to_vec()
    }
}

/// Brigadier string parser properties: 0 = single word, 1 = quotable, 2 = greedy.
pub fn string_props(flags: u8) -> Vec<u8> {
    vec![flags]
}

/// Brigadier integer parser properties: optional minimum and maximum.
pub fn integer_props(min: Option<i32>, max: Option<i32>) -> Vec<u8> {
    let mut flags = 0u8;
    let mut out = Vec::new();
    if min.is_some() {
        flags |= 0x01;
    }
    if max.is_some() {
        flags |= 0x02;
    }
    out.push(flags);
    if let Some(min) = min {
        out.extend_from_slice(&min.to_be_bytes());
    }
    if let Some(max) = max {
        out.extend_from_slice(&max.to_be_bytes());
    }
    out
}

/// Builds the `commands` packet payload (without packet id).
pub fn commands_payload() -> Vec<u8> {
    let mut t = Tree::new();
    let root = 0;

    // General commands (everyone).
    let help = t.literal(root, "help");
    t.executable(help);
    let list = t.literal(root, "list");
    t.executable(list);
    let seed = t.literal(root, "seed");
    t.executable(seed);
    let say = t.literal(root, "say");
    let say_msg = t.argument(say, "message", "brigadier:string", string_props(2));
    t.executable(say_msg);

    // /setblock <x> <y> <z> <block>
    let setblock = t.literal(root, "setblock");
    let sb_x = t.argument(setblock, "x", "brigadier:string", string_props(0));
    let sb_y = t.argument(sb_x, "y", "brigadier:string", string_props(0));
    let sb_z = t.argument(sb_y, "z", "brigadier:string", string_props(0));
    let sb_block = t.argument(sb_z, "block", "minecraft:block_state", Vec::new());
    t.executable(sb_block);

    // /fill <x1> <y1> <z1> <x2> <y2> <z2> <block>
    let fill = t.literal(root, "fill");
    let mut fill_parent = fill;
    for name in ["x1", "y1", "z1", "x2", "y2", "z2"] {
        fill_parent = t.argument(fill_parent, name, "brigadier:string", string_props(0));
    }
    let fill_block = t.argument(fill_parent, "block", "minecraft:block_state", Vec::new());
    t.executable(fill_block);

    // /summon <entity> [<x> <y> <z>]
    let summon = t.literal(root, "summon");
    let summon_entity = t.argument(summon, "entity", "brigadier:string", string_props(0));
    t.executable(summon_entity);
    let summon_x = t.argument(summon_entity, "x", "brigadier:string", string_props(0));
    let summon_y = t.argument(summon_x, "y", "brigadier:string", string_props(0));
    let summon_z = t.argument(summon_y, "z", "brigadier:string", string_props(0));
    t.executable(summon_z);

    // /gamerule [<rule> [<value>]]
    let gamerule = t.literal(root, "gamerule");
    t.executable(gamerule);
    let gr_rule = t.argument(gamerule, "rule", "brigadier:string", string_props(0));
    t.executable(gr_rule);
    let gr_value = t.argument(gr_rule, "value", "brigadier:bool", Vec::new());
    t.executable(gr_value);

    // /kill [target] and /clear [target]
    for name in ["kill", "clear"] {
        let cmd = t.literal(root, name);
        t.executable(cmd);
        let target = t.argument(cmd, "target", "minecraft:game_profile", Vec::new());
        t.executable(target);
    }

    // /msg|/tell|/w <target> <message>
    for name in ["msg", "tell", "w"] {
        let cmd = t.literal(root, name);
        let target = t.argument(cmd, "target", "minecraft:game_profile", Vec::new());
        let msg = t.argument(target, "message", "brigadier:string", string_props(2));
        t.executable(msg);
    }

    // /weather <clear|rain|thunder> [duration]
    let weather = t.literal(root, "weather");
    for kind in ["clear", "rain", "thunder"] {
        let lit = t.literal(weather, kind);
        t.executable(lit);
        let duration = t.argument(lit, "duration", "brigadier:integer", integer_props(Some(1), Some(1_000_000)));
        t.executable(duration);
    }

    // /time set|add|query <value>
    let time = t.literal(root, "time");
    let time_set = t.literal(time, "set");
    let time_set_value = t.argument(time_set, "value", "brigadier:string", string_props(0));
    t.executable(time_set_value);
    let time_add = t.literal(time, "add");
    let time_add_value = t.argument(time_add, "value", "brigadier:integer", integer_props(None, None));
    t.executable(time_add_value);
    let time_query = t.literal(time, "query");
    t.executable(time_query);

    // /tp <target> | /tp <target> <destination> | /tp <target> <x> <y> <z>
    let tp = t.literal(root, "tp");
    let tp_target = t.argument(tp, "target", "minecraft:game_profile", Vec::new());
    t.executable(tp_target);
    let tp_destination = t.argument(tp_target, "destination", "minecraft:game_profile", Vec::new());
    t.executable(tp_destination);
    let tp_x = t.argument(tp_target, "x", "brigadier:string", string_props(0));
    let tp_y = t.argument(tp_x, "y", "brigadier:string", string_props(0));
    let tp_z = t.argument(tp_y, "z", "brigadier:string", string_props(0));
    t.executable(tp_z);

    // /gamemode <mode> [player]
    let gamemode = t.literal(root, "gamemode");
    let mode = t.argument(gamemode, "mode", "minecraft:gamemode", Vec::new());
    t.executable(mode);
    let mode_player = t.argument(mode, "player", "minecraft:game_profile", Vec::new());
    t.executable(mode_player);

    // /give <item> [count] [player]
    let give = t.literal(root, "give");
    let give_item = t.argument(give, "item", "brigadier:string", string_props(0));
    t.executable(give_item);
    let give_count = t.argument(give_item, "count", "brigadier:integer", integer_props(Some(1), Some(64)));
    t.executable(give_count);
    let give_player = t.argument(give_count, "player", "minecraft:game_profile", Vec::new());
    t.executable(give_player);

    // /difficulty <peaceful|easy|normal|hard>
    let difficulty = t.literal(root, "difficulty");
    for level in ["peaceful", "easy", "normal", "hard"] {
        let lit = t.literal(difficulty, level);
        t.executable(lit);
    }

    // /save
    let save = t.literal(root, "save");
    t.executable(save);
    // /stop
    let stop = t.literal(root, "stop");
    t.executable(stop);

    // /op <target> and /deop <target>
    for name in ["op", "deop"] {
        let cmd = t.literal(root, name);
        let target = t.argument(cmd, "target", "minecraft:game_profile", Vec::new());
        t.executable(target);
    }

    // /ban <target> [reason], /pardon <target>, /banlist
    let ban = t.literal(root, "ban");
    let ban_target = t.argument(ban, "target", "minecraft:game_profile", Vec::new());
    t.executable(ban_target);
    let ban_reason = t.argument(ban_target, "reason", "brigadier:string", string_props(2));
    t.executable(ban_reason);
    let pardon = t.literal(root, "pardon");
    let pardon_target = t.argument(pardon, "target", "minecraft:game_profile", Vec::new());
    t.executable(pardon_target);
    let banlist = t.literal(root, "banlist");
    t.executable(banlist);

    // /whitelist add|remove <target> | list | on | off
    let whitelist = t.literal(root, "whitelist");
    for sub in ["add", "remove"] {
        let lit = t.literal(whitelist, sub);
        let target = t.argument(lit, "target", "minecraft:game_profile", Vec::new());
        t.executable(target);
    }
    for sub in ["list", "on", "off"] {
        let lit = t.literal(whitelist, sub);
        t.executable(lit);
    }

    t.build()
}

/// Computes tab-completion suggestions for the text typed in chat.
///
/// Returns `(start, length, matches)` where `start` and `length` are character
/// offsets into `text` of the word being completed.
pub fn suggestions(text: &str, player_names: &[String]) -> (i32, i32, Vec<String>) {
    let is_command = text.starts_with('/');
    let body = text.strip_prefix('/').unwrap_or(text);

    // Split `body` into words, remembering the character offset of each word.
    let mut words: Vec<(usize, String)> = Vec::new();
    let mut current = String::new();
    let mut word_start = 0usize;
    let mut char_index = 0usize;
    for ch in body.chars() {
        if ch.is_whitespace() {
            if !current.is_empty() {
                words.push((word_start, std::mem::take(&mut current)));
            }
        } else {
            if current.is_empty() {
                word_start = char_index;
            }
            current.push(ch);
        }
        char_index += 1;
    }
    let trailing_space = body.chars().last().map(|c| c.is_whitespace()).unwrap_or(false);
    if !current.is_empty() {
        words.push((word_start, current));
    }
    let total_chars = char_index;

    if !is_command {
        // Plain chat: complete the last word against online player names.
        if words.is_empty() || trailing_space {
            return (total_chars as i32, 0, Vec::new());
        }
        let (start, word) = words.last().expect("non-empty");
        let prefix = word.to_ascii_lowercase();
        let mut matches: Vec<String> = player_names
            .iter()
            .filter(|name| name.to_ascii_lowercase().starts_with(&prefix))
            .cloned()
            .collect();
        matches.sort();
        matches.dedup();
        return (*start as i32, word.chars().count() as i32, matches);
    }

    // Slash command: complete either the last word or, after a trailing space,
    // a new empty word at the end of the input.
    let (current_start, current_word) = if trailing_space || words.is_empty() {
        (total_chars, "")
    } else {
        let (start, word) = words.last().expect("words exist");
        (*start, word.as_str())
    };
    let word_index = if trailing_space { words.len() } else { words.len().saturating_sub(1) };
    let prefix = current_word.to_ascii_lowercase();
    let mut candidates: Vec<String> = Vec::new();

    if word_index == 0 {
        candidates.extend(COMMAND_NAMES.iter().map(|name| name.to_string()));
    } else if let Some((_, command)) = words.first() {
        let command = command.to_ascii_lowercase();
        let arg = word_index - 1;
        let previous = if word_index >= 2 {
            words.get(word_index - 1).map(|(_, w)| w.to_ascii_lowercase())
        } else {
            None
        };
        match command.as_str() {
            "kill" | "clear" if arg == 0 => {
                candidates.extend(player_names.iter().cloned());
                candidates.extend(["@a", "@p", "@r", "@s"].map(String::from));
            }
            "tp" | "teleport" if arg == 0 => candidates.extend(player_names.iter().cloned()),
            "tp" | "teleport" if arg == 1 => candidates.extend(player_names.iter().cloned()),
            "msg" | "tell" | "w" if arg == 0 => candidates.extend(player_names.iter().cloned()),
            "gamemode" | "gm" if arg == 0 => {
                candidates.extend(["survival", "creative", "adventure", "spectator"].map(String::from));
            }
            "gamemode" | "gm" if arg == 1 => candidates.extend(player_names.iter().cloned()),
            "give" if arg == 0 => {
                candidates.extend(data::item_names().into_iter().filter_map(|n| n.strip_prefix("minecraft:")).map(String::from));
            }
            "give" if arg == 2 => candidates.extend(player_names.iter().cloned()),
            "summon" if arg == 0 => candidates.extend(crate::mobs::short_names().into_iter().map(String::from)),
            "weather" if arg == 0 => candidates.extend(["clear", "rain", "thunder"].map(String::from)),
            "difficulty" if arg == 0 => candidates.extend(["peaceful", "easy", "normal", "hard"].map(String::from)),
            "time" if arg == 0 => candidates.extend(["set", "add", "query"].map(String::from)),
            "time" if arg == 1 && previous.as_deref() == Some("set") => {
                candidates.extend(["day", "noon", "night", "midnight"].map(String::from));
            }
            "gamerule" if arg == 0 => candidates.extend(GAME_RULES.iter().map(|rule| rule.to_string())),
            "gamerule" if arg == 1 => candidates.extend(["true", "false"].map(String::from)),
            "op" | "deop" | "ban" | "pardon" if arg == 0 => candidates.extend(player_names.iter().cloned()),
            "whitelist" | "wl" if arg == 0 => candidates.extend(["add", "remove", "list", "on", "off"].map(String::from)),
            "whitelist" | "wl" if arg == 1 && matches!(previous.as_deref(), Some("add") | Some("remove")) => {
                candidates.extend(player_names.iter().cloned());
            }
            _ => {}
        }
    }

    let mut matches: Vec<String> = candidates
        .into_iter()
        .filter(|candidate| candidate.to_ascii_lowercase().starts_with(&prefix))
        .collect();
    matches.sort();
    matches.dedup();
    if matches.is_empty() {
        return (0, 0, Vec::new());
    }
    ((current_start + 1) as i32, current_word.chars().count() as i32, matches)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aether_protocol::Reader;

    #[test]
    fn command_tree_is_well_formed() {
        let payload = commands_payload();
        let mut r = Reader::new(&payload);
        let count = r.read_varint().unwrap();
        assert!(count > 20);
        for i in 0..count {
            let flags = r.read_u8().unwrap();
            let child_count = r.read_varint().unwrap();
            assert!(child_count >= 0);
            for _ in 0..child_count {
                let child = r.read_varint().unwrap();
                assert!(child > 0 && child < count, "child index in range");
            }
            if flags & 0x03 != 0 {
                let name = r.read_string(64).unwrap();
                assert!(!name.is_empty(), "node {} name", i);
            }
            if flags & 0x03 == 0x02 {
                let parser = r.read_varint().unwrap();
                assert!(parser >= 0);
                // All argument nodes in Aether's tree use parsers with no
                // properties except brigadier:string/integer. Parse the
                // properties for those two known parsers.
                if parser == data::command_argument_id("brigadier:string").unwrap() {
                    let _flags = r.read_u8().unwrap();
                } else if parser == data::command_argument_id("brigadier:integer").unwrap() {
                    let pf = r.read_u8().unwrap();
                    if pf & 1 != 0 {
                        let _ = r.read_i32().unwrap();
                    }
                    if pf & 2 != 0 {
                        let _ = r.read_i32().unwrap();
                    }
                }
            }
        }
        assert_eq!(r.read_varint().unwrap(), 0);
        assert!(r.is_empty());
    }

    #[test]
    fn command_suggestions() {
        let players = vec!["Alice".to_string(), "Bob".to_string()];
        let (start, len, matches) = suggestions("/ga", &players);
        assert_eq!((start, len), (1, 2));
        assert_eq!(matches, vec!["gamemode".to_string(), "gamerule".to_string()]);
        let (start, len, matches) = suggestions("/say hello", &players);
        assert_eq!((start, len), (0, 0));
        assert!(matches.is_empty());
        let (start, len, matches) = suggestions("hi al", &players);
        assert_eq!((start, len), (3, 2));
        assert_eq!(matches, vec!["Alice".to_string()]);
        let (_, _, matches) = suggestions("/zzz", &players);
        assert!(matches.is_empty());
    }

    #[test]
    fn argument_suggestions() {
        let players = vec!["Alice".to_string(), "Bob".to_string()];
        let (start, len, matches) = suggestions("/gamemode ", &players);
        assert_eq!((start, len), (10, 0));
        assert_eq!(matches, vec!["adventure", "creative", "spectator", "survival"]);
        let (start, len, matches) = suggestions("/give st", &players);
        assert_eq!((start, len), (6, 2));
        assert!(matches.contains(&"stone".to_string()));
        let (start, len, matches) = suggestions("/summon co", &players);
        assert_eq!((start, len), (8, 2));
        assert_eq!(matches, vec!["cow".to_string()]);
        let (start, len, matches) = suggestions("/gamerule keepInventory ", &players);
        assert_eq!((start, len), (24, 0));
        assert_eq!(matches, vec!["false".to_string(), "true".to_string()]);
        let (start, len, matches) = suggestions("/gamerule ", &players);
        assert_eq!((start, len), (10, 0));
        assert!(matches.contains(&"keepInventory".to_string()));
        let (start, len, matches) = suggestions("/weather th", &players);
        assert_eq!((start, len), (9, 2));
        assert_eq!(matches, vec!["thunder".to_string()]);
        let (_, _, matches) = suggestions("/kill @", &players);
        assert_eq!(matches, vec!["@a".to_string(), "@p".to_string(), "@r".to_string(), "@s".to_string()]);
        let (_, _, matches) = suggestions("/gamemode creative ", &players);
        assert_eq!(matches, vec!["Alice".to_string(), "Bob".to_string()]);
        let (_, _, matches) = suggestions("/time set ", &players);
        assert_eq!(matches, vec!["day", "midnight", "night", "noon"]);
        let (_, _, matches) = suggestions("/difficulty n", &players);
        assert_eq!(matches, vec!["normal".to_string()]);
        let (_, _, matches) = suggestions("/tp Alice ", &players);
        assert_eq!(matches, vec!["Alice".to_string(), "Bob".to_string()]);
        // Unknown command arguments give no suggestions.
        let (_, _, matches) = suggestions("/seed x", &players);
        assert!(matches.is_empty());
    }

    #[test]
    fn integer_props_encoding() {
        assert_eq!(integer_props(None, None), vec![0]);
        assert_eq!(integer_props(Some(1), Some(64)), vec![3, 0, 0, 0, 1, 0, 0, 0, 64]);
        assert_eq!(integer_props(Some(5), None), vec![1, 0, 0, 0, 5]);
    }
}

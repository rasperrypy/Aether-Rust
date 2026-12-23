//! Crafting, smelting and furnace fuel rules from the official 26.3 data pack.
//!
//! The tables `recipes.tsv` and `item_tags.tsv` are generated from the vanilla
//! server jar by `tools/recipe-generator/extract.py` (research helper, not part
//! of the build). They cover shaped crafting, shapeless crafting and furnace
//! smelting. Special recipes (fireworks, maps, banners, ...) and other
//! stations (stonecutter, smithing, blasting, smoking, campfire) are not
//! implemented.

use std::collections::HashMap;
use std::sync::OnceLock;

use aether_data as data;
use aether_protocol::packets::ItemStack;

/// One recipe slot: any of the listed item ids matches.
#[derive(Clone, Debug)]
pub struct Ingredient {
    pub items: Vec<i32>,
}

impl Ingredient {
    fn matches(&self, item_id: i32) -> bool {
        self.items.contains(&item_id)
    }
}

pub struct ShapedRecipe {
    result: i32,
    count: i32,
    width: usize,
    height: usize,
    /// Row-major pattern cells; `.` is an empty slot, other characters refer
    /// to `keys`.
    cells: Vec<char>,
    keys: Vec<(char, Ingredient)>,
}

impl ShapedRecipe {
    fn matches(&self, ids: &[Option<i32>], mirror: bool) -> bool {
        for y in 0..self.height {
            for x in 0..self.width {
                let cell_x = if mirror { self.width - 1 - x } else { x };
                let cell = self.cells[y * self.width + cell_x];
                let item = ids[y * self.width + x];
                if cell == '.' {
                    if item.is_some() {
                        return false;
                    }
                    continue;
                }
                let Some(item) = item else { return false };
                let Some((_, ingredient)) = self.keys.iter().find(|(key, _)| *key == cell) else { return false };
                if !ingredient.matches(item) {
                    return false;
                }
            }
        }
        true
    }
}

pub struct ShapelessRecipe {
    result: i32,
    count: i32,
    ingredients: Vec<Ingredient>,
}

impl ShapelessRecipe {
    fn matches(&self, present: &[i32]) -> bool {
        if self.ingredients.len() != present.len() {
            return false;
        }
        let mut used = vec![false; present.len()];
        assign(&self.ingredients, present, &mut used, 0)
    }
}

fn assign(ingredients: &[Ingredient], present: &[i32], used: &mut [bool], index: usize) -> bool {
    if index == ingredients.len() {
        return true;
    }
    for (i, &item) in present.iter().enumerate() {
        if !used[i] && ingredients[index].matches(item) {
            used[i] = true;
            if assign(ingredients, present, used, index + 1) {
                return true;
            }
            used[i] = false;
        }
    }
    false
}

struct SmeltRecipe {
    result: i32,
    count: i32,
    ticks: i32,
}

struct Tables {
    shaped: Vec<ShapedRecipe>,
    shapeless: Vec<ShapelessRecipe>,
    smelting: HashMap<i32, SmeltRecipe>,
}

fn parse_ingredient(text: &str, tags: &HashMap<String, Vec<i32>>) -> Ingredient {
    let mut items = Vec::new();
    for alt in text.split(',') {
        let alt = alt.trim();
        if let Some(tag) = alt.strip_prefix('#') {
            if let Some(list) = tags.get(tag) {
                items.extend(list.iter().copied());
            }
        } else if let Some(id) = data::item_id(alt) {
            items.push(id);
        }
    }
    items.sort_unstable();
    items.dedup();
    Ingredient { items }
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut tags: HashMap<String, Vec<i32>> = HashMap::new();
        for line in include_str!("../../../data/minecraft-26.3/generated/item_tags.tsv").lines() {
            let Some((name, list)) = line.split_once('\t') else { continue };
            let items: Vec<i32> = list.split(',').filter_map(data::item_id).collect();
            tags.insert(name.to_string(), items);
        }
        let mut shaped = Vec::new();
        let mut shapeless = Vec::new();
        let mut smelting = HashMap::new();
        for line in include_str!("../../../data/minecraft-26.3/generated/recipes.tsv").lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields.first().copied() {
                Some("shaped") if fields.len() == 6 => {
                    let Some(result) = data::item_id(fields[1]) else { continue };
                    let Ok(count) = fields[2].parse::<i32>() else { continue };
                    let Ok(height) = fields[3].parse::<usize>() else { continue };
                    let cells: Vec<char> = fields[4].chars().collect();
                    if height == 0 || cells.len() % height != 0 {
                        continue;
                    }
                    let width = cells.len() / height;
                    if width == 0 || width > 3 || height > 3 {
                        continue;
                    }
                    let mut keys = Vec::new();
                    for def in fields[5].split('|') {
                        let Some((key, ing)) = def.split_once('=') else { continue };
                        let Some(key) = key.chars().next() else { continue };
                        keys.push((key, parse_ingredient(ing, &tags)));
                    }
                    shaped.push(ShapedRecipe { result, count: count.max(1), width, height, cells, keys });
                }
                Some("shapeless") if fields.len() == 4 => {
                    let Some(result) = data::item_id(fields[1]) else { continue };
                    let Ok(count) = fields[2].parse::<i32>() else { continue };
                    let ingredients: Vec<Ingredient> =
                        fields[3].split(';').map(|text| parse_ingredient(text, &tags)).collect();
                    if ingredients.is_empty() || ingredients.iter().any(|ing| ing.items.is_empty()) {
                        continue;
                    }
                    shapeless.push(ShapelessRecipe { result, count: count.max(1), ingredients });
                }
                Some("smelting") if fields.len() == 5 => {
                    let Some(result) = data::item_id(fields[1]) else { continue };
                    let Ok(count) = fields[2].parse::<i32>() else { continue };
                    let Ok(ticks) = fields[3].parse::<i32>() else { continue };
                    let ingredient = parse_ingredient(fields[4], &tags);
                    let recipe = SmeltRecipe { result, count: count.max(1), ticks: ticks.max(1) };
                    for &input in &ingredient.items {
                        smelting.entry(input).or_insert(SmeltRecipe {
                            result: recipe.result,
                            count: recipe.count,
                            ticks: recipe.ticks,
                        });
                    }
                }
                _ => {}
            }
        }
        Tables { shaped, shapeless, smelting }
    })
}

/// Finds the crafting result for a crafting grid (`width × width`, row-major).
/// Empty cells are ignored; the grid is trimmed to its bounding box and shaped
/// recipes may be mirrored like in vanilla. Returns an empty stack when no
/// recipe matches.
pub fn match_crafting(grid: &[ItemStack], width: usize) -> ItemStack {
    let t = tables();
    let height = if width <= 2 { 2 } else { 3 };
    if grid.len() < width * height {
        return ItemStack::EMPTY;
    }
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (width, 0usize, height, 0usize);
    let mut any = false;
    for y in 0..height {
        for x in 0..width {
            if !grid[y * width + x].is_empty() {
                any = true;
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
    }
    if !any {
        return ItemStack::EMPTY;
    }
    let bw = max_x - min_x + 1;
    let bh = max_y - min_y + 1;
    let mut ids: Vec<Option<i32>> = Vec::with_capacity(bw * bh);
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let stack = grid[y * width + x];
            ids.push(if stack.is_empty() { None } else { Some(stack.item_id) });
        }
    }
    for recipe in &t.shaped {
        if recipe.width == bw && recipe.height == bh && (recipe.matches(&ids, false) || recipe.matches(&ids, true)) {
            return ItemStack::new(recipe.result, recipe.count);
        }
    }
    let present: Vec<i32> = ids.iter().filter_map(|id| *id).collect();
    for recipe in &t.shapeless {
        if recipe.matches(&present) {
            return ItemStack::new(recipe.result, recipe.count);
        }
    }
    ItemStack::EMPTY
}

/// Furnace smelting result for an input item: `(result item id, count, ticks)`.
pub fn smelt_result(input_id: i32) -> Option<(i32, i32, i32)> {
    tables().smelting.get(&input_id).map(|r| (r.result, r.count, r.ticks))
}

/// Burn time in ticks for a furnace fuel item (0 when it is not a fuel).
pub fn fuel_ticks(item_id: i32) -> i32 {
    let Some(name) = data::item_name(item_id) else { return 0 };
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    match short {
        "coal" | "charcoal" => 1600,
        "coal_block" => 16000,
        "lava_bucket" => 20000,
        "blaze_rod" => 2400,
        "dried_kelp_block" => 4000,
        "stick" => 100,
        "bamboo" => 50,
        "crafting_table" | "chest" | "trapped_chest" | "barrel" | "bookshelf" | "lectern" | "composter"
        | "note_block" | "jukebox" | "daylight_detector" => 300,
        other if other.ends_with("_planks")
            || other.ends_with("_log")
            || other.ends_with("_wood")
            || other.ends_with("_stem")
            || other.ends_with("_hyphae") =>
        {
            300
        }
        other if other.ends_with("_sapling") => 100,
        "wooden_shovel" | "wooden_pickaxe" | "wooden_axe" | "wooden_hoe" | "wooden_sword" => 200,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str) -> ItemStack {
        ItemStack::new(data::item_id(name).unwrap(), 1)
    }

    #[test]
    fn parsing_found_the_vanilla_tables() {
        let t = tables();
        assert!(t.shaped.len() > 800, "shaped recipes: {}", t.shaped.len());
        assert!(t.shapeless.len() > 350, "shapeless recipes: {}", t.shapeless.len());
        assert!(t.smelting.len() > 50, "smelting inputs: {}", t.smelting.len());
        let tags: HashMap<String, Vec<i32>> = [("minecraft:planks".to_string(), vec![1, 2, 3])].into_iter().collect();
        let ingredient = parse_ingredient("#minecraft:planks,minecraft:stick", &tags);
        assert_eq!(ingredient.items.len(), 4, "tag and item alternatives resolved");
    }

    #[test]
    fn crafting_basics() {
        let planks = data::item_id("minecraft:oak_planks").unwrap();
        let log = item("minecraft:oak_log");
        let empty = ItemStack::EMPTY;
        // Oak log -> 4 oak planks (shapeless).
        let grid = [log, empty, empty, empty];
        let result = match_crafting(&grid, 2);
        assert_eq!((result.item_id, result.count), (planks, 4));
        // Coal above stick -> 4 torches (shaped, 1 wide, 2 high).
        let grid = [item("minecraft:coal"), empty, item("minecraft:stick"), empty];
        let result = match_crafting(&grid, 2);
        assert_eq!(result.item_id, data::item_id("minecraft:torch").unwrap());
        assert_eq!(result.count, 4);
        // 3×3 chest: ring of planks.
        let p = item("minecraft:oak_planks");
        let grid = [p, p, p, p, empty, p, p, p, p];
        assert_eq!(match_crafting(&grid, 3).item_id, data::item_id("minecraft:chest").unwrap());
        // Iron pickaxe uses the iron tool materials tag.
        let i = item("minecraft:iron_ingot");
        let s = item("minecraft:stick");
        let grid = [i, i, i, empty, s, empty, empty, s, empty];
        assert_eq!(match_crafting(&grid, 3).item_id, data::item_id("minecraft:iron_pickaxe").unwrap());
        // Invalid grid yields nothing (a lone diamond has no recipe).
        let grid = [item("minecraft:diamond"), empty, empty, empty];
        assert!(match_crafting(&grid, 2).is_empty());
    }

    #[test]
    fn smelting_and_fuel() {
        let raw = data::item_id("minecraft:raw_iron").unwrap();
        let result = smelt_result(raw).unwrap();
        assert_eq!(result, (data::item_id("minecraft:iron_ingot").unwrap(), 1, 200));
        assert!(smelt_result(data::item_id("minecraft:dirt").unwrap()).is_none());
        assert_eq!(fuel_ticks(data::item_id("minecraft:coal").unwrap()), 1600);
        assert_eq!(fuel_ticks(data::item_id("minecraft:oak_planks").unwrap()), 300);
        assert_eq!(fuel_ticks(data::item_id("minecraft:stone").unwrap()), 0);
    }
}

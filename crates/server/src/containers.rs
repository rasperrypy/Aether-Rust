//! Containers: block entities (chests, furnaces), menu slot layouts and the
//! server-side click logic for the vanilla container protocol.

use std::ops::Range;

use aether_data as data;
use aether_nbt::{Compound, Tag};
use aether_protocol::packets::ItemStack;

use crate::recipes;

/// Block entity kinds Aether stores (only ones with an inventory).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlockEntityKind {
    Furnace,
    Chest,
}

impl BlockEntityKind {
    pub fn from_block_name(name: &str) -> Option<Self> {
        match name {
            "minecraft:chest" => Some(BlockEntityKind::Chest),
            "minecraft:furnace" => Some(BlockEntityKind::Furnace),
            _ => None,
        }
    }

    /// `minecraft:block_entity_type` registry id (26.3).
    pub fn type_id(self) -> i32 {
        match self {
            BlockEntityKind::Furnace => 0,
            BlockEntityKind::Chest => 1,
        }
    }

    pub fn nbt_id(self) -> &'static str {
        match self {
            BlockEntityKind::Furnace => "minecraft:furnace",
            BlockEntityKind::Chest => "minecraft:chest",
        }
    }

    pub fn slot_count(self) -> usize {
        match self {
            BlockEntityKind::Furnace => 3,
            BlockEntityKind::Chest => 27,
        }
    }

    /// `minecraft:menu` registry id (26.3).
    pub fn window_type(self) -> i32 {
        match self {
            BlockEntityKind::Furnace => 14,
            BlockEntityKind::Chest => 2,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            BlockEntityKind::Furnace => "Furnace",
            BlockEntityKind::Chest => "Chest",
        }
    }
}

#[derive(Clone, Debug)]
pub struct BlockEntity {
    pub kind: BlockEntityKind,
    pub slots: Vec<ItemStack>,
    pub burn_time: i32,
    pub burn_total: i32,
    pub cook_time: i32,
    pub cook_total: i32,
}

impl BlockEntity {
    pub fn new(kind: BlockEntityKind) -> Self {
        BlockEntity {
            kind,
            slots: vec![ItemStack::EMPTY; kind.slot_count()],
            burn_time: 0,
            burn_total: 0,
            cook_time: 0,
            cook_total: 0,
        }
    }

    /// Block entity NBT (`id`, optional `x`/`y`/`z`, `Items`, furnace timers).
    pub fn to_tag(&self, pos: Option<(i32, i32, i32)>) -> Compound {
        let mut c = Compound::new();
        c.insert("id", Tag::String(self.kind.nbt_id().into()));
        if let Some((x, y, z)) = pos {
            c.insert("x", Tag::Int(x));
            c.insert("y", Tag::Int(y));
            c.insert("z", Tag::Int(z));
        }
        let mut items = Vec::new();
        for (slot, stack) in self.slots.iter().enumerate() {
            if stack.is_empty() {
                continue;
            }
            let Some(name) = data::item_name(stack.item_id) else { continue };
            let mut item = Compound::new();
            item.insert("Slot", Tag::Byte(slot as i8));
            item.insert("id", Tag::String(name.to_string()));
            item.insert("count", Tag::Int(stack.count));
            items.push(Tag::Compound(item));
        }
        c.insert("Items", Tag::List(items));
        if self.kind == BlockEntityKind::Furnace {
            c.insert("BurnTime", Tag::Short(self.burn_time.clamp(0, i16::MAX as i32) as i16));
            c.insert("BurnTimeTotal", Tag::Short(self.burn_total.clamp(0, i16::MAX as i32) as i16));
            c.insert("CookTime", Tag::Short(self.cook_time.clamp(0, i16::MAX as i32) as i16));
            c.insert("CookTimeTotal", Tag::Short(self.cook_total.clamp(0, i16::MAX as i32) as i16));
        }
        c
    }

    pub fn from_tag(c: &Compound) -> Option<Self> {
        let id = c.get_str("id")?;
        let kind = match id {
            "minecraft:furnace" => BlockEntityKind::Furnace,
            "minecraft:chest" => BlockEntityKind::Chest,
            _ => return None,
        };
        let mut be = BlockEntity::new(kind);
        if let Some(list) = c.get("Items").and_then(|t| t.as_list()) {
            for entry in list {
                let Some(item) = entry.as_compound() else { continue };
                let slot = item.get_i32("Slot").unwrap_or(-1);
                if slot < 0 || slot as usize >= be.slots.len() {
                    continue;
                }
                let item_id = match item.get("id") {
                    Some(Tag::String(name)) => data::item_id(name).unwrap_or(0),
                    Some(Tag::Int(id)) => *id,
                    _ => 0,
                };
                let count = item.get_i32("count").or_else(|| item.get_i32("Count")).unwrap_or(1);
                if item_id > 0 && count > 0 {
                    let max = max_stack_size(item_id);
                    be.slots[slot as usize] = ItemStack::new(item_id, count.min(max));
                }
            }
        }
        if kind == BlockEntityKind::Furnace {
            be.burn_time = c.get_i32("BurnTime").unwrap_or(0).max(0);
            be.burn_total = c
                .get_i32("BurnTimeTotal")
                .or_else(|| c.get_i32("BurnTime"))
                .unwrap_or(0)
                .max(be.burn_time);
            be.cook_time = c.get_i32("CookTime").unwrap_or(0).max(0);
            be.cook_total = c.get_i32("CookTimeTotal").unwrap_or(0).max(0);
        }
        Some(be)
    }

    /// Advances a furnace by one tick: burns fuel, smelts the input when a
    /// recipe matches and the output has room.
    pub fn tick_furnace(&mut self) {
        if self.burn_time > 0 {
            self.burn_time -= 1;
        }
        let input = self.slots[0];
        let output = self.slots[2];
        let recipe = if input.is_empty() { None } else { recipes::smelt_result(input.item_id) };
        let can_smelt = match recipe {
            Some((result, count, _)) => {
                let max = max_stack_size(result);
                output.is_empty() || (output.item_id == result && output.count + count <= max)
            }
            None => false,
        };
        if self.burn_time == 0 && can_smelt {
            let fuel = self.slots[1];
            let ticks = if fuel.is_empty() { 0 } else { recipes::fuel_ticks(fuel.item_id) };
            if ticks > 0 {
                self.slots[1].count -= 1;
                if self.slots[1].count <= 0 {
                    self.slots[1] = ItemStack::EMPTY;
                }
                self.burn_time = ticks;
                self.burn_total = ticks;
            }
        }
        if let Some((result, count, ticks)) = recipe {
            if self.burn_time > 0 && can_smelt {
                self.cook_total = ticks;
                self.cook_time += 1;
                if self.cook_time >= ticks {
                    self.cook_time = 0;
                    self.slots[0].count -= 1;
                    if self.slots[0].count <= 0 {
                        self.slots[0] = ItemStack::EMPTY;
                    }
                    if self.slots[2].is_empty() {
                        self.slots[2] = ItemStack::new(result, count);
                    } else {
                        self.slots[2].count += count;
                    }
                }
            } else if self.cook_time > 0 {
                self.cook_time = (self.cook_time - 2).max(0);
            }
        } else {
            self.cook_time = 0;
        }
    }

    /// Furnace sync properties: `[burn left, max burn, cook progress, max cook]`.
    pub fn props(&self) -> [i16; 4] {
        [
            self.burn_time.clamp(0, i16::MAX as i32) as i16,
            self.burn_total.clamp(0, i16::MAX as i32) as i16,
            self.cook_time.clamp(0, i16::MAX as i32) as i16,
            self.cook_total.clamp(0, i16::MAX as i32) as i16,
        ]
    }
}

/// Menu kinds Aether can open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuKind {
    Inventory,
    Chest,
    CraftingTable,
    Furnace,
}

impl MenuKind {
    pub fn window_id(self) -> i32 {
        match self {
            MenuKind::Inventory => 0,
            _ => 1,
        }
    }

    pub fn window_type(self) -> i32 {
        match self {
            MenuKind::Inventory => 0,
            MenuKind::Chest => 2,
            MenuKind::CraftingTable => 12,
            MenuKind::Furnace => 14,
        }
    }
}

/// A menu open for one player.
pub struct OpenMenu {
    pub kind: MenuKind,
    pub pos: Option<(i32, i32, i32)>,
    pub window_id: i32,
    pub state_id: i32,
    /// Crafting grid (4 slots for the inventory, 9 for a crafting table).
    pub grid: Vec<ItemStack>,
    /// Item held on the cursor.
    pub carried: ItemStack,
    /// Last furnace properties sent to this player.
    pub props: [i16; 4],
}

impl OpenMenu {
    pub fn new(kind: MenuKind, pos: Option<(i32, i32, i32)>, state_id: i32) -> Self {
        let grid = match kind {
            MenuKind::Inventory => vec![ItemStack::EMPTY; 4],
            MenuKind::CraftingTable => vec![ItemStack::EMPTY; 9],
            _ => Vec::new(),
        };
        OpenMenu {
            kind,
            pos,
            window_id: kind.window_id(),
            state_id,
            grid,
            carried: ItemStack::EMPTY,
            props: [0; 4],
        }
    }

    pub fn grid_width(&self) -> usize {
        match self.kind {
            MenuKind::Inventory => 2,
            MenuKind::CraftingTable => 3,
            _ => 0,
        }
    }
}

/// Client slot-index layout of a menu.
pub struct Layout {
    pub kind: MenuKind,
    pub total: usize,
    pub result: Option<usize>,
    pub grid: Option<(usize, usize)>,
    pub container: Range<usize>,
    pub main: Range<usize>,
    pub hotbar: Range<usize>,
    pub furnace: bool,
}

pub fn layout(kind: MenuKind) -> Layout {
    match kind {
        MenuKind::Inventory => Layout {
            kind: MenuKind::Inventory,
            total: 46,
            result: Some(0),
            grid: Some((1, 2)),
            container: 1..5,
            main: 9..36,
            hotbar: 36..45,
            furnace: false,
        },
        MenuKind::Chest => Layout {
            kind: MenuKind::Chest,
            total: 63,
            result: None,
            grid: None,
            container: 0..27,
            main: 27..54,
            hotbar: 54..63,
            furnace: false,
        },
        MenuKind::CraftingTable => Layout {
            kind: MenuKind::CraftingTable,
            total: 46,
            result: Some(0),
            grid: Some((1, 3)),
            container: 1..10,
            main: 10..37,
            hotbar: 37..46,
            furnace: false,
        },
        MenuKind::Furnace => Layout {
            kind: MenuKind::Furnace,
            total: 39,
            result: None,
            grid: None,
            container: 0..3,
            main: 3..30,
            hotbar: 30..39,
            furnace: true,
        },
    }
}

/// Maximum stack size for an item (simplified: 64 for blocks and materials,
/// 16 for throwables, 1 for tools, armour and containers).
pub fn max_stack_size(item_id: i32) -> i32 {
    let Some(name) = data::item_name(item_id) else { return 64 };
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    // Unstackable items: tools, armour, buckets, boats, minecarts, potions,
    // beds, doors, signs, saddles, horse/wolf armour, stews and cake.
    const SINGLE_EXACT: &[&str] = &[
        "bow", "crossbow", "trident", "shield", "bucket", "flint_and_steel", "shears", "fishing_rod", "elytra",
        "totem_of_undying", "saddle", "cake", "potion", "splash_potion", "lingering_potion", "suspicious_stew",
        "mushroom_stew", "beetroot_soup", "rabbit_stew",
    ];
    if SINGLE_EXACT.contains(&short) {
        return 1;
    }
    const SINGLE_SUFFIXES: &[&str] = &[
        "_sword", "_pickaxe", "_shovel", "_hoe", "_helmet", "_chestplate", "_leggings", "_boots", "_bucket", "_boat",
        "_minecart", "_horse_armor", "_wolf_armor", "_bed", "_door", "_sign", "_banner", "_shulker_box",
    ];
    if SINGLE_SUFFIXES.iter().any(|suffix| short.ends_with(suffix)) {
        return 1;
    }
    // 16-stackable items: eggs, snowballs, ender pearls/eyes, bottles o'
    // enchanting and honey bottles.
    const SIXTEEN: &[&str] = &[
        "egg", "blue_egg", "brown_egg", "snowball", "ender_pearl", "ender_eye", "experience_bottle", "honey_bottle",
    ];
    if SIXTEEN.contains(&short) {
        return 16;
    }
    64
}

/// Whether a stack may be placed into a slot by a player click.
pub fn can_place(layout: &Layout, index: usize, item: ItemStack) -> bool {
    if item.is_empty() {
        return true;
    }
    if layout.result == Some(index) {
        return false;
    }
    if layout.furnace {
        match index {
            0 => recipes::smelt_result(item.item_id).is_some(),
            1 => recipes::fuel_ticks(item.item_id) > 0,
            2 => false,
            _ => true,
        }
    } else {
        true
    }
}

fn recompute_result(layout: &Layout, slots: &mut [ItemStack]) {
    if let (Some(result), Some((start, width))) = (layout.result, layout.grid) {
        let grid = &slots[start..start + width * width];
        slots[result] = recipes::match_crafting(grid, width);
    }
}

fn consume_grid(layout: &Layout, slots: &mut [ItemStack]) {
    if let Some((start, width)) = layout.grid {
        for slot in &mut slots[start..start + width * width] {
            if !slot.is_empty() {
                slot.count -= 1;
                if slot.count <= 0 {
                    *slot = ItemStack::EMPTY;
                }
            }
        }
    }
}

fn range_room(slots: &[ItemStack], range: &Range<usize>, item: ItemStack, max: i32) -> i32 {
    let mut room = 0;
    for i in range.clone() {
        let s = &slots[i];
        if s.is_empty() {
            room += max;
        } else if s.item_id == item.item_id {
            room += (max - s.count).max(0);
        }
    }
    room
}

fn add_to_range(slots: &mut [ItemStack], range: &Range<usize>, mut item: ItemStack, max: i32) -> ItemStack {
    if item.is_empty() {
        return item;
    }
    for i in range.clone() {
        let s = &mut slots[i];
        if s.item_id == item.item_id && s.count < max {
            let add = (max - s.count).min(item.count);
            s.count += add;
            item.count -= add;
            if item.count <= 0 {
                return ItemStack::EMPTY;
            }
        }
    }
    for i in range.clone() {
        let s = &mut slots[i];
        if s.is_empty() && item.count > 0 {
            let add = max.min(item.count);
            *s = ItemStack::new(item.item_id, add);
            item.count -= add;
            if item.count <= 0 {
                return ItemStack::EMPTY;
            }
        }
    }
    item
}

/// Moves a stack from `from` into the first range with room for the whole
/// stack. Returns false (and changes nothing) when it does not fit.
fn quick_move(slots: &mut [ItemStack], from: usize, targets: &[Range<usize>]) -> bool {
    let item = slots[from];
    if item.is_empty() {
        return false;
    }
    let max = max_stack_size(item.item_id);
    let mut room = 0;
    for range in targets {
        room += range_room(slots, range, item, max);
    }
    if room < item.count {
        return false;
    }
    slots[from] = ItemStack::EMPTY;
    let mut left = item;
    for range in targets {
        left = add_to_range(slots, range, left, max);
        if left.is_empty() {
            break;
        }
    }
    if !left.is_empty() {
        slots[from] = left;
    }
    true
}

/// Applies one `container_click` from the client to the server slot snapshot.
/// Returns stacks to throw into the world in front of the player.
///
/// `mode`: 0 click, 1 shift-click, 2 hotbar swap, 3 creative clone,
/// 4 throw, 5/6 drag/double-click (ignored, the menu is resynced).
pub fn apply_click(
    layout: &Layout,
    slots: &mut [ItemStack],
    carried: &mut ItemStack,
    slot: i32,
    button: i8,
    mode: i32,
    creative: bool,
) -> Vec<ItemStack> {
    let mut dropped = Vec::new();
    recompute_result(layout, slots);
    // Click outside the window: drop the carried stack (or one item).
    if slot == -999 {
        if mode == 0 && !carried.is_empty() {
            if button == 1 {
                dropped.push(ItemStack::new(carried.item_id, 1));
                carried.count -= 1;
                if carried.count <= 0 {
                    *carried = ItemStack::EMPTY;
                }
            } else {
                dropped.push(*carried);
                *carried = ItemStack::EMPTY;
            }
        }
        return dropped;
    }
    if slot < 0 || slot as usize >= layout.total || slot as usize >= slots.len() {
        return dropped;
    }
    let index = slot as usize;
    let main_then_hotbar = [layout.main.clone(), layout.hotbar.clone()];

    // Result slot (inventory 2×2 and crafting table 3×3).
    if layout.result == Some(index) {
        let craft_once = |slots: &mut [ItemStack]| -> Option<ItemStack> {
            let result = slots[index];
            if result.is_empty() {
                return None;
            }
            consume_grid(layout, slots);
            recompute_result(layout, slots);
            Some(result)
        };
        match mode {
            0 => {
                let result = slots[index];
                if result.is_empty() {
                    return dropped;
                }
                let max = max_stack_size(result.item_id);
                if carried.is_empty() {
                    *carried = craft_once(slots).unwrap_or(ItemStack::EMPTY);
                } else if carried.item_id == result.item_id && carried.count + result.count <= max {
                    if let Some(r) = craft_once(slots) {
                        carried.count += r.count;
                    }
                }
            }
            1 => {
                for _ in 0..64 {
                    let result = slots[index];
                    if result.is_empty() {
                        break;
                    }
                    let max = max_stack_size(result.item_id);
                    let room: i32 = main_then_hotbar.iter().map(|r| range_room(slots, r, result, max)).sum();
                    if room < result.count {
                        break;
                    }
                    if craft_once(slots).is_none() {
                        break;
                    }
                    let mut left = result;
                    for range in &main_then_hotbar {
                        left = add_to_range(slots, range, left, max);
                    }
                }
            }
            2 => {
                let target = layout.hotbar.start + (button.clamp(0, 8) as usize);
                if target < slots.len() && target != index {
                    let result = slots[index];
                    if !result.is_empty() {
                        let max = max_stack_size(result.item_id);
                        let dst = slots[target];
                        if dst.is_empty() || (dst.item_id == result.item_id && dst.count + result.count <= max) {
                            if craft_once(slots).is_some() {
                                if slots[target].is_empty() {
                                    slots[target] = result;
                                } else {
                                    slots[target].count += result.count;
                                }
                            }
                        }
                    }
                }
            }
            3 if creative => {
                let result = slots[index];
                if !result.is_empty() {
                    *carried = ItemStack::new(result.item_id, max_stack_size(result.item_id));
                }
            }
            4 => {
                if !slots[index].is_empty() {
                    if let Some(result) = craft_once(slots) {
                        if button == 1 {
                            dropped.push(ItemStack::new(result.item_id, 1));
                        } else {
                            dropped.push(result);
                        }
                    }
                }
            }
            _ => {}
        }
        recompute_result(layout, slots);
        return dropped;
    }

    match mode {
        0 => match button {
            0 => {
                if carried.is_empty() {
                    *carried = std::mem::replace(&mut slots[index], ItemStack::EMPTY);
                } else if slots[index].is_empty() {
                    if can_place(layout, index, *carried) {
                        slots[index] = std::mem::replace(carried, ItemStack::EMPTY);
                    }
                } else if slots[index].item_id == carried.item_id {
                    let max = max_stack_size(carried.item_id);
                    let add = (max - slots[index].count).max(0).min(carried.count);
                    slots[index].count += add;
                    carried.count -= add;
                    if carried.count <= 0 {
                        *carried = ItemStack::EMPTY;
                    }
                } else if can_place(layout, index, *carried) {
                    std::mem::swap(&mut slots[index], carried);
                }
            }
            _ => {
                if carried.is_empty() {
                    let total = slots[index].count;
                    let take = (total + 1) / 2;
                    *carried = ItemStack::new(slots[index].item_id, take);
                    slots[index].count -= take;
                    if slots[index].count <= 0 {
                        slots[index] = ItemStack::EMPTY;
                    }
                } else if slots[index].is_empty() {
                    if can_place(layout, index, *carried) {
                        slots[index] = ItemStack::new(carried.item_id, 1);
                        carried.count -= 1;
                        if carried.count <= 0 {
                            *carried = ItemStack::EMPTY;
                        }
                    }
                } else if slots[index].item_id == carried.item_id {
                    let max = max_stack_size(carried.item_id);
                    if can_place(layout, index, *carried) && slots[index].count < max {
                        slots[index].count += 1;
                        carried.count -= 1;
                        if carried.count <= 0 {
                            *carried = ItemStack::EMPTY;
                        }
                    }
                } else if can_place(layout, index, *carried) {
                    std::mem::swap(&mut slots[index], carried);
                }
            }
        },
        1 => {
            if layout.furnace {
                if layout.container.contains(&index) {
                    // Result slot 2 is handled like any container slot; input
                    // and fuel move to the player inventory.
                    quick_move(slots, index, &main_then_hotbar);
                } else {
                    let item = slots[index];
                    if !item.is_empty() {
                        let max = max_stack_size(item.item_id);
                        let target_range: Range<usize> = if recipes::fuel_ticks(item.item_id) > 0 {
                            1..2
                        } else if recipes::smelt_result(item.item_id).is_some() {
                            0..1
                        } else {
                            0..0
                        };
                        if !target_range.is_empty() {
                            quick_move_prefer(slots, index, &target_range, &main_then_hotbar, max);
                        }
                    }
                }
            } else if layout.container.contains(&index) {
                quick_move(slots, index, &main_then_hotbar);
            } else if layout.main.contains(&index) || layout.hotbar.contains(&index) {
                if layout.kind == MenuKind::Chest {
                    if !quick_move(slots, index, &[layout.container.clone()]) {
                        // Chest full: move between main inventory and hotbar.
                        if layout.main.contains(&index) {
                            quick_move(slots, index, &[layout.hotbar.clone()]);
                        } else {
                            quick_move(slots, index, &[layout.main.clone()]);
                        }
                    }
                } else if layout.kind == MenuKind::CraftingTable || layout.kind == MenuKind::Inventory {
                    if layout.main.contains(&index) {
                        quick_move(slots, index, &[layout.hotbar.clone()]);
                    } else {
                        quick_move(slots, index, &[layout.main.clone()]);
                    }
                }
            } else if layout.grid.map(|(start, width)| index >= start && index < start + width * width).unwrap_or(false) {
                quick_move(slots, index, &main_then_hotbar);
            } else if layout.kind == MenuKind::Inventory {
                // Armor and offhand slots move into the main inventory.
                quick_move(slots, index, &main_then_hotbar);
            }
        }
        2 => {
            let target = layout.hotbar.start + (button.clamp(0, 8) as usize);
            if target < slots.len() && target != index {
                let a = slots[index];
                let b = slots[target];
                let ok_a = a.is_empty() || can_place(layout, target, a);
                let ok_b = b.is_empty() || can_place(layout, index, b);
                if ok_a && ok_b {
                    slots.swap(index, target);
                }
            }
        }
        3 if creative => {
            if carried.is_empty() && !slots[index].is_empty() {
                *carried = ItemStack::new(slots[index].item_id, max_stack_size(slots[index].item_id));
            }
        }
        4 => {
            if !slots[index].is_empty() {
                if button == 1 {
                    dropped.push(ItemStack::new(slots[index].item_id, 1));
                    slots[index].count -= 1;
                    if slots[index].count <= 0 {
                        slots[index] = ItemStack::EMPTY;
                    }
                } else {
                    dropped.push(std::mem::replace(&mut slots[index], ItemStack::EMPTY));
                }
            }
        }
        _ => {}
    }
    recompute_result(layout, slots);
    dropped
}

/// Moves a stack into `preferred` first, then spills the rest into `fallback`
/// player ranges. Returns true when at least something moved.
fn quick_move_prefer(
    slots: &mut [ItemStack],
    from: usize,
    preferred: &Range<usize>,
    fallback: &[Range<usize>],
    max: i32,
) -> bool {
    let item = slots[from];
    if item.is_empty() {
        return false;
    }
    let before = item.count;
    let mut room = range_room(slots, preferred, item, max);
    for range in fallback {
        room += range_room(slots, range, item, max);
    }
    if room <= 0 {
        return false;
    }
    slots[from] = ItemStack::EMPTY;
    let mut left = add_to_range(slots, preferred, item, max);
    for range in fallback {
        if left.is_empty() {
            break;
        }
        left = add_to_range(slots, range, left, max);
    }
    if !left.is_empty() {
        slots[from] = left;
    }
    left.count < before
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, count: i32) -> ItemStack {
        ItemStack::new(data::item_id(name).unwrap(), count)
    }

    #[test]
    fn chest_click_moves_and_merges() {
        let l = layout(MenuKind::Chest);
        let mut slots = vec![ItemStack::EMPTY; l.total];
        let mut carried = item("minecraft:cobblestone", 10);
        // Place the whole carried stack into an empty chest slot.
        apply_click(&l, &mut slots, &mut carried, 0, 0, 0, false);
        assert!(carried.is_empty());
        assert_eq!(slots[0].count, 10);
        // Pick it up again.
        apply_click(&l, &mut slots, &mut carried, 0, 0, 0, false);
        assert_eq!(carried.count, 10);
        assert!(slots[0].is_empty());
        // Right click places one item.
        apply_click(&l, &mut slots, &mut carried, 1, 1, 0, false);
        assert_eq!((slots[1].item_id, slots[1].count), (carried.item_id, 1));
        assert_eq!(carried.count, 9);
        // Shift-click a player slot moves it into the chest.
        slots[27] = item("minecraft:dirt", 5);
        apply_click(&l, &mut slots, &mut carried, 27, 0, 1, false);
        assert!(slots[27].is_empty());
        assert!(slots.iter().any(|s| s.item_id == data::item_id("minecraft:dirt").unwrap() && s.count == 5));
        // Throwing drops items on the ground.
        let dropped = apply_click(&l, &mut slots, &mut carried, 1, 0, 4, false);
        assert_eq!(dropped.len(), 1);
        assert!(slots[1].is_empty());
    }

    #[test]
    fn crafting_result_crafts_and_consumes() {
        let l = layout(MenuKind::Inventory);
        let mut slots = vec![ItemStack::EMPTY; l.total];
        slots[1] = item("minecraft:oak_log", 2);
        let mut carried = ItemStack::EMPTY;
        // Taking the result consumes one log and gives 4 planks.
        apply_click(&l, &mut slots, &mut carried, 0, 0, 0, false);
        assert_eq!(carried.item_id, data::item_id("minecraft:oak_planks").unwrap());
        assert_eq!(carried.count, 4);
        assert_eq!(slots[1].count, 1);
        // Shift-click crafts the remaining log straight into the inventory.
        apply_click(&l, &mut slots, &mut carried, 0, 0, 1, false);
        assert!(slots[1].is_empty());
        let planks: i32 = slots[l.main.start..l.hotbar.end]
            .iter()
            .filter(|s| s.item_id == carried.item_id)
            .map(|s| s.count)
            .sum();
        assert_eq!(planks, 4);
        // A 3×3 crafting table recipe (chest).
        let l = layout(MenuKind::CraftingTable);
        let mut slots = vec![ItemStack::EMPTY; l.total];
        for i in 0..9 {
            if i != 4 {
                slots[1 + i] = item("minecraft:oak_planks", 1);
            }
        }
        let mut carried = ItemStack::EMPTY;
        apply_click(&l, &mut slots, &mut carried, 0, 0, 0, false);
        assert_eq!(carried.item_id, data::item_id("minecraft:chest").unwrap());
        assert!((1..10).all(|i| slots[i].is_empty()));
    }

    #[test]
    fn furnace_slots_restrict_items_and_smelt() {
        let l = layout(MenuKind::Furnace);
        let mut slots = vec![ItemStack::EMPTY; l.total];
        let mut carried = item("minecraft:raw_iron", 2);
        // Raw iron goes into the input slot, not the fuel slot.
        apply_click(&l, &mut slots, &mut carried, 1, 0, 0, false);
        assert!(slots[1].is_empty());
        apply_click(&l, &mut slots, &mut carried, 0, 0, 0, false);
        assert_eq!(slots[0].count, 2);
        // Coal shifts from the player inventory into the fuel slot.
        slots[l.hotbar.start] = item("minecraft:coal", 1);
        apply_click(&l, &mut slots, &mut carried, l.hotbar.start as i32, 0, 1, false);
        assert_eq!(slots[1].item_id, data::item_id("minecraft:coal").unwrap());
        // A block cannot be placed into the output slot.
        let mut carried = item("minecraft:stone", 1);
        apply_click(&l, &mut slots, &mut carried, 2, 0, 0, false);
        assert!(slots[2].is_empty());
        assert_eq!(carried.count, 1);
        // Furnace tick smelts the raw iron.
        let mut be = BlockEntity::new(BlockEntityKind::Furnace);
        be.slots[0] = item("minecraft:raw_iron", 1);
        be.slots[1] = item("minecraft:coal", 1);
        for _ in 0..200 {
            be.tick_furnace();
        }
        assert_eq!(be.slots[2].item_id, data::item_id("minecraft:iron_ingot").unwrap());
        assert!(be.slots[0].is_empty());
        assert!(be.burn_time > 0);
    }

    #[test]
    fn block_entity_nbt_roundtrip() {
        let mut be = BlockEntity::new(BlockEntityKind::Furnace);
        be.slots[0] = item("minecraft:raw_gold", 3);
        be.slots[2] = item("minecraft:gold_ingot", 2);
        be.burn_time = 100;
        be.burn_total = 300;
        be.cook_time = 42;
        be.cook_total = 200;
        let tag = be.to_tag(Some((10, 64, -5)));
        let back = BlockEntity::from_tag(&tag).unwrap();
        assert_eq!(back.kind, BlockEntityKind::Furnace);
        assert_eq!(back.slots[0], be.slots[0]);
        assert_eq!(back.slots[2], be.slots[2]);
        assert_eq!((back.burn_time, back.burn_total, back.cook_time, back.cook_total), (100, 300, 42, 200));
        let chest = BlockEntity::from_tag(&BlockEntity::new(BlockEntityKind::Chest).to_tag(None)).unwrap();
        assert_eq!(chest.kind, BlockEntityKind::Chest);
        assert!(chest.slots.iter().all(|s| s.is_empty()));
    }
}

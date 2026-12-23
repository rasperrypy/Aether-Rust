#!/usr/bin/env python3
"""Research helper: extracts the official 26.3 crafting and smelting recipes
from the vanilla server jar data pack into two compact TSV tables:

    data/minecraft-26.3/generated/item_tags.tsv
    data/minecraft-26.3/generated/recipes.tsv

Usage (from the repository root):
    python tools/recipe-generator/extract.py <path-to-extracted>/data/minecraft data/minecraft-26.3/generated

The vanilla data pack is extracted from the official server jar with
`jar xf server-26.3.jar data/minecraft/recipe data/minecraft/tags/item`.
This tool is not part of the build or the server runtime.
"""

import glob
import json
import os
import sys


def load_tags(tags_dir):
    raw = {}
    for path in glob.glob(os.path.join(tags_dir, "*.json")):
        name = "minecraft:" + os.path.basename(path)[:-5]
        with open(path, encoding="utf-8") as f:
            data = json.load(f)
        values = []
        for value in data.get("values", []):
            if isinstance(value, dict):
                if value.get("required", True) is False:
                    continue
                value = value.get("id")
            if value:
                values.append(value)
        raw[name] = values

    resolved = {}

    def resolve(name, stack=()):
        if name in resolved:
            return resolved[name]
        if name in stack:
            return set()
        out = set()
        for value in raw.get(name, []):
            if value.startswith("#"):
                out |= resolve(value[1:], stack + (name,))
            else:
                out.add(value)
        resolved[name] = out
        return out

    for name in raw:
        resolve(name)
    return {k: sorted(v) for k, v in resolved.items() if v}


def ingredient(value):
    values = value if isinstance(value, list) else [value]
    return ",".join(values)


def main():
    if len(sys.argv) != 3:
        print(__doc__)
        sys.exit(2)
    mc_dir, out_dir = sys.argv[1], sys.argv[2]
    os.makedirs(out_dir, exist_ok=True)

    tags = load_tags(os.path.join(mc_dir, "tags", "item"))
    with open(os.path.join(out_dir, "item_tags.tsv"), "w", encoding="utf-8", newline="\n") as f:
        for name in sorted(tags):
            f.write(name + "\t" + ",".join(tags[name]) + "\n")

    shaped, shapeless, smelting = [], [], []
    for path in sorted(glob.glob(os.path.join(mc_dir, "recipe", "*.json"))):
        with open(path, encoding="utf-8") as f:
            recipe = json.load(f)
        kind = recipe.get("type")
        result = recipe.get("result") or {}
        result_id = result.get("id")
        count = int(result.get("count", 1))
        if kind == "minecraft:crafting_shaped" and result_id:
            pattern = recipe["pattern"]
            height = len(pattern)
            width = max(len(row) for row in pattern)
            cells = "".join(row.ljust(width).replace(" ", ".") for row in pattern)
            keys = recipe["key"]
            keydefs = "|".join(f"{k}={ingredient(v)}" for k, v in sorted(keys.items()))
            shaped.append("\t".join(["shaped", result_id, str(count), str(height), cells, keydefs]))
        elif kind == "minecraft:crafting_shapeless" and result_id:
            ings = ";".join(ingredient(v) for v in recipe["ingredients"])
            shapeless.append("\t".join(["shapeless", result_id, str(count), ings]))
        elif kind == "minecraft:smelting" and result_id:
            ticks = int(recipe.get("cookingtime", 200))
            smelting.append("\t".join(["smelting", result_id, str(count), str(ticks), ingredient(recipe["ingredient"])]))

    with open(os.path.join(out_dir, "recipes.tsv"), "w", encoding="utf-8", newline="\n") as f:
        for line in shaped + shapeless + smelting:
            f.write(line + "\n")
    print(f"item_tags.tsv: {len(tags)} tags")
    print(f"recipes.tsv: {len(shaped)} shaped, {len(shapeless)} shapeless, {len(smelting)} smelting")


if __name__ == "__main__":
    main()
